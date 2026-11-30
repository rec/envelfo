import json
from fractions import Fraction
from pathlib import Path

import pytest
from ufor.approach import ExponentialApproach
from ufor.envelfo import EnvelfoEvent, EnvelfoState, Envelope, EnvelopeState
from ufor.segments import Segment

from envelfo.runtime import (
    choke_release,
    envelfo_at,
    envelfo_event,
    envelope_complete_at,
    initial_envelfo,
    resolved_envelope,
)


def test_choke_captures_and_shortens_without_replaying_the_terminal_fade() -> None:
    approach = ExponentialApproach(
        asymptote=0,
        time_constant=1,
        minimum_time_constant=0.1,
        threshold=0.5,
        transition_to=0.25,
        transition_seconds=0.125,
    )
    body = Envelope(
        initial=1,
        segments=[Segment(duration=1, to=1)],
        release=[approach, Segment(duration=Fraction(1, 8), to=0)],
    )
    attack = envelfo_event(
        body,
        initial_envelfo(body, Fraction(0)),
        EnvelfoEvent(at=Fraction(0), ordinal=0, action='note_on'),
    )
    release = choke_release(body, attack, Fraction(0), 1, 0.5)
    assert envelfo_at(body, release, Fraction(0)).value == 1.0
    at = Fraction(1, 16)
    end = envelope_complete_at(body, release)
    assert end is not None
    slower = choke_release(body, release, at, 0, 2.0)
    assert envelope_complete_at(body, slower) == end
    assert envelfo_at(body, slower, at) == envelfo_at(body, release, at)
    faster = choke_release(body, slower, at, 1, 0.01)
    minimum = choke_release(body, slower, at, 1, 0.1)
    assert faster == minimum
    assert envelfo_at(body, faster, at) == envelfo_at(body, release, at)
    shortened = envelope_complete_at(body, faster)
    assert shortened is not None and shortened < end
    after_exponential = shortened - Fraction(3, 16)
    restored = EnvelfoState.model_validate_json(faster.model_dump_json())
    last = choke_release(body, restored, after_exponential, 0, 0.0)
    assert envelfo_at(body, last, after_exponential) == envelfo_at(
        body, faster, after_exponential
    )
    assert envelope_complete_at(body, last) == shortened
    assert envelfo_at(body, last, shortened - Fraction(1, 8)).value == 0.25
    assert envelfo_at(body, last, shortened).value == 0.0
    assert choke_release(body, last, shortened + 1, 0, 0.0) == last
    immediate_fade = choke_release(body, release, at, 0, 0.0)
    assert envelope_complete_at(body, immediate_fade) == at + Fraction(1, 4)
    assert envelfo_at(body, immediate_fade, at) == envelfo_at(body, release, at)


@pytest.mark.parametrize(
    'case', json.loads(Path('conformance/captured-envelope.json').read_text())['cases']
)
def test_captured_release_matches_shared_vectors_and_json_restore(
    case: dict[str, object],
) -> None:
    stage = ExponentialApproach.model_validate(
        json.loads(Path('conformance/captured-envelope.json').read_text())['stage']
    )
    initial = float(case['initial'])
    body = Envelope(
        initial=initial, segments=[Segment(duration=1, to=initial)], release=[stage]
    )
    state = initial_envelfo(body, Fraction(0))
    state = envelfo_event(
        body, state, EnvelfoEvent(at=Fraction(0), ordinal=0, action='note_on')
    )
    state = envelfo_event(
        body, state, EnvelfoEvent(at=Fraction(0), ordinal=1, action='note_off')
    )
    assert isinstance(state.runtime, EnvelopeState)
    assert state.runtime.resolved_segments is not None
    assert [
        s.duration * 1_000_000_000 for s in state.runtime.resolved_segments
    ] == case['durations_ns']
    first = state.runtime.resolved_segments[0].duration
    assert envelfo_at(body, state, first / 2).value == pytest.approx(
        case['midpoint'], abs=1e-15
    )
    restored = EnvelfoState.model_validate_json(state.model_dump_json())
    end = envelope_complete_at(body, restored)
    assert end == sum(
        (s.duration for s in state.runtime.resolved_segments), Fraction(0)
    )
    for i in range(101):
        at = Fraction(i, 100)
        assert envelfo_at(body, state, at) == envelfo_at(body, restored, at)


def test_note_off_captures_attack_and_bypasses_onset_delay() -> None:
    stage = ExponentialApproach(
        asymptote=0.0,
        time_constant=1.0,
        threshold=0.5,
        transition_to=0.0,
        transition_seconds=0.05,
        minimum_transition_distance=0.5,
    )
    body = Envelope(
        initial=0.0,
        segments=[
            Segment(duration=Fraction(1, 10), to=0.0),
            Segment(duration=1, to=1.0),
        ],
        release=[stage],
    )
    state = envelfo_event(
        body,
        initial_envelfo(body, Fraction(0)),
        EnvelfoEvent(at=Fraction(0), ordinal=0, action='note_on'),
    )
    for at, value in [
        (Fraction(1, 20), 0.0),
        (Fraction(7, 20), 0.25),
        (Fraction(3, 5), 0.5),
    ]:
        released = envelfo_event(
            body, state, EnvelfoEvent(at=at, ordinal=1, action='note_off')
        )
        assert envelfo_at(body, released, at).value == pytest.approx(value)
        assert envelfo_at(body, released, at + Fraction(1, 10)).status == 'complete'


def test_captured_exponential_retains_following_sampled_segment_after_restore() -> None:
    approach = ExponentialApproach(
        asymptote=0.0,
        time_constant=0.5,
        threshold=0.5,
        transition_to=0.25,
        transition_seconds=0.125,
    )
    tail = Segment(duration=Fraction(1), to=0, progress_table=[0, 0.25, 1])
    body = Envelope(
        initial=1.0,
        segments=[Segment(duration=Fraction(1), to=1)],
        release=[approach, tail],
    )
    active = envelfo_event(
        body,
        initial_envelfo(body, Fraction(0)),
        EnvelfoEvent(at=Fraction(0), ordinal=0, action='note_on'),
    )
    released = envelfo_event(
        body, active, EnvelfoEvent(at=Fraction(1, 4), ordinal=0, action='note_off')
    )
    restored = EnvelfoState.model_validate_json(released.model_dump_json())
    completed = envelope_complete_at(body, restored)
    assert completed is not None
    assert resolved_envelope(body, restored).release[-1] == tail
    assert envelfo_at(body, restored, completed - 1).value == 0.25
    assert envelfo_at(
        body, restored, completed - Fraction(1, 2)
    ).value == pytest.approx(0.1875, rel=0, abs=1e-15)
    assert envelfo_at(body, restored, completed).value == 0
