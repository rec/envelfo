from fractions import Fraction

import pytest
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
