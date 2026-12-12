from fractions import Fraction

import pytest
from ufor import oscillator
from ufor.envelfo import LFO, Marker

from envelfo.audio_lfo import AudioLFO, AudioLFOState


def test_audio_lfo_samples_before_integration_and_restores_during_fade() -> None:
    definition = LFO(
        rate=1, delay=Fraction(1, 8), fade_in=Fraction(1, 2), center=0.25, depth=0.75
    )
    voice = AudioLFO(definition, 8)
    assert voice.step(1.5, 0.75) == (0.25, 0.0)
    assert voice.step(0.5, 0.75)[1] == 0.0
    assert voice.step(0.0, 0.5) == (0.75, 0.25)

    saved = AudioLFOState.model_validate_json(voice.snapshot().model_dump_json())
    restored = AudioLFO(definition, 8, state=saved)
    with pytest.raises(ValueError, match='rate'):
        restored.step(float('nan'), 0.5)
    with pytest.raises(ValueError, match='depth'):
        restored.step(0.0, 0.8)
    assert restored.snapshot() == saved
    assert restored.step(0.0, 0.25) == voice.step(0.0, 0.25) == (0.5, 0.5)
    assert restored.snapshot() == voice.snapshot()


def test_audio_lfo_refuses_marker_definitions() -> None:
    definition = LFO(rate=1, markers=[Marker(name='tick', position=Fraction(1, 4))])
    with pytest.raises(ValueError, match='no markers'):
        AudioLFO(definition, 48_000)


def test_parabolic_audio_lfo_preserves_phase_across_wrap_and_restore() -> None:
    definition = LFO(
        rate=1, shape='parabolic', phase=Fraction(1, 8), duty_cycle=Fraction(0)
    )
    voice = AudioLFO(definition, 8)
    assert [voice.step(1, 1) for _ in range(4)] == [
        (0.75, 1.0),
        (1.0, 1.0),
        (0.75, 1.0),
        (0.0, 1.0),
    ]
    restored = AudioLFO(definition, 8, state=voice.snapshot())
    assert [restored.step(1, 1) for _ in range(6)] == [
        (-0.75, 1.0),
        (-1.0, 1.0),
        (-0.75, 1.0),
        (0.0, 1.0),
        (0.75, 1.0),
        (1.0, 1.0),
    ]


@pytest.mark.parametrize('shape', list(oscillator.Waveform))
@pytest.mark.parametrize('duty', [Fraction(0), Fraction(1, 2), Fraction(1)])
def test_audio_waveforms_follow_ufor_across_wraps(
    shape: oscillator.Waveform, duty: Fraction
) -> None:
    voice = AudioLFO(LFO(rate=1, shape=shape, duty_cycle=duty), 8)
    for frame in range(17):
        expected = oscillator.shape_value(shape, Fraction(frame % 8, 8), duty)
        assert voice.step(1, 1)[0] == pytest.approx(expected)
