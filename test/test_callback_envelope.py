import pytest
from ufor.envelfo import Envelope

from envelfo.callback_envelope import (
    CallbackControl,
    CallbackEnvelope,
    CallbackEnvelopeState,
)


def test_callback_control_keeps_offset_zero_and_reads_queued_events() -> None:
    control = CallbackControl(0.125, ((37, 0.25), (37, 0.5), (79, 1)))
    assert [control.value(t) for t in (0, 16, 32, 37, 48, 79, 80)] == [
        0.125,
        0.5,
        0.5,
        0.5,
        1,
        1,
        1,
    ]
    assert CallbackControl(0.125, ((0, 0.75),)).value(0) == 0.75
    with pytest.raises(ValueError, match='Invalid callback control'):
        CallbackControl(0, ((79, 1), (37, 0.5)))


@pytest.mark.parametrize(('size', 'refresh'), [(256, 1552), (257, 1558)])
def test_callback_envelope_preserves_the_declared_grid_across_restore(
    size: int, refresh: int
) -> None:
    definition = Envelope.model_validate(
        {
            'dynamic_stage_controls': True,
            'segments': [
                {'duration': '1/16 s', 'to': 0.25},
                {'duration': 0, 'to': 0.5},
            ],
            'release': [{'duration': '1/32 s', 'to': 0}],
            'stage_controls': [
                {'phase': 'on', 'segment_index': 0, 'target_depths': {'cc-1': 0.5}}
            ],
        }
    )
    envelope = CallbackEnvelope.prepare(definition, 48000, {'cc-1': 1})
    onset = 512
    release = refresh + 32
    callback = (1544 // size) * size
    before = CallbackControl(0, ())
    during = CallbackControl(0, ((1544 - callback, 1),))
    after = CallbackControl(1, ())
    state = envelope.start()
    value = 0.0
    for frame in range(onset, release):
        start = (frame // size) * size
        control = before if start < callback else during if start == callback else after
        if frame == refresh - 1:
            state = CallbackEnvelopeState.model_validate_json(state.model_dump_json())
        state, output = envelope.sample(state, frame - start, False, {'cc-1': control})
        value = output.value
        target = 0.25 if frame < refresh else 0.75
        assert value == pytest.approx(target * (frame - onset + 1) / 3000, abs=2e-5)
    _, output = envelope.sample(state, release - callback, True, {'cc-1': during})
    assert output.value == pytest.approx(value * (1 - 1 / 1500), abs=2e-7)


@pytest.mark.parametrize(('cc_value', 'entry'), [(0.875, 0.0625), (1.0, 0.75)])
def test_note_off_takes_precedence_over_a_duration_refresh(
    cc_value: float, entry: float
) -> None:
    definition = Envelope.model_validate(
        {
            'dynamic_stage_controls': True,
            'segments': [
                {'duration': '4 s', 'to': 0.25},
                {'duration': '1 s', 'to': 0.5},
            ],
            'release': [{'duration': '1 s', 'to': 0}],
            'stage_controls': [
                {
                    'phase': 'on',
                    'segment_index': 0,
                    'target_depths': {'cc-1': 0.5},
                    'duration_depths': {'cc-1': '-4 s'},
                }
            ],
        }
    )
    envelope = CallbackEnvelope.prepare(definition, 16, {'cc-1': 1})
    controls = {'cc-1': CallbackControl(0, ((16, cc_value),))}
    state = envelope.start()
    for offset in range(16):
        state, _ = envelope.sample(state, offset, False, controls)
    _, next_attack = envelope.sample(state, 16, False, controls)
    _, release = envelope.sample(state, 16, True, controls)
    assert next_attack.value == pytest.approx(entry + (0.5 - entry) / 16, abs=1e-7)
    assert release.value == pytest.approx(0.0625 * (1 - 1 / 16), abs=1e-7)
