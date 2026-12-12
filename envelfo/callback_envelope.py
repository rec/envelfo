"""Callback-timed stages with binary32 levels and extended elapsed time."""

from __future__ import annotations

from bisect import bisect_left, bisect_right
from collections.abc import Mapping
from dataclasses import dataclass
from itertools import pairwise
from math import nextafter
from struct import Struct
from typing import Literal, Self

from pydantic import Field
from ufor import number
from ufor.base import Model
from ufor.envelfo import EnvelfoValue, Envelope

from ._stage_preparation import binary64, prepare_stages

_REFRESH_FRAMES = 16
_LAST_KNOT = 127
_MAX_SINGLE = 3.4028234663852886e38
_FLOAT = Struct('=f')


@dataclass(frozen=True)
class CallbackControl:
    """The carried-in value and ordered events for one control in one callback."""

    initial: float
    events: tuple[tuple[int, float], ...]

    def __post_init__(self) -> None:
        if (
            not 0 <= self.initial <= 1
            or any(t < 0 or not 0 <= v <= 1 for t, v in self.events)
            or any(a[0] > b[0] for a, b in pairwise(self.events))
        ):
            raise ValueError('Invalid callback control')

    def value(self, offset: int) -> float:
        if not self.events or (offset == 0 and self.events[0][0] != 0):
            return _single(self.initial)
        next_event = bisect_left(self.events, offset, key=lambda e: e[0])
        if next_event == len(self.events):
            return _single(self.events[-1][1])
        after = bisect_right(
            self.events, self.events[next_event][0], lo=next_event, key=lambda e: e[0]
        )
        return _single(self.events[after - 1][1])


class CallbackEnvelopeState(Model, frozen=True):
    phase: Literal['on', 'release'] = 'on'
    index: int = Field(default=0, ge=0, strict=True)
    elapsed: float = Field(default=0, ge=0, le=_MAX_SINGLE)
    entry: float = Field(default=0, ge=0, le=1)
    value: float = Field(default=0, ge=0, le=1)
    duration: float = Field(default=0, ge=0, le=_MAX_SINGLE)
    target: float = Field(default=0, ge=0, le=1)
    started: bool = False


@dataclass(frozen=True)
class CallbackEnvelope:
    _on: tuple[_Stage, ...]
    _release: tuple[_Stage, ...]
    _period: float
    _dynamic: bool

    @classmethod
    def prepare(
        cls,
        definition: Envelope,
        sample_rate: int,
        controller_numbers: Mapping[str, int],
    ) -> Self:
        if (
            type(sample_rate) is not int
            or not 0 < sample_rate <= number.MAX_INTEGER
            or not definition.stage_controls
            or definition.initial != 0
        ):
            raise ValueError('Invalid callback envelope')
        phases: list[tuple[_Stage, ...]] = []
        # A unit rate retains exact seconds through stage validation.
        for phase in prepare_stages(definition, 1):
            stages = []
            for stage in phase:
                segment = stage.segment
                points = segment.progress_table
                if segment.curve != 0 or (points is not None and len(points) != 128):
                    raise ValueError('Invalid callback envelope shape')
                if any(
                    not 0 <= controller_numbers.get(d.name, -1) <= 127
                    for d in stage.depths
                ):
                    raise ValueError('Callback envelope requires bound 7-bit controls')
                depths = tuple(
                    (d.name, _single(binary64(d.duration)), _single(d.target))
                    for d in sorted(
                        stage.depths, key=lambda d: controller_numbers[d.name]
                    )
                )
                stages.append(
                    _Stage(
                        _single(binary64(stage.duration)),
                        _single(float(segment.to)),
                        _LINEAR
                        if points is None
                        else tuple(_single(p) for p in points),
                        depths,
                    )
                )
            phases.append(tuple(stages))
        return cls(
            phases[0],
            phases[1],
            _single(1 / sample_rate),
            definition.dynamic_stage_controls,
        )

    def start(self) -> CallbackEnvelopeState:
        return CallbackEnvelopeState()

    def sample(
        self,
        state: CallbackEnvelopeState,
        offset: int,
        release: bool,
        controls: Mapping[str, CallbackControl],
    ) -> tuple[CallbackEnvelopeState, EnvelfoValue]:
        """Advance one sample at its offset in the supplied callback."""
        if type(offset) is not int or offset < 0:
            raise ValueError('Invalid envelope callback offset')
        count = len(self._on if state.phase == 'on' else self._release)
        if (
            not 0 <= state.index <= count
            or (state.index == count and (state.phase != 'release' or state.value != 0))
            or (not state.started and state != self.start())
        ):
            raise ValueError('Invalid callback envelope state')
        if release and state.phase == 'on':
            state = self._enter(state, 'release', 0, state.value, controls)
        elif not state.started:
            refresh = offset - offset % _REFRESH_FRAMES if self._dynamic else 0
            state = self._capture(state, refresh, controls).model_copy(
                update={'started': True}
            )
        elif self._dynamic and offset % _REFRESH_FRAMES == 0:
            state = self._capture(state, offset, controls)
        stages = self._on if state.phase == 'on' else self._release
        while state.index < len(stages):
            sustained = state.phase == 'on' and state.index + 1 == len(stages)
            if sustained or state.elapsed < state.duration:
                # Preserve binary32 timing until a sample no longer advances it.
                rounded = _single(state.elapsed)
                elapsed = _single(rounded + self._period)
                if elapsed == rounded:
                    elapsed = state.elapsed + self._period
                    if elapsed == state.elapsed:
                        elapsed = nextafter(state.elapsed, float('inf'))
                # Far beyond the last knot even the reciprocal can overflow.
                progress = (
                    _single(_single(elapsed) * _single(1 / state.duration))
                    if elapsed < 2 * state.duration
                    else 1.0
                )
                shaped = _curve_progress(stages[state.index].points, progress)
                delta = _single(state.target - state.entry)
                value = _single(state.entry + _single(shaped * delta))
                state = state.model_copy(update={'elapsed': elapsed, 'value': value})
                return state, EnvelfoValue(
                    value=value,
                    weight=1,
                    status='held'
                    if sustained and elapsed >= state.duration
                    else 'running',
                )
            level = state.target if state.duration == 0 else state.value
            state = self._enter(state, state.phase, state.index + 1, level, controls)
        return state.model_copy(update={'value': 0.0}), EnvelfoValue(
            value=0, weight=1, status='complete'
        )

    def _enter(
        self,
        state: CallbackEnvelopeState,
        phase: Literal['on', 'release'],
        index: int,
        level: float,
        controls: Mapping[str, CallbackControl],
    ) -> CallbackEnvelopeState:
        state = state.model_copy(
            update={
                'phase': phase,
                'index': index,
                'elapsed': 0.0,
                'entry': level,
                'value': level,
                'started': True,
            }
        )
        return self._capture(state, 0, controls)

    def _capture(
        self,
        state: CallbackEnvelopeState,
        offset: int,
        controls: Mapping[str, CallbackControl],
    ) -> CallbackEnvelopeState:
        stages = self._on if state.phase == 'on' else self._release
        if state.index >= len(stages):
            return state
        stage = stages[state.index]
        duration, target = stage.duration, stage.target
        for name, duration_depth, target_depth in stage.depths:
            value = controls[name].value(offset)
            duration = _single(duration + _single(value * duration_depth))
            target = _single(target + _single(value * target_depth))
        return state.model_copy(
            update={
                'duration': max(0.0, duration),
                'target': min(1.0, max(0.0, target)),
            }
        )


@dataclass(frozen=True)
class _Stage:
    duration: float
    target: float
    points: tuple[float, ...]
    depths: tuple[tuple[str, float, float], ...]


def _curve_progress(points: tuple[float, ...], progress: float) -> float:
    position = min(float(_LAST_KNOT), max(0.0, _single(progress * _LAST_KNOT)))
    left = int(position)
    right = min(left + 1, _LAST_KNOT)
    delta = _single(points[right] - points[left])
    return _single(points[left] + _single((position - left) * delta))


def _single(value: float) -> float:
    return _FLOAT.unpack(_FLOAT.pack(value))[0]


_LINEAR = tuple(_single(i * _single(1 / _LAST_KNOT)) for i in range(_LAST_KNOT)) + (
    1.0,
)
