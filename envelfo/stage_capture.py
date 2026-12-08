"""Forward finite envelope stages controlled by sampler part inputs."""

from collections.abc import Callable
from dataclasses import dataclass
from fractions import Fraction
from math import ceil
from typing import Literal, Self

from pydantic import Field, model_validator
from ufor import envelope, number
from ufor.base import Model, UnitInterval
from ufor.envelfo import EnvelfoValue, Envelope
from ufor.segments import Segment


class StageEntryState(Model):
    """The active captured span or a held terminal level."""

    phase: Literal['on', 'release']
    at: int = Field(ge=0, le=number.MAX_INTEGER, strict=True)
    segment_index: int = Field(ge=0, le=number.MAX_INTEGER, strict=True)
    entry_frame: int = Field(ge=0, le=number.MAX_INTEGER, strict=True)
    entry_level: UnitInterval
    end_frame: int | None = Field(ge=0, le=number.MAX_INTEGER, strict=True)
    target: UnitInterval
    onset: int | None = Field(
        default=None,
        ge=0,
        le=number.MAX_INTEGER,
        strict=True,
        exclude_if=lambda v: v is None,
    )
    previous_level: UnitInterval | None = Field(
        default=None, exclude_if=lambda v: v is None
    )

    @model_validator(mode='after')
    def valid_span(self) -> Self:
        if (
            self.at < self.entry_frame
            or (self.end_frame is not None and self.end_frame < self.entry_frame)
            or (
                self.onset is None
                and self.end_frame is not None
                and self.end_frame < self.at
            )
            or (self.onset is not None and self.onset > self.entry_frame)
            or ((self.onset is None) != (self.previous_level is None))
        ):
            raise ValueError('Invalid captured envelope stage frames')
        return self


@dataclass(frozen=True)
class _ControlDepth:
    name: str
    frames: Fraction
    target: float


@dataclass(frozen=True)
class _Stage:
    segment: Segment
    frames: Fraction
    depths: tuple[_ControlDepth, ...]


@dataclass(frozen=True)
class StageEntryEnvelope:
    """Prepared forward envelope with captures independent of render blocks."""

    _initial: float
    _on: tuple[_Stage, ...]
    _release: tuple[_Stage, ...]
    _dynamic: bool

    @classmethod
    def prepare(cls, definition: Envelope, sample_rate: int) -> Self:
        if type(sample_rate) is not int or not 0 < sample_rate <= number.MAX_INTEGER:
            raise ValueError('Stage capture requires a positive integer sample rate')
        if not definition.stage_controls or not isinstance(definition.initial, float):
            raise ValueError('Stage capture requires a controlled envelope')
        controls = {(c.phase, c.segment_index): c for c in definition.stage_controls}
        phases: list[tuple[_Stage, ...]] = []
        for phase, parts in (
            ('on', definition.segments),
            ('release', definition.release),
        ):
            stages = []
            total_frames = 0
            for index, segment in enumerate(parts):
                assert isinstance(segment, Segment)
                frames = number.checked_multiply(segment.duration, sample_rate)
                depths = ()
                if (control := controls.get((phase, index))) is not None:
                    depths = tuple(
                        _ControlDepth(
                            name,
                            number.checked_multiply(
                                control.duration_depths.get(name, Fraction(0)),
                                sample_rate,
                            ),
                            control.target_depths.get(name, 0.0),
                        )
                        for name in sorted(
                            control.duration_depths.keys()
                            | control.target_depths.keys()
                        )
                    )
                minimum = maximum = frames
                for depth in depths:
                    if depth.frames < 0:
                        minimum = number.checked_add(minimum, depth.frames)
                    elif depth.frames > 0:
                        maximum = number.checked_add(maximum, depth.frames)
                if minimum < 0:
                    raise ValueError('Stage capture requires nonnegative durations')
                total_frames += ceil(maximum)
                if total_frames > number.MAX_INTEGER:
                    raise ValueError('Stage capture exceeds the frame range')
                stages.append(_Stage(segment.model_copy(deep=True), frames, depths))
            phases.append(tuple(stages))
        return cls(
            definition.initial, phases[0], phases[1], definition.dynamic_stage_controls
        )

    def start(
        self, frame: int, observe: Callable[[str, int], float]
    ) -> StageEntryState:
        """Capture the first stage using the controls at the activation frame."""
        if type(frame) is not int or not 0 <= frame <= number.MAX_INTEGER:
            raise ValueError('Stage capture requires a valid activation frame')
        state = self._enter('on', 0, frame, self._initial, observe)
        if self._dynamic:
            state = state.model_copy(
                update={'onset': frame, 'previous_level': self._initial}
            )
        return self.settle(state, frame, observe)

    def settle(
        self, state: StageEntryState, frame: int, observe: Callable[[str, int], float]
    ) -> StageEntryState:
        """Capture stages through frame, reading controls at each actual boundary."""
        self._validate_state(state)
        if type(frame) is not int or not state.at <= frame <= number.MAX_INTEGER:
            raise ValueError(
                'Stage capture cannot move backward or beyond the frame range'
            )
        if self._dynamic:
            return self._settle_dynamic(state, frame, observe)
        while (end := state.end_frame) is not None and end <= frame:
            state = self._enter(
                state.phase, state.segment_index + 1, end, state.target, observe
            )
        return state if state.at == frame else state.model_copy(update={'at': frame})

    def note_off(
        self, state: StageEntryState, frame: int, observe: Callable[[str, int], float]
    ) -> StageEntryState:
        """Capture the outgoing level and enter release at the event frame."""
        if self._dynamic and state.phase == 'on':
            self._validate_state(state)
            if type(frame) is not int or not state.at <= frame <= number.MAX_INTEGER:
                raise ValueError('Stage capture requires a valid release frame')
            if frame > state.at:
                state = self.settle(state, frame - 1, observe)
                level = self.value(state, frame - 1).value
            else:
                level = state.previous_level
                assert level is not None
            state = self._enter('release', 0, frame, level, observe).model_copy(
                update={'onset': state.onset, 'previous_level': level}
            )
            return self.settle(state, frame, observe)
        state = self.settle(state, frame, observe)
        if state.phase == 'release':
            return state
        state = self._enter(
            'release', 0, frame, self.value(state, frame).value, observe
        )
        return self.settle(state, frame, observe)

    def next_boundary(self, state: StageEntryState) -> int | None:
        """Return the next frame that requires settling before observation."""
        refresh = self._next_refresh(state)
        if state.end_frame is None or self._sustained(state):
            return refresh
        return state.end_frame if refresh is None else min(state.end_frame, refresh)

    def value(self, state: StageEntryState, frame: int) -> EnvelfoValue:
        """Observe within the captured span or after its settled terminal level."""
        stages = self._validate_state(state)
        boundary = self.next_boundary(state)
        if (
            type(frame) is not int
            or not state.entry_frame <= frame <= number.MAX_INTEGER
            or (boundary is not None and frame >= boundary)
        ):
            raise ValueError('Settle the envelope before observing a different stage')
        if state.end_frame is None or (
            self._sustained(state) and frame >= state.end_frame
        ):
            return EnvelfoValue(
                value=state.target,
                weight=1,
                status='held' if state.phase == 'on' else 'complete',
            )
        segment = stages[state.segment_index].segment
        progress = float(frame - state.entry_frame) / float(
            state.end_frame - state.entry_frame
        )
        return EnvelfoValue(
            value=state.entry_level
            + (state.target - state.entry_level)
            * envelope.segment_progress(progress, segment),
            weight=1,
            status='running',
        )

    def _validate_state(self, state: StageEntryState) -> tuple[_Stage, ...]:
        stages = self._on if state.phase == 'on' else self._release
        if (state.onset is not None) != self._dynamic:
            raise ValueError('Envelope state has a different stage capture mode')
        if state.end_frame is None:
            if state.segment_index != len(stages) or state.entry_level != state.target:
                raise ValueError('Invalid terminal envelope stage')
        elif state.segment_index >= len(stages) or (
            state.end_frame < state.at and not self._sustained(state)
        ):
            raise ValueError('Invalid captured envelope stage index')
        return stages

    def _settle_dynamic(
        self, state: StageEntryState, frame: int, observe: Callable[[str, int], float]
    ) -> StageEntryState:
        while True:
            boundary = self.next_boundary(state)
            if boundary is None or boundary > frame:
                if frame > state.at:
                    level = self.value(state, frame - 1).value
                    state = state.model_copy(
                        update={'at': frame, 'previous_level': level}
                    )
                return state
            previous = state.previous_level
            if boundary > state.at:
                previous = self.value(state, boundary - 1).value
            assert previous is not None
            shortened = False
            if boundary == self._next_refresh(state):
                stages = self._on if state.phase == 'on' else self._release
                duration, target = _capture(
                    stages[state.segment_index], boundary, observe
                )
                end = state.entry_frame + duration
                if end > number.MAX_INTEGER:
                    raise ValueError('Stage capture exceeds the frame range')
                assert state.end_frame is not None
                shortened = 0 < duration and end < state.end_frame
                state = state.model_copy(update={'end_frame': end, 'target': target})
            state = state.model_copy(
                update={'at': boundary, 'previous_level': previous}
            )
            if (
                state.end_frame is not None
                and state.end_frame <= boundary
                and not self._sustained(state)
            ):
                state = self._enter(
                    state.phase,
                    state.segment_index + 1,
                    boundary,
                    previous if shortened else state.target,
                    observe,
                ).model_copy(update={'onset': state.onset, 'previous_level': previous})

    def _sustained(self, state: StageEntryState) -> bool:
        return (
            self._dynamic
            and state.phase == 'on'
            and state.segment_index == len(self._on) - 1
        )

    def _next_refresh(self, state: StageEntryState) -> int | None:
        if state.onset is None or state.end_frame is None:
            return None
        stages = self._on if state.phase == 'on' else self._release
        if not stages[state.segment_index].depths:
            return None
        frame = state.at + 16 - (state.at - state.onset) % 16
        return frame if frame <= number.MAX_INTEGER else None

    def _enter(
        self,
        phase: Literal['on', 'release'],
        index: int,
        frame: int,
        entry: float,
        observe: Callable[[str, int], float],
    ) -> StageEntryState:
        stages = self._on if phase == 'on' else self._release
        if index < len(stages):
            duration, target = _capture(stages[index], frame, observe)
            end = frame + duration
        else:
            end = None
            if phase == 'release':
                entry = 0.0
            target = entry
        return StageEntryState(
            phase=phase,
            at=frame,
            segment_index=index,
            entry_frame=frame,
            entry_level=entry,
            end_frame=end,
            target=target,
        )


def _capture(
    stage: _Stage, frame: int, observe: Callable[[str, int], float]
) -> tuple[int, float]:
    exact: Fraction | None = stage.frames
    frames = _binary64(stage.frames)
    target = float(stage.segment.to)
    for depth in stage.depths:
        control = observe(depth.name, frame)
        if not 0 <= control <= 1:
            raise ValueError('Stage capture requires normalized controls in [0, 1]')
        target += depth.target * control
        frames += _binary64(depth.frames) * control
        if exact is None or control == 0 or not depth.frames:
            continue
        if control == 1:
            try:
                exact = number.checked_add(exact, depth.frames)
            except ValueError:
                exact = None
        else:
            exact = None
    return ceil(exact if exact is not None else max(0.0, frames)), min(
        1.0, max(0.0, target)
    )


def _binary64(value: Fraction) -> float:
    return float(value.numerator) / float(value.denominator)
