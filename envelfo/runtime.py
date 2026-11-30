"""NumPy-free scalar and staged Envelfo execution."""

from fractions import Fraction
from math import ceil, floor, isfinite
from typing import Literal

from ufor import control, envelfo, envelope, lfo, oscillator, segments
from ufor.approach import ExponentialApproach, resolve_segments

from . import random


def latch_value(value: float, previous: float | None) -> float:
    """Capture on activation or when delivery has cleared the previous value."""
    return value if previous is None else previous


def slew_value(
    body: envelfo.Slew, value: float, previous: float | None, seconds: Fraction
) -> float:
    """Limit one observation in signal units per second, without overshoot."""
    if previous is None:
        return value if body.initial is None else body.initial
    elapsed = float(seconds)
    if value >= previous:
        return min(value, previous + body.rise * elapsed)
    return max(value, previous - body.fall * elapsed)


def threshold_value(
    body: envelfo.Threshold, value: float, previous: float | None
) -> tuple[float, str | None]:
    """Observe one grid sample; initialization is silent and deadband holds state."""
    output = float(value >= body.upper) if previous is None else previous
    if previous == 0 and value >= body.upper:
        return 1.0, 'rising'
    if previous == 1 and value <= body.lower:
        return 0.0, 'falling'
    return output, None


def transform_value(
    body: envelfo.Sum | envelfo.Product | envelfo.Affine | envelfo.Quantize,
    signals: dict[str, float],
) -> float:
    if isinstance(body, envelfo.Quantize):
        return envelfo.quantize_value(body, signals[body.input])
    if isinstance(body, envelfo.Affine):
        return body.offset + body.scale * signals[body.input]
    value = 0.0 if isinstance(body, envelfo.Sum) else 1.0
    for name in body.inputs:
        if isinstance(body, envelfo.Sum):
            value += signals[name]
        else:
            value *= signals[name]
    return value


def initial_envelfo(
    definition: envelfo.EnveLFO, at: Fraction, *, seed: int = 0
) -> envelfo.EnvelfoState:
    if isinstance(definition, envelfo.Envelope) and _captured(definition):
        assert isinstance(definition.initial, float)
        parts = _resolve_phase(definition.segments, definition.initial)
        body = definition.model_copy(
            update={
                'segments': parts,
                'release': [segments.Segment(duration=0, to=definition.initial)]
                if definition.release
                else [],
            }
        )
        state = initial_envelfo(body, at, seed=seed)
        return state.model_copy(
            update={
                'runtime': state.runtime.model_copy(update={'resolved_segments': parts})
            }
        )
    if isinstance(definition, envelfo.SampleHold):
        random_state, word = random.random_word(seed)
        return envelfo.EnvelfoState(
            runtime=envelfo.SampleHoldState(
                at=at,
                value=definition.minimum
                + (definition.maximum - definition.minimum) * ((word >> 11) / 2**53),
                random_state=random_state,
            )
        )
    if isinstance(definition, envelfo.LFO):
        assert isinstance(definition.rate, Fraction)
        return envelfo.EnvelfoState(
            runtime=envelfo.LFOState(
                at=at,
                position=envelfo.EnvelfoPosition(
                    at=at, coordinate=definition.phase, rate=definition.rate
                ),
            )
        )
    if isinstance(definition, envelfo.Stages):
        stage = next(s for s in definition.stages if s.name == definition.initial_stage)
        initial = (
            stage.envelfo.initial
            if isinstance(stage.envelfo, envelfo.Envelope)
            else 0.0
        )
        assert isinstance(initial, float)
        return envelfo.EnvelfoState(
            runtime=envelfo.StageState(
                at=at,
                stage=stage.name,
                entry_value=initial,
                position=_initial_position(stage.envelfo, at),
            )
        )
    if not isinstance(definition, envelfo.Envelope):
        raise ValueError('envelfo reference must be materialized before use')
    if not isinstance(definition.initial, float):
        raise ValueError('current envelope initial requires a parent stage')
    return envelfo.EnvelfoState(
        runtime=envelfo.EnvelopeState(
            at=at,
            phase='idle' if definition.release or definition.start == 'event' else 'on',
            start_value=definition.initial,
            position=_initial_position(definition, at).model_copy(
                update={
                    'coordinate': Fraction(1)
                    if not any(
                        not isinstance(s, segments.Segment) or s.duration
                        for s in definition.segments
                    )
                    else Fraction(0)
                }
            ),
        )
    )


def envelfo_at(
    definition: envelfo.EnveLFO,
    state: envelfo.EnvelfoState,
    at: Fraction,
    *,
    tempo_map: control.TempoMap | None = None,
) -> envelfo.EnvelfoValue:
    """Observe a value with host seconds for transport LFOs with a fallback rate."""
    if isinstance(definition, envelfo.Envelope) and _captured(definition):
        return envelfo_at(resolved_envelope(definition, state), state, at)
    if isinstance(definition, envelfo.SampleHold) and isinstance(
        state.runtime, envelfo.SampleHoldState
    ):
        if at < state.runtime.at:
            raise ValueError('sample-and-hold observation precedes its state')
        return envelfo.EnvelfoValue(
            value=state.runtime.value, weight=1.0, status='held'
        )
    if isinstance(definition, envelfo.LFO) and isinstance(
        state.runtime, envelfo.LFOState
    ):
        position = state.runtime.position
        if definition.position_driver == envelfo.PositionDriver.transport:
            assert isinstance(definition.rate, Fraction)
            stopped_rate = definition.stopped_rate_hz
            if stopped_rate is None:
                turns = definition.rate * at
            else:
                if tempo_map is None:
                    raise ValueError('Transport LFO fallback requires a host tempo map')
                control.elapsed(at, position.at)
                turns = (
                    definition.rate * tempo_map.beat_at(at)
                    if tempo_map.running_at(at)
                    else stopped_rate * tempo_map.stopped_duration(position.at, at)
                )
            return envelfo.EnvelfoValue(
                value=definition.center
                + definition.depth
                * oscillator.shape_value(
                    definition.shape,
                    (definition.phase + turns) % 1,
                    definition.duty_cycle,
                ),
                weight=1.0,
                status='running',
            )
        coordinate = _coordinate_at(position, at)
        age = _age_at(position, at)
        weight = lfo.activation_weight(age, definition.delay, definition.fade_in)
        return envelfo.EnvelfoValue(
            value=definition.center
            + definition.depth
            * oscillator.shape_value(
                definition.shape, coordinate % 1, definition.duty_cycle
            ),
            weight=weight,
            status='running',
        )
    if isinstance(definition, envelfo.Stages) and isinstance(
        state.runtime, envelfo.StageState
    ):
        return advance_envelfo(definition, state, at).value
    if isinstance(definition, envelfo.Envelope) and isinstance(
        state.runtime, envelfo.EnvelopeState
    ):
        return _envelope_value(definition, state.runtime, at)
    raise ValueError('envelfo state does not match its definition')


def envelfo_event(
    definition: envelfo.EnveLFO,
    state: envelfo.EnvelfoState,
    event: envelfo.EnvelfoEvent,
) -> envelfo.EnvelfoState:
    if isinstance(definition, envelfo.Envelope) and _captured(definition):
        runtime = state.runtime
        assert isinstance(runtime, envelfo.EnvelopeState)
        body = resolved_envelope(definition, state)
        observed = envelfo_at(body, state, event.at)
        parts = runtime.resolved_segments
        if (
            event.action == 'note_off'
            and definition.release
            and runtime.phase == 'on'
            and observed.status != 'complete'
        ):
            parts = _resolve_phase(definition.release, observed.value)
            body = body.model_copy(update={'release': parts})
        elif (
            event.action == 'start'
            or event.action == 'note_on'
            and definition.start == 'activation'
        ) and (
            observed.status not in ('running', 'held')
            or definition.retrigger != envelope.Retrigger.ignore
        ):
            assert isinstance(definition.initial, float)
            value = (
                observed.value
                if definition.retrigger == envelope.Retrigger.current
                else definition.initial
            )
            parts = _resolve_phase(definition.segments, value)
            body = body.model_copy(update={'segments': parts})
        result = envelfo_event(body, state, event)
        return result.model_copy(
            update={
                'runtime': result.runtime.model_copy(
                    update={'resolved_segments': parts}
                )
            }
        )
    if isinstance(definition, envelfo.SampleHold) and isinstance(
        state.runtime, envelfo.SampleHoldState
    ):
        control.check_order(state.runtime.at, state.runtime.ordinal, event)
        if event.action not in (
            'sample',
            'note_on',
            'note_off',
            'pause',
            'resume',
            'seek',
            'shift',
            'reverse',
        ):
            raise ValueError('sample-and-hold does not accept this event')
        runtime = state.runtime
        if event.action == 'sample':
            random_state, word = random.random_word(runtime.random_state)
            runtime = runtime.model_copy(
                update={
                    'value': definition.minimum
                    + (definition.maximum - definition.minimum)
                    * ((word >> 11) / 2**53),
                    'random_state': random_state,
                }
            )
        return envelfo.EnvelfoState(
            runtime=runtime.model_copy(
                update={'at': event.at, 'ordinal': event.ordinal}
            )
        )
    if definition.position_driver == envelfo.PositionDriver.transport:
        raise ValueError('transport-position LFO does not accept phase commands')
    if isinstance(definition, envelfo.Stages) and isinstance(
        state.runtime, envelfo.StageState
    ):
        return advance_envelfo(definition, state, event.at, event).state
    if isinstance(definition, envelfo.LFO) and isinstance(
        state.runtime, envelfo.LFOState
    ):
        if event.action == 'advance':
            raise ValueError('LFOs do not accept advance events')
        if event.action == 'cue':
            raise ValueError('LFOs do not accept cue events')
        if event.action == 'sample':
            raise ValueError('LFOs do not accept sample events')
        control.check_order(state.runtime.at, state.runtime.ordinal, event)
        position = _position_at(state.runtime.position, event.at)
        if event.action in ('note_on', 'reset', 'transport'):
            if (
                event.action == 'reset'
                or (event.action == 'note_on' and definition.reset == lfo.Reset.trigger)
                or (
                    event.action == 'transport'
                    and definition.reset == lfo.Reset.transport
                )
            ):
                position = position.model_copy(
                    update={'coordinate': definition.phase, 'age': Fraction(0)}
                )
        else:
            position = _position_command(position, event)
        return envelfo.EnvelfoState(
            runtime=envelfo.LFOState(
                at=event.at, ordinal=event.ordinal, position=position
            )
        )
    if isinstance(definition, envelfo.Envelope) and isinstance(
        state.runtime, envelfo.EnvelopeState
    ):
        if event.action in ('cue', 'reset', 'transport', 'rate', 'sample'):
            raise ValueError('envelopes do not accept this event')
        indefinite = _indefinite(definition)
        if indefinite and event.action in ('seek', 'shift'):
            raise ValueError(
                'indefinite envelopes do not accept normalized position events'
            )
        control.check_order(state.runtime.at, state.runtime.ordinal, event)
        runtime = state.runtime
        position = _position_at(runtime.position, event.at)
        phase = runtime.phase
        start_value = runtime.start_value
        traversals = runtime.traversals
        complete_coordinate = runtime.complete_coordinate
        segment_index = runtime.segment_index
        if (
            phase == 'on'
            and complete_coordinate is None
            and definition.repeat_count is not None
        ):
            crossed, boundary = _repeat_crossings(
                definition,
                runtime.position,
                event.at,
                definition.repeat_count - traversals,
            )
            traversals += crossed
            if boundary is not None:
                position = position.model_copy(update={'coordinate': boundary})
                complete_coordinate = _repeat_boundary_coordinate(
                    definition, boundary, runtime.position.direction
                )
        observed = _envelope_value(definition, runtime, event.at)
        if event.action == 'start' or (
            event.action == 'note_on' and definition.start == 'activation'
        ):
            active = observed.status in ('running', 'held')
            if not active or definition.retrigger != envelope.Retrigger.ignore:
                assert isinstance(definition.initial, float)
                start_value = (
                    observed.value
                    if definition.retrigger == envelope.Retrigger.current
                    else definition.initial
                )
                phase = 'on'
                traversals = 0
                complete_coordinate = None
                segment_index = 0
                position = position.model_copy(
                    update={
                        'coordinate': Fraction(0),
                        'age': Fraction(0),
                        'rate': Fraction(1)
                        if indefinite
                        else _envelope_rate(definition.segments),
                    }
                )
        elif event.action == 'note_off':
            if definition.release and phase == 'on' and observed.status != 'complete':
                phase = 'release'
                start_value = observed.value
                segment_index = 0
                position = position.model_copy(
                    update={
                        'coordinate': Fraction(0),
                        'age': Fraction(0),
                        'rate': Fraction(1)
                        if indefinite
                        else _envelope_rate(definition.release),
                    }
                )
        elif event.action == 'advance':
            if phase == 'idle':
                raise ValueError('advance requires an active indefinite segment')
            active_segments = (
                definition.release if phase == 'release' else definition.segments
            )
            segment_index, start_value = _advance_segment(
                active_segments,
                segment_index,
                start_value,
                position.coordinate,
                indefinite,
            )
            position = position.model_copy(update={'coordinate': Fraction(0)})
        else:
            position = _position_command(position, event)
            if event.action == 'shift' and (
                phase == 'release' or definition.playback == envelfo.PlaybackMode.once
            ):
                position = position.model_copy(
                    update={
                        'coordinate': max(
                            Fraction(0), min(Fraction(1), position.coordinate)
                        )
                    }
                )
        return envelfo.EnvelfoState(
            runtime=envelfo.EnvelopeState(
                at=event.at,
                ordinal=event.ordinal,
                phase=phase,
                start_value=start_value,
                position=position,
                traversals=traversals,
                complete_coordinate=complete_coordinate,
                segment_index=segment_index,
            )
        )
    raise ValueError('envelfo state does not match its definition')


def choke_release(
    definition: envelfo.Envelope,
    state: envelfo.EnvelfoState,
    at: Fraction,
    ordinal: int,
    time_constant_seconds: float,
) -> envelfo.EnvelfoState:
    """Capture a choke release or shorten a still-running release exponential."""
    if not definition.release or not isinstance(
        first := definition.release[0], ExponentialApproach
    ):
        raise ValueError(
            'choke release requires a first captured exponential release segment'
        )
    if not isfinite(time_constant_seconds) or time_constant_seconds < 0:
        raise ValueError('invalid choke release time constant')
    runtime = state.runtime
    if (
        not isinstance(runtime, envelfo.EnvelopeState)
        or runtime.resolved_segments is None
    ):
        raise ValueError('captured Envelope requires resolved continuation state')
    event = control.ControlEvent(at=at, ordinal=ordinal)
    control.check_order(runtime.at, runtime.ordinal, event)
    previous_end = envelope_complete_at(definition, state)
    if previous_end is not None and at >= previous_end:
        return state
    position = _position_at(runtime.position, at)
    accepted = {'at': at, 'ordinal': ordinal, 'position': position}
    parts = runtime.resolved_segments
    can_shorten = (
        previous_end is not None
        and bool(parts)
        and parts[0].curve != 0
        and max(Fraction(0), position.coordinate)
        * sum((p.duration for p in parts), Fraction(0))
        < parts[0].duration
    )
    if runtime.phase == 'on' or can_shorten:
        observed = envelfo_at(definition, state, at)
        if observed.status != 'complete':
            release = [
                first.model_copy(update={'time_constant': time_constant_seconds}),
                *definition.release[1:],
            ]
            resolved = _resolve_phase(release, observed.value)
            total = sum((p.duration for p in resolved), Fraction(0))
            if previous_end is None or total < previous_end - at:
                accepted.update(
                    phase='release',
                    start_value=observed.value,
                    segment_index=0,
                    resolved_segments=resolved,
                    position=envelfo.EnvelfoPosition(
                        at=at,
                        coordinate=Fraction(0),
                        rate=Fraction(1) / total if total else Fraction(0),
                    ),
                )
    return state.model_copy(update={'runtime': runtime.model_copy(update=accepted)})


def envelope_complete_at(
    definition: envelfo.Envelope, state: envelfo.EnvelfoState
) -> Fraction | None:
    """Release completion in the owning clock, or None while completion is unbounded."""
    if _captured(definition):
        return envelope_complete_at(resolved_envelope(definition, state), state)
    runtime = state.runtime
    if not isinstance(runtime, envelfo.EnvelopeState):
        raise ValueError('Envelope completion requires Envelope state')
    if runtime.phase != 'release':
        return None
    parts = definition.release[runtime.segment_index :]
    if any(isinstance(s, segments.IndefiniteSegment) for s in parts):
        return None
    total = sum(
        (s.duration for s in parts if isinstance(s, segments.Segment)), Fraction(0)
    )
    position = runtime.position
    target = total if _indefinite(definition) else Fraction(1)
    if not total or position.coordinate >= target:
        return position.at
    if position.paused or position.direction == -1 or not position.rate:
        return None
    return position.at + (target - position.coordinate) / position.rate


def advance_envelfo(
    definition: envelfo.EnveLFO,
    state: envelfo.EnvelfoState,
    at: Fraction,
    event: envelfo.EnvelfoEvent | None = None,
) -> envelfo.EnvelfoAdvance:
    """Advance a staged Envelfo, returning its state and ordered output events."""
    body = definition
    runtime = state.runtime
    if not isinstance(body, envelfo.Stages) or not isinstance(
        runtime, envelfo.StageState
    ):
        raise ValueError('advance_envelfo requires staged Envelfo state')
    control.elapsed(at, runtime.at)
    if event is not None:
        if event.at != at:
            raise ValueError('Envelfo event time must equal the advance boundary')
        control.check_order(runtime.at, runtime.ordinal, event)
    current, emitted = _advance_stages(body, runtime, at, event is None)
    if event is not None:
        if event.action in ('pause', 'resume', 'reverse', 'seek', 'shift', 'rate'):
            stage = next(s.envelfo for s in body.stages if s.name == current.stage)
            if (
                event.action in ('seek', 'shift')
                and isinstance(stage, envelfo.Envelope)
                and _indefinite(stage)
            ):
                raise ValueError(
                    'indefinite envelopes do not accept normalized position events'
                )
            position = _position_command(_position_at(current.position, at), event)
            if (
                event.action == 'shift'
                and isinstance(stage, envelfo.Envelope)
                and stage.playback == envelfo.PlaybackMode.once
            ):
                position = position.model_copy(
                    update={
                        'coordinate': max(
                            Fraction(0), min(Fraction(1), position.coordinate)
                        )
                    }
                )
            current = current.model_copy(
                update={
                    'position': position,
                    'cursor_order': -1,
                }
            )
        elif event.action == 'advance':
            stage = next(s.envelfo for s in body.stages if s.name == current.stage)
            if not isinstance(stage, envelfo.Envelope) or current.completed:
                raise ValueError('advance requires an active indefinite segment')
            position = _position_at(current.position, at)
            index, value = _advance_segment(
                stage.segments,
                current.segment_index,
                current.entry_value,
                position.coordinate,
                _indefinite(stage),
            )
            current = current.model_copy(
                update={
                    'at': at,
                    'segment_index': index,
                    'entry_value': value,
                    'stage_done': False,
                    'position': position.model_copy(update={'coordinate': Fraction(0)}),
                    'cursor_order': -1,
                }
            )
            current, output = _advance_stages(body, current, at, True)
            emitted.extend(output)
        else:
            key = f'cue.{event.cue}' if event.action == 'cue' else event.action
            activation = current.activation
            current, output = _stage_transition(body, current, at, key)
            emitted.extend(output)
            if current.activation == activation and not current.completed:
                current, output = _advance_stages(body, current, at, True)
                emitted.extend(output)
        current = current.model_copy(
            update={
                'at': at,
                'ordinal': event.ordinal,
                'cursor_order': current.cursor_order,
            }
        )
    value = _stage_value(body, current, at)
    return envelfo.EnvelfoAdvance(
        state=envelfo.EnvelfoState(runtime=current), value=value, events=emitted
    )


def next_stage_event(
    body: envelfo.Stages,
    state: envelfo.StageState,
    limit: Fraction,
    inclusive: bool = True,
) -> tuple[Fraction, int, str] | None:
    """Find the next natural boundary without advancing state or emitting events."""
    if state.completed:
        return None
    stage = next(s.envelfo for s in body.stages if s.name == state.stage)
    if (
        isinstance(stage, envelfo.Envelope)
        and _indefinite(stage)
        and not state.stage_done
        and all(
            isinstance(s, segments.Segment) and s.duration == 0
            for s in stage.segments[state.segment_index :]
        )
    ):
        return (
            (state.at, 0, 'done')
            if (state.at <= limit if inclusive else state.at < limit)
            else None
        )
    candidates: list[tuple[Fraction, int, str]] = []
    position = state.position
    if position.paused or not position.rate:
        return None
    start = position.coordinate
    forward = position.direction == 1
    if isinstance(stage, envelfo.Envelope):
        if _indefinite(stage):
            remaining = stage.segments[state.segment_index :]
            if any(isinstance(s, segments.IndefiniteSegment) for s in remaining):
                return None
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
    available = [
        c for c in candidates if (c[0] <= limit if inclusive else c[0] < limit)
    ]
    if not available:
        return None
    return (
        min(available)
        if forward
        else min(
            available,
            key=lambda c: (
                c[0],
                c[1] if c[2] in ('turned', 'cycle') else -c[1],
            ),
        )
    )


def resolved_envelope(
    body: envelfo.Envelope, state: envelfo.EnvelfoState
) -> envelfo.Envelope:
    """Materialize the active phase from captured state for host block adapters."""
    if not _captured(body):
        return body
    runtime = state.runtime
    if (
        not isinstance(runtime, envelfo.EnvelopeState)
        or runtime.resolved_segments is None
    ):
        raise ValueError('captured Envelope requires resolved continuation state')
    assert isinstance(body.initial, float)
    return body.model_copy(
        update={
            'segments': runtime.resolved_segments
            if runtime.phase != 'release'
            else [segments.Segment(duration=0, to=body.initial)],
            'release': runtime.resolved_segments
            if runtime.phase == 'release'
            else [segments.Segment(duration=0, to=body.initial)]
            if body.release
            else [],
        }
    )


def _captured(body: envelfo.Envelope) -> bool:
    if body.stage_controls:
        raise ValueError('Controlled envelope stages require StageEntryEnvelope')
    return any(
        isinstance(s, ExponentialApproach) for s in [*body.segments, *body.release]
    )


def _resolve_phase(
    parts: list[segments.Segment | segments.IndefiniteSegment | ExponentialApproach],
    initial: float,
) -> list[segments.Segment]:
    if any(isinstance(s, segments.IndefiniteSegment) for s in parts):
        raise ValueError('captured envelopes cannot contain indefinite holds')
    return resolve_segments(
        [s for s in parts if not isinstance(s, segments.IndefiniteSegment)], initial
    )


def _envelope_rate(
    parts: list[segments.Segment | segments.IndefiniteSegment | ExponentialApproach],
) -> Fraction:
    if any(isinstance(s, segments.IndefiniteSegment) for s in parts):
        return Fraction(1)
    duration = sum(
        (s.duration for s in parts if isinstance(s, segments.Segment)), Fraction(0)
    )
    return Fraction(1, 1) / duration if duration else Fraction(0)


def _loop_bounds(body: envelfo.Envelope) -> tuple[Fraction, Fraction]:
    if body.loop_start is None or body.loop_end is None:
        return Fraction(0), Fraction(1)
    positions = {m.name: m.position for m in body.markers}
    return positions[body.loop_start], positions[body.loop_end]


def _envelope_coordinate(
    coordinate: Fraction, body: envelfo.Envelope, release: bool = False
) -> Fraction:
    mode = envelfo.PlaybackMode.once if release else body.playback
    start, end = _loop_bounds(body)
    if start or end != 1:
        if coordinate < end:
            return max(Fraction(0), coordinate)
        width = end - start
        if mode == envelfo.PlaybackMode.loop:
            return start + (coordinate - end) % width
        if mode == envelfo.PlaybackMode.ping_pong:
            position = (coordinate - end) % (2 * width)
            return end - position if position <= width else start + position - width
    if mode == envelfo.PlaybackMode.loop:
        return coordinate % 1
    if mode == envelfo.PlaybackMode.ping_pong:
        position = coordinate % 2
        return position if position <= 1 else 2 - position
    return max(Fraction(0), min(Fraction(1), coordinate))


def _repeat_crossings(
    body: envelfo.Envelope,
    position: envelfo.EnvelfoPosition,
    at: Fraction,
    remaining: int,
) -> tuple[int, Fraction | None]:
    start, end = _loop_bounds(body)
    width = end - start
    coordinate = position.coordinate
    target = _coordinate_at(position, at)
    if position.paused or not position.rate or target == coordinate:
        return 0, None
    if position.direction == 1:
        first = (
            end + max(0, floor((coordinate - end) / width) + 1) * width
            if body.loop_start is not None
            else floor(coordinate) + 1
        )
        crossed = max(0, floor((target - first) / width) + 1)
        boundary = first + (remaining - 1) * width
    else:
        first = (
            end + (ceil((coordinate - end) / width) - 1) * width
            if body.loop_start is not None
            else ceil(coordinate) - 1
        )
        crossed = (
            max(0, floor((first - target) / width) + 1)
            if body.loop_start is None or first >= end
            else 0
        )
        boundary = first - (remaining - 1) * width
    return min(crossed, remaining), boundary if crossed >= remaining else None


def _repeat_boundary_coordinate(
    body: envelfo.Envelope, boundary: Fraction, direction: int
) -> Fraction:
    if body.playback == envelfo.PlaybackMode.loop:
        start, end = _loop_bounds(body)
        return end if direction == 1 else start
    return _envelope_coordinate(boundary, body)


def _initial_position(
    body: envelfo.LFO | envelfo.Envelope, at: Fraction
) -> envelfo.EnvelfoPosition:
    if isinstance(body, envelfo.LFO):
        assert isinstance(body.rate, Fraction)
        return envelfo.EnvelfoPosition(at=at, coordinate=body.phase, rate=body.rate)
    return envelfo.EnvelfoPosition(
        at=at,
        coordinate=Fraction(0),
        rate=Fraction(1) if _indefinite(body) else _envelope_rate(body.segments),
    )


def _indefinite(body: envelfo.Envelope) -> bool:
    return any(
        isinstance(s, segments.IndefiniteSegment)
        for s in [*body.segments, *body.release]
    )


def _segment_value(
    parts: list[segments.Segment | segments.IndefiniteSegment | ExponentialApproach],
    index: int,
    initial: float,
    elapsed: Fraction,
) -> tuple[float, Literal['running', 'held', 'complete'], int]:
    value = initial
    elapsed = max(Fraction(0), elapsed)
    for offset, part in enumerate(parts[index:], index):
        if isinstance(part, ExponentialApproach):
            raise ValueError('captured stage must be resolved before observation')
        if isinstance(part, segments.IndefiniteSegment):
            return value, 'held', offset
        if elapsed < part.duration:
            return (
                value
                + (part.to - value)
                * envelope.segment_progress(float(elapsed / part.duration), part),
                'running',
                offset,
            )
        elapsed -= part.duration
        value = part.to
    return value, 'complete', len(parts)


def _advance_segment(
    parts: list[segments.Segment | segments.IndefiniteSegment | ExponentialApproach],
    index: int,
    initial: float,
    elapsed: Fraction,
    indefinite: bool,
) -> tuple[int, float]:
    if not indefinite:
        raise ValueError('advance requires an active indefinite segment')
    value, status, current = _segment_value(parts, index, initial, elapsed)
    if status != 'held':
        raise ValueError('advance requires an active indefinite segment')
    return current + 1, value


def _coordinate_at(position: envelfo.EnvelfoPosition, at: Fraction) -> Fraction:
    elapsed = control.elapsed(at, position.at)
    if position.paused:
        return position.coordinate
    return position.coordinate + position.direction * position.rate * elapsed


def _age_at(position: envelfo.EnvelfoPosition, at: Fraction) -> Fraction:
    elapsed = control.elapsed(at, position.at)
    return position.age if position.paused else position.age + elapsed


def _position_at(
    position: envelfo.EnvelfoPosition, at: Fraction
) -> envelfo.EnvelfoPosition:
    return position.model_copy(
        update={
            'at': at,
            'coordinate': _coordinate_at(position, at),
            'age': _age_at(position, at),
        }
    )


def _position_command(
    position: envelfo.EnvelfoPosition, event: envelfo.EnvelfoEvent
) -> envelfo.EnvelfoPosition:
    if event.action == 'pause':
        return position.model_copy(update={'paused': True})
    if event.action == 'resume':
        return position.model_copy(update={'paused': False})
    if event.action == 'reverse':
        return position.model_copy(update={'direction': -position.direction})
    if event.action == 'seek':
        assert event.position is not None
        return position.model_copy(update={'coordinate': event.position})
    if event.action == 'shift':
        assert event.offset is not None
        return position.model_copy(
            update={'coordinate': position.coordinate + event.offset}
        )
    if event.action == 'rate':
        assert event.rate is not None
        return position.model_copy(update={'rate': event.rate})
    return position


def _envelope_value(
    body: envelfo.Envelope, state: envelfo.EnvelopeState, at: Fraction
) -> envelfo.EnvelfoValue:
    if state.phase == 'idle':
        assert isinstance(body.initial, float)
        return envelfo.EnvelfoValue(value=body.initial, weight=1, status='idle')
    parts = body.release if state.phase == 'release' else body.segments
    if _indefinite(body):
        value, status, _ = _segment_value(
            parts,
            state.segment_index,
            state.start_value,
            _coordinate_at(state.position, at),
        )
        if status == 'complete' and state.phase == 'on' and body.hold and body.release:
            status = 'held'
        return envelfo.EnvelfoValue(value=value, weight=1, status=status)
    finite = [s for s in parts if isinstance(s, segments.Segment)]
    duration = sum((s.duration for s in finite), Fraction(0))
    complete_coordinate = state.complete_coordinate
    if (
        complete_coordinate is None
        and state.phase == 'on'
        and body.repeat_count is not None
    ):
        _, boundary = _repeat_crossings(
            body, state.position, at, body.repeat_count - state.traversals
        )
        if boundary is not None:
            complete_coordinate = _repeat_boundary_coordinate(
                body, boundary, state.position.direction
            )
    coordinate = (
        complete_coordinate
        if complete_coordinate is not None
        else _envelope_coordinate(
            _coordinate_at(state.position, at), body, state.phase != 'on'
        )
        if duration
        else Fraction(1)
    )
    value = envelope.curve_at(
        envelope.Curve(initial=state.start_value, segments=finite),
        coordinate * duration,
    )
    if complete_coordinate is not None:
        status = 'complete'
    elif state.phase == 'on' and body.playback != envelfo.PlaybackMode.once:
        status = 'running'
    elif coordinate < 1:
        status = 'running'
    elif state.phase == 'on' and body.hold and body.release:
        status = 'held'
    else:
        status = 'complete'
    return envelfo.EnvelfoValue(value=value, weight=1, status=status)


def _advance_stages(
    body: envelfo.Stages, state: envelfo.StageState, at: Fraction, inclusive: bool
) -> tuple[envelfo.StageState, list[envelfo.EnvelfoOutputEvent]]:
    emitted: list[envelfo.EnvelfoOutputEvent] = []
    while (natural := next_stage_event(body, state, at, inclusive)) is not None:
        time, order, port = natural
        stage = state.stage
        activation = state.activation
        state = state.model_copy(
            update={
                'at': time,
                'ordinal': state.ordinal if state.at == time else -1,
                'cursor_order': order,
                'stage_done': state.stage_done or port == 'done',
                'position': _position_at(state.position, time),
            }
        )
        envelope = next(s.envelfo for s in body.stages if s.name == stage)
        if (
            isinstance(envelope, envelfo.Envelope)
            and envelope.repeat_count is not None
            and port
            == ('cycle' if envelope.playback == envelfo.PlaybackMode.loop else 'turned')
        ):
            state = state.model_copy(update={'traversals': state.traversals + 1})
        final_repeat = (
            isinstance(envelope, envelfo.Envelope)
            and envelope.repeat_count is not None
            and state.traversals == envelope.repeat_count
            and port
            == ('cycle' if envelope.playback == envelfo.PlaybackMode.loop else 'turned')
        )
        emitted.append(
            envelfo.EnvelfoOutputEvent(
                at=time,
                port='stage.done' if port == 'done' else port,
                stage=stage,
                activation=activation,
            )
        )
        if final_repeat:
            assert isinstance(envelope, envelfo.Envelope)
            start, end = _loop_bounds(envelope)
            if (
                envelope.playback == envelfo.PlaybackMode.ping_pong
                and (state.position.coordinate - end) / (end - start) % 2 == 1
            ):
                emitted.append(
                    envelfo.EnvelfoOutputEvent(
                        at=time, port='cycle', stage=stage, activation=activation
                    )
                )
            emitted.append(
                envelfo.EnvelfoOutputEvent(
                    at=time, port='stage.done', stage=stage, activation=activation
                )
            )
        state, output = _stage_transition(body, state, time, f'stage.{port}')
        emitted.extend(output)
        if final_repeat and state.stage == stage and state.activation == activation:
            state, output = _stage_transition(body, state, time, 'stage.done')
            emitted.extend(output)
            if state.stage == stage and state.activation == activation:
                value = _stage_value(body, state, time).value
                state = state.model_copy(
                    update={'completed': True, 'complete_value': value}
                )
        if len(emitted) > 4096:
            raise ValueError('Envelfo event capacity exceeded')
    if inclusive:
        state = state.model_copy(
            update={
                'at': at,
                'ordinal': state.ordinal if state.at == at else -1,
                'cursor_order': -1 if state.at != at else state.cursor_order,
                'position': _position_at(state.position, at),
            }
        )
    return state, emitted


def _named_loop_candidates(
    stage: envelfo.Envelope, state: envelfo.StageState
) -> list[tuple[Fraction, int, str]]:
    start, end = _loop_bounds(stage)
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


def _stage_transition(
    body: envelfo.Stages, state: envelfo.StageState, at: Fraction, event: str
) -> tuple[envelfo.StageState, list[envelfo.EnvelfoOutputEvent]]:
    if state.completed:
        return state, []
    transition = next(
        (
            t
            for t in body.transitions
            if state.stage in t.from_stages and t.event == event
        ),
        None,
    )
    if transition is None:
        return state, []
    value = _stage_value(body, state, at).value
    if isinstance(transition.action, envelfo.EnterStage):
        target = next(
            s.envelfo for s in body.stages if s.name == transition.action.stage
        )
        entry = (
            value
            if isinstance(target, envelfo.Envelope) and target.initial == 'current'
            else target.initial
            if isinstance(target, envelfo.Envelope)
            else value
        )
        assert isinstance(entry, float)
        return (
            envelfo.StageState(
                at=at,
                ordinal=state.ordinal,
                stage=transition.action.stage,
                entry_value=entry,
                position=_initial_position(target, at).model_copy(
                    update={
                        'paused': state.position.paused,
                        'direction': state.position.direction,
                    }
                ),
                activation=state.activation + 1,
            ),
            [],
        )
    return (
        state.model_copy(update={'at': at, 'completed': True, 'complete_value': value}),
        [
            envelfo.EnvelfoOutputEvent(
                at=at, port='done', stage=state.stage, activation=state.activation
            )
        ],
    )


def _stage_value(
    body: envelfo.Stages, state: envelfo.StageState, at: Fraction
) -> envelfo.EnvelfoValue:
    if state.completed:
        assert state.complete_value is not None
        return envelfo.EnvelfoValue(
            value=state.complete_value, weight=1, status='complete'
        )
    stage = next(s.envelfo for s in body.stages if s.name == state.stage)
    position = state.position
    coordinate = _coordinate_at(position, at)
    if isinstance(stage, envelfo.LFO):
        phase = coordinate % 1
        age = _age_at(position, at)
        weight = lfo.activation_weight(age, stage.delay, stage.fade_in)
        value = stage.center + stage.depth * weight * oscillator.shape_value(
            stage.shape, phase, stage.duty_cycle
        )
        return envelfo.EnvelfoValue(value=value, weight=1, status='running')
    if _indefinite(stage):
        value, status, _ = _segment_value(
            stage.segments, state.segment_index, state.entry_value, coordinate
        )
        return envelfo.EnvelfoValue(
            value=value, weight=1, status='held' if status == 'complete' else status
        )
    finite = [s for s in stage.segments if isinstance(s, segments.Segment)]
    curve = envelope.Curve(initial=state.entry_value, segments=finite)
    duration = sum((s.duration for s in finite), Fraction(0))
    bounded = _envelope_coordinate(coordinate, stage)
    complete = stage.repeat_count is not None and state.traversals >= stage.repeat_count
    if complete:
        bounded = _repeat_boundary_coordinate(stage, coordinate, position.direction)
    value = envelope.curve_at(curve, bounded * duration)
    return envelfo.EnvelfoValue(
        value=value,
        weight=1,
        status='complete'
        if complete
        else 'running'
        if stage.playback != envelfo.PlaybackMode.once or bounded < 1
        else 'held',
    )
