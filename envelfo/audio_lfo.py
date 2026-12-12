"""Frame-driven seconds-clock LFOs for sampler voices."""

from math import isfinite, nextafter, sin, tau

from pydantic import Field
from ufor import control, envelfo
from ufor.base import Model
from ufor.oscillator import Waveform


class AudioLFOState(Model, frozen=True):
    """Phase and age at the next frame, portable through Python snapshots."""

    phase: float = Field(ge=0, lt=1)
    age_frames: int = Field(ge=0, lt=2**64)


class AudioLFO:
    """One voice's LFO. Supply the effective Hz and depth on every frame."""

    def __init__(
        self,
        definition: envelfo.LFO,
        sample_rate: int,
        *,
        state: AudioLFOState | None = None,
    ) -> None:
        if (
            definition.clock != control.Clock.seconds
            or definition.position_driver != envelfo.PositionDriver.elapsed
            or definition.markers
        ):
            raise ValueError('audio LFO requires elapsed seconds and no markers')
        if type(sample_rate) is not int or not 0 < sample_rate < 2**32:
            raise ValueError('sample rate must be a positive 32-bit integer')
        self._sample_rate = float(sample_rate)
        self._shape = definition.shape
        self._duty = float(definition.duty_cycle)
        self._center = definition.center
        self._maximum_depth = 1.0 - abs(definition.center)
        self._delay = float(definition.delay)
        self._fade = float(definition.fade_in)
        self._phase = (
            min(float(definition.phase), nextafter(1.0, 0.0))
            if state is None
            else state.phase
        )
        self._age_frames = 0 if state is None else state.age_frames

    def snapshot(self) -> AudioLFOState:
        return AudioLFOState(phase=self._phase, age_frames=self._age_frames)

    def step(self, rate_hz: float, depth: float) -> tuple[float, float]:
        """Return the signal and activation weight, then advance one frame."""
        if not isfinite(rate_hz) or rate_hz < 0:
            raise ValueError('audio LFO rate must be finite and nonnegative')
        if not 0 <= depth <= self._maximum_depth:
            raise ValueError('audio LFO depth exceeds its allowed range')
        if self._age_frames == 2**64 - 1:
            raise OverflowError('audio LFO frame age exhausted')
        phase = self._phase
        if self._shape == Waveform.sine:
            shape = sin(tau * phase)
        elif self._shape == 'parabolic':
            centered = 2.0 * phase - 1.0
            shape = -4.0 * centered * (1.0 - abs(centered))
        elif self._shape == Waveform.square:
            shape = 1.0 if phase < self._duty else -1.0
        elif self._shape == Waveform.triangle:
            if phase < self._duty:
                shape = 2.0 * (phase / self._duty) - 1.0
            else:
                shape = 2.0 * ((1.0 - phase) / (1.0 - self._duty)) - 1.0
        else:
            raise ValueError(f'Unsupported audio LFO waveform: {self._shape}')

        elapsed = float(self._age_frames) / self._sample_rate - self._delay
        weight = 0.0 if elapsed < 0 else 1.0
        if elapsed >= 0 and self._fade > 0:
            weight = min(1.0, elapsed / self._fade)
        self._phase = (phase + (rate_hz % self._sample_rate) / self._sample_rate) % 1.0
        self._age_frames += 1
        return self._center + depth * shape, weight
