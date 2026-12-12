import json
from fractions import Fraction
from pathlib import Path

import pytest
from ufor.envelfo import Envelope

from envelfo.runtime import initial_envelfo
from envelfo.stage_capture import StageEntryEnvelope, StageEntryState

CASE = json.loads(
    (Path(__file__).parents[1] / 'conformance/stage-entry-envelope.json').read_text()
)
DYNAMIC = json.loads(
    (Path(__file__).parents[1] / 'conformance/dynamic-stage-envelope.json').read_text()
)


@pytest.mark.parametrize('case', DYNAMIC['cases'], ids=lambda c: c['name'])
def test_dynamic_controls_preserve_refresh_across_partitions_and_release(
    case: dict[str, object],
) -> None:
    definition = DYNAMIC['definition']
    if 'release_stages' in case:
        definition = definition | {'release': case['release_stages']}
    envelope = StageEntryEnvelope.prepare(
        Envelope.model_validate(definition), DYNAMIC['sample_rate']
    )
    controls = case['controls']
    observations = case['observations']
    assert isinstance(controls, list) and isinstance(observations, list)

    def observe(name: str, frame: int) -> float:
        return next(
            (v for t, n, v in reversed(controls) if n == name and t <= frame), 0.0
        )

    onset = DYNAMIC['onset']
    release = DYNAMIC['release']
    sparse = dense = envelope.start(onset, observe)
    assert envelope.next_boundary(sparse) == 19
    for frame, expected in observations:
        for at in range(dense.at + 1, frame + 1):
            dense = (
                envelope.note_off(dense, at, observe)
                if at == release
                else envelope.settle(dense, at, observe)
            )
        sparse = StageEntryState.model_validate_json(sparse.model_dump_json())
        sparse = (
            envelope.note_off(sparse, frame, observe)
            if frame == release
            else envelope.settle(sparse, frame, observe)
        )
        assert sparse == dense
        assert envelope.value(sparse, frame).value == pytest.approx(expected, abs=1e-14)

    # Note-off takes the prior sample even when the frame has already settled.
    before = envelope.start(onset, observe)
    after = envelope.settle(before, 19, observe)
    with pytest.raises(ValueError, match='Settle'):
        envelope.value(after, 18)
    for state in (before, after):
        state = envelope.note_off(state, 19, lambda *_: 0.0)
        assert envelope.value(state, 19).value == 0.05859375


def test_stage_controls_capture_boundary_values_and_replay_from_snapshots() -> None:
    definition = Envelope.model_validate(CASE['definition'])
    with pytest.raises(ValueError, match='Controlled envelope stages require'):
        initial_envelfo(definition, Fraction(0))
    envelope = StageEntryEnvelope.prepare(definition, CASE['sample_rate'])
    observed: list[list[str | int]] = []

    def observe(name: str, frame: int) -> float:
        observed.append([name, frame])
        return lookup(name, frame)

    def lookup(name: str, frame: int) -> float:
        return next(
            (v for t, n, v in reversed(CASE['controls']) if n == name and t <= frame),
            0.0,
        )

    state = envelope.start(CASE['onset'], observe)
    snapshots = {}
    for frame, expected, status in CASE['observations']:
        state = (
            envelope.note_off(state, frame, observe)
            if frame == CASE['note_off']
            else envelope.settle(state, frame, observe)
        )
        value = envelope.value(state, frame)
        assert value.status == status
        assert value.value == pytest.approx(expected, abs=1e-14)
        snapshots[frame] = state.model_dump_json()
    assert observed == CASE['capture_reads']

    restored = StageEntryState.model_validate_json(snapshots[CASE['snapshot_frame']])
    state = envelope.settle(restored, 14, lookup)
    assert state.model_dump_json() == snapshots[14]
    state = envelope.note_off(state, CASE['note_off'], lookup)
    assert state.model_dump_json() == snapshots[CASE['note_off']]
    restored = StageEntryState.model_validate_json(snapshots[16])
    state = envelope.note_off(restored, 20, lookup)
    assert state.model_dump_json() == snapshots[20]

    frame, outgoing = CASE['release_at_transition']
    state = envelope.note_off(envelope.start(CASE['onset'], lookup), frame, lookup)
    assert envelope.value(state, frame).value == outgoing


@pytest.mark.parametrize('case', CASE['rounding'], ids=lambda c: c['name'])
def test_stage_capture_ceil_follows_exact_boundary_and_fractional_weights(
    case: dict[str, object],
) -> None:
    definition = Envelope.model_validate(
        {
            'segments': [{'duration': case['base'], 'to': 0.5}],
            'release': [{'duration': 0, 'to': 0}],
            'stage_controls': [
                {'phase': 'on', 'segment_index': 0, 'duration_depths': case['depths']}
            ],
        }
    )
    values = case['values']
    assert isinstance(values, dict)
    envelope = StageEntryEnvelope.prepare(definition, CASE['sample_rate'])
    state = envelope.start(0, lambda name, _: values[name])
    assert state.end_frame == case['first_end']
    if state.end_frame is None:
        assert envelope.value(state, 0).status == 'held'
        assert envelope.value(state, 0).value == 0.5


def test_late_sustain_preserves_the_previous_level_with_two_refreshes() -> None:
    envelope = StageEntryEnvelope.prepare(
        Envelope.model_validate(DYNAMIC['definition']), 16
    )
    at = 172_800_003
    reads: list[int] = []

    def observe(name: str, frame: int) -> float:
        reads.append(frame)
        return float(name == 'tail' and frame == at)

    held = envelope.settle(envelope.start(3, observe), 83, observe)
    reads.clear()
    state = envelope.settle(held, at, observe)
    assert reads == [at - 16, at]
    assert envelope.value(state, at).value == 0.75
    release = envelope.note_off(state, at, observe)
    assert envelope.value(release, at).value == 0.5
