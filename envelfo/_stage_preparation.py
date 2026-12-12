"""Validate stage durations in frames, or in seconds with a unit rate."""

from dataclasses import dataclass
from fractions import Fraction
from math import ceil

from ufor import number
from ufor.envelfo import Envelope
from ufor.segments import Segment


@dataclass(frozen=True)
class _ControlDepth:
    name: str
    duration: Fraction
    target: float


@dataclass(frozen=True)
class PreparedStage:
    segment: Segment
    duration: Fraction
    depths: tuple[_ControlDepth, ...]


def prepare_stages(
    definition: Envelope, sample_rate: int
) -> tuple[tuple[PreparedStage, ...], tuple[PreparedStage, ...]]:
    controls = {(c.phase, c.segment_index): c for c in definition.stage_controls}
    phases: list[tuple[PreparedStage, ...]] = []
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
                        control.duration_depths.keys() | control.target_depths.keys()
                    )
                )
            minimum = maximum = frames
            for depth in depths:
                if depth.duration < 0:
                    minimum = number.checked_add(minimum, depth.duration)
                elif depth.duration > 0:
                    maximum = number.checked_add(maximum, depth.duration)
            if minimum < 0:
                raise ValueError('Stage capture requires nonnegative durations')
            total_frames += ceil(maximum)
            if total_frames > number.MAX_INTEGER:
                raise ValueError('Stage capture exceeds the frame range')
            stages.append(PreparedStage(segment.model_copy(deep=True), frames, depths))
        phases.append(tuple(stages))
    return phases[0], phases[1]


def binary64(value: Fraction) -> float:
    return float(value.numerator) / float(value.denominator)
