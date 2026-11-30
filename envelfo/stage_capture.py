"""Forward finite envelope stages that read part controls at entry."""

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

    @model_validator(mode='after')
    def valid_span(self) -> Self:
        if self.at < self.entry_frame or (
            self.end_frame is not None and self.end_frame < self.at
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
        return cls(definition.initial, phases[0], phases[1])

    def start(
        self, frame: int, observe: Callable[[str, int], float]
    ) -> StageEntryState:
        """Capture the first stage using the controls at the activation frame."""
        if type(frame) is not int or not 0 <= frame <= number.MAX_INTEGER:
            raise ValueError('Stage capture requires a valid activation frame')
        state = self._enter('on', 0, frame, self._initial, observe)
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
        while (end := state.end_frame) is not None and end <= frame:
            state = self._enter(
                state.phase, state.segment_index + 1, end, state.target, observe
            )
        return state if state.at == frame else state.model_copy(update={'at': frame})

    def note_off(
        self, state: StageEntryState, frame: int, observe: Callable[[str, int], float]
    ) -> StageEntryState:
        """Settle through the release frame and capture the analytic outgoing level."""
        state = self.settle(state, frame, observe)
        if state.phase == 'release':
            return state
        state = self._enter(
            'release', 0, frame, self.value(state, frame).value, observe
        )
        return self.settle(state, frame, observe)

    def value(self, state: StageEntryState, frame: int) -> EnvelfoValue:
        """Observe within the captured span or after its settled terminal level."""
        stages = self._validate_state(state)
        if (
            type(frame) is not int
            or not state.entry_frame <= frame <= number.MAX_INTEGER
            or (state.end_frame is not None and frame >= state.end_frame)
        ):
            raise ValueError('Settle the envelope before observing a different stage')
        if state.end_frame is None:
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
        if state.end_frame is None:
            if state.segment_index != len(stages) or state.entry_level != state.target:
                raise ValueError('Invalid terminal envelope stage')
        elif state.segment_index >= len(stages):
            raise ValueError('Invalid captured envelope stage index')
        return stages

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
