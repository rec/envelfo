"""Natural boundary candidates in exact local Stage time."""

from fractions import Fraction
from math import ceil, floor

from ufor import envelfo, segments


def loop_bounds(body: envelfo.Envelope) -> tuple[Fraction, Fraction]:
    if body.loop_start is None or body.loop_end is None:
        return Fraction(0), Fraction(1)
    positions = {m.name: m.position for m in body.markers}
    return positions[body.loop_start], positions[body.loop_end]


def indefinite(body: envelfo.Envelope) -> bool:
    return any(
        isinstance(s, segments.IndefiniteSegment)
        for s in [*body.segments, *body.release]
    )


def candidates_for(
    body: envelfo.Stages, state: envelfo.StageState
) -> list[tuple[Fraction, int, str]]:
    if state.completed:
        return []
    stage = next(s.envelfo for s in body.stages if s.name == state.stage)
    if (
        isinstance(stage, envelfo.Envelope)
        and indefinite(stage)
        and not state.stage_done
        and all(
            isinstance(s, segments.Segment) and s.duration == 0
            for s in stage.segments[state.segment_index :]
        )
    ):
        return [(state.at, 0, 'done')]
    candidates: list[tuple[Fraction, int, str]] = []
    position = state.position
    if position.paused or not position.rate:
        return []
    start = position.coordinate
    forward = position.direction == 1
    if isinstance(stage, envelfo.Envelope):
        if indefinite(stage):
            remaining = stage.segments[state.segment_index :]
            if any(isinstance(s, segments.IndefiniteSegment) for s in remaining):
                return []
            target = sum(
                (s.duration for s in remaining if isinstance(s, segments.Segment)),
                Fraction(0),
            )
            if forward and (start < target or start == target and not state.stage_done):
                candidates.append(
                    (state.at + (target - start) / position.rate, 0, 'done')
                )
        elif stage.playback == envelfo.PlaybackMode.once:
            for index, marker in enumerate(stage.markers):
                target = marker.position
                if (target > start if forward else target < start) or (
                    target == start
                    and state.cursor_order >= 0
                    and (
                        index > state.cursor_order
                        if forward
                        else index < state.cursor_order
                    )
                ):
                    time = state.at + abs(target - start) / position.rate
                    candidates.append((time, index, marker.name))
            if forward and (
                start < 1
                or (start == 1 and 0 <= state.cursor_order < len(stage.markers))
            ):
                candidates.append(
                    (state.at + (1 - start) / position.rate, len(stage.markers), 'done')
                )
        elif stage.loop_start is not None:
            candidates.extend(_named_loop_candidates(stage, state))
        else:
            period = 1 if stage.playback == envelfo.PlaybackMode.loop else 2
            for index, marker in enumerate(stage.markers):
                offsets = (
                    [marker.position]
                    if period == 1
                    else [marker.position, 2 - marker.position]
                )
                for offset in offsets:
                    turn = (
                        floor((start - offset) / period) + 1
                        if forward
                        else ceil((start - offset) / period) - 1
                    )
                    target = turn * period + offset
                    candidates.append(
                        (
                            state.at + abs(target - start) / position.rate,
                            index,
                            marker.name,
                        )
                    )
                    if (
                        state.cursor_order >= 0
                        and (start - offset) % period == 0
                        and (
                            index > state.cursor_order
                            if forward
                            else index < state.cursor_order
                        )
                    ):
                        candidates.append((state.at, index, marker.name))
            boundary = floor(start) + 1 if forward else ceil(start) - 1
            order = len(stage.markers)
            candidates.append(
                (
                    state.at + abs(boundary - start) / position.rate,
                    order,
                    'cycle' if period == 1 else 'turned',
                )
            )
            if period == 2 and boundary % 2 == 0:
                candidates.append(
                    (
                        state.at + abs(boundary - start) / position.rate,
                        order + 1,
                        'cycle',
                    )
                )
            if period == 2 and start.denominator == 1 and start % 2 == 0:
                if state.cursor_order == order:
                    candidates.append((state.at, order + 1, 'cycle'))
    else:
        assert isinstance(stage, envelfo.LFO)
        for index, marker in enumerate(stage.markers):
            offset = start - marker.position
            turn = floor(offset) + 1 if forward else ceil(offset) - 1
            target = turn + marker.position
            time = state.at + abs(target - start) / position.rate
            candidates.append((time, index, marker.name))
            if (
                state.cursor_order >= 0
                and offset.denominator == 1
                and (
                    index > state.cursor_order
                    if forward
                    else index < state.cursor_order
                )
            ):
                candidates.append((state.at, index, marker.name))
    return candidates


def _named_loop_candidates(
    stage: envelfo.Envelope, state: envelfo.StageState
) -> list[tuple[Fraction, int, str]]:
    start, end = loop_bounds(stage)
    width = end - start
    position = state.position
    coordinate = position.coordinate
    forward = position.direction == 1
    period = width if stage.playback == envelfo.PlaybackMode.loop else 2 * width
    candidates: list[tuple[Fraction, int, str]] = []

    def add(target: Fraction, order: int, port: str) -> None:
        if (target > coordinate if forward else target < coordinate) or (
            target == coordinate
            and state.cursor_order >= 0
            and (
                order > state.cursor_order
                if forward
                else (
                    state.cursor_order < len(stage.markers)
                    and (order < state.cursor_order or order == len(stage.markers))
                )
            )
        ):
            candidates.append(
                (state.at + abs(target - coordinate) / position.rate, order, port)
            )

    def repeat(base: Fraction, order: int, port: str) -> None:
        turn = (
            max(0, floor((coordinate - base) / period) + 1)
            if forward
            else ceil((coordinate - base) / period) - 1
        )
        if turn >= 0:
            add(base + turn * period, order, port)
        if coordinate >= base and (coordinate - base) % period == 0:
            add(coordinate, order, port)

    for order, marker in enumerate(stage.markers):
        add(marker.position, order, marker.name)
        if marker.position < start:
            continue
        if stage.playback == envelfo.PlaybackMode.loop:
            base = end + (marker.position - start)
            repeat(base, order, marker.name)
        else:
            if marker.position < end:
                repeat(end + end - marker.position, order, marker.name)
            if marker.position > start:
                repeat(end + width + marker.position - start, order, marker.name)

    order = len(stage.markers)
    boundary = (
        max(0, floor((coordinate - end) / width) + 1)
        if forward
        else ceil((coordinate - end) / width) - 1
    )
    if boundary >= 0:
        target = end + boundary * width
        add(
            target,
            order,
            'cycle' if stage.playback == envelfo.PlaybackMode.loop else 'turned',
        )
        if stage.playback == envelfo.PlaybackMode.ping_pong and boundary % 2 == 1:
            add(target, order + 1, 'cycle')
    if coordinate >= end and (coordinate - end) % width == 0:
        boundary = int((coordinate - end) / width)
        add(
            coordinate,
            order,
            'cycle' if stage.playback == envelfo.PlaybackMode.loop else 'turned',
        )
        if stage.playback == envelfo.PlaybackMode.ping_pong and boundary % 2 == 1:
            if state.cursor_order == order:
                candidates.append((state.at, order + 1, 'cycle'))
    return candidates
