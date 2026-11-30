from fractions import Fraction
from math import sqrt

import pytest
from pydantic import TypeAdapter, ValidationError
from ufor.control import TempoMap
from ufor.envelfo import LFO, EnvelfoEvent, Envelope, Generator
from ufor.segments import Segment

from envelfo.patch import PatchState, PreparedPatch, advance_patch, initial_patch
from envelfo.runtime import envelfo_at, envelfo_event, initial_envelfo


def test_beat_envelope_follows_host_tempo_and_preserves_authored_unit() -> None:
    clock = TempoMap.model_validate(
        {
            'points': [
                {'at_seconds': '0', 'beat': '0', 'bpm': '120'},
                {'at_seconds': '1', 'beat': '2', 'bpm': '60'},
            ]
        }
    )
    envelfo = TypeAdapter(Generator).validate_python(
        {
            'kind': 'envelope',
            'segments': [{'duration': '4 beat', 'to': 1}],
            'clock': 'beats',
        }
    )
    assert envelfo.model_dump(mode='json')['segments'][0]['duration'] == '4 beat'
    state = envelfo_event(
        envelfo,
        initial_envelfo(envelfo, Fraction(0)),
        EnvelfoEvent(at=Fraction(0), ordinal=0, action='note_on'),
    )
    assert envelfo_at(envelfo, state, clock.beat_at(Fraction(1))).value == 0.5
    assert envelfo_at(envelfo, state, clock.beat_at(Fraction(2))).value == 0.75
    assert isinstance(envelfo, Envelope)
    with pytest.raises(ValidationError, match='must match its clock'):
        TypeAdapter(Generator).validate_python(
            {
                'kind': 'envelope',
                'segments': [{'duration': '4 s', 'to': 1}],
                'clock': 'beats',
            }
        )
    with pytest.raises(ValidationError, match='conflicts with its suffix'):
        Segment.model_validate({'duration': '4 s', 'duration_unit': 'beats', 'to': 1})


def test_transport_lfo_resumes_its_voice_phase_through_stops_and_seeks() -> None:
    clock = TempoMap.model_validate(
        {
            'points': [
                {'at_seconds': '0', 'beat': '0', 'bpm': '120', 'running': False},
                {'at_seconds': '1', 'beat': '3/2', 'bpm': '120'},
                {'at_seconds': '2', 'beat': '6', 'bpm': '120', 'running': False},
                {'at_seconds': '3', 'beat': '1/4', 'bpm': '60', 'running': False},
                {'at_seconds': '4', 'beat': '1/4', 'bpm': '60'},
            ]
        }
    )
    oscillator = LFO.model_validate(
        {
            'clock': 'beats',
            'position_driver': 'transport',
            'reset': 'transport',
            'rate': Fraction(1, 2),
            'stopped_rate_hz': '1/2 Hz',
        }
    )
    definition = PreparedPatch(envelfos={'lfo': oscillator}, outputs={'main': 'lfo'})
    onset = Fraction(1, 2)
    voice = initial_envelfo(oscillator, onset)
    later_voice = initial_envelfo(oscillator, Fraction(1))
    state = initial_patch(definition, onset, tempo_map=clock)
    initial = state
    with pytest.raises(ValueError, match='requires a host tempo map'):
        envelfo_at(oscillator, voice, onset)
    with pytest.raises(ValueError, match='requires a host tempo map'):
        initial_patch(definition, onset)

    for at, expected in (
        (onset, 0),
        (Fraction(1), -1),
        (Fraction(2), 1),
        (Fraction(3), -1),
        (Fraction(4), sqrt(0.5)),
    ):
        value = envelfo_at(oscillator, voice, at, tempo_map=clock)
        assert value.value == pytest.approx(expected)
        observed = advance_patch(
            definition, state, at, next_delivery=at + Fraction(1, 10), tempo_map=clock
        )
        assert observed.values['main'] == pytest.approx(expected)
        state = PatchState.model_validate_json(observed.state.model_dump_json())
    assert envelfo_at(oscillator, later_voice, Fraction(2), tempo_map=clock).value == 0
    assert (
        state
        == advance_patch(
            definition,
            initial,
            Fraction(4),
            next_delivery=Fraction(41, 10),
            tempo_map=clock,
        ).state
    )
