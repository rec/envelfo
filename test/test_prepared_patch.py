from fractions import Fraction

import pytest
from ufor import control, envelfo

from envelfo import patch, random


def test_prepared_graph_keeps_child_clocks_and_same_time_boundaries() -> None:
    definition = patch.PreparedPatch(
        envelfos={
            'clock': envelfo.LFO(
                clock='beats',
                rate=1,
                markers=[envelfo.Marker(name='tick', position=Fraction(1, 4))],
            ),
            'held': envelfo.SampleHold(minimum=0, maximum=1),
        },
        outputs={'value': 'held'},
        events=[
            envelfo.PatchEventConnection(
                source='clock.tick',
                target='held',
                action='sample',
                delay=Fraction(1, 10),
            )
        ],
        connection_identities=['held:sample'],
        sample_keys={'held': 123},
    )
    tempo = control.TempoMap.model_validate(
        {'points': [{'at_seconds': 0, 'beat': 0, 'bpm': 120}]}
    )
    state = patch.initial_patch(definition, Fraction(0), seed=17, tempo_map=tempo)
    before = state.model_dump_json()
    state, _ = patch.settle_patch(
        definition, state, Fraction(1, 8), tempo_map=tempo, inclusive=False
    )
    first = patch.advance_patch(
        definition, state, Fraction(1, 8), next_delivery=Fraction(1, 4), tempo_map=tempo
    )
    assert first.state.pending[0].at == Fraction(9, 40)
    snapshot = patch.PatchState.model_validate_json(first.state.model_dump_json())
    after = patch.advance_patch(
        definition,
        snapshot,
        Fraction(9, 40),
        next_delivery=Fraction(1, 4),
        tempo_map=tempo,
    )
    word_state, _ = random.random_word(17 ^ 123)
    _, word = random.random_word(word_state)
    assert after.values['value'] == (word >> 11) / 2**53
    assert not after.state.pending
    assert first.state.pending
    assert state.model_dump_json() != before

    definition.events.append(definition.events[0])
    with pytest.raises(ValueError, match='identity count'):
        patch.settle_patch(definition, snapshot, Fraction(1), tempo_map=tempo)
    definition.events.clear()
    definition.connection_identities.clear()
    with pytest.raises(ValueError, match='pending Patch connection'):
        patch.settle_patch(definition, snapshot, Fraction(1), tempo_map=tempo)


def test_host_inputs_and_stateless_blocks_use_the_same_signal_evaluator() -> None:
    definition = patch.PreparedPatch(
        envelfos={
            'host': envelfo.LFO(rate=1),
            'level': envelfo.Affine(input='host', scale=0.5, offset=0.5),
        },
        inputs=['host'],
        outputs={'value': 'level'},
    )
    state = patch.initial_patch(definition, Fraction(0))
    assert not state.children
    block = patch.observe_block(definition, {'host': [-1.0, 0.0, 1.0]})
    for i, value in enumerate((-1.0, 0.0, 1.0)):
        result = patch.advance_patch(
            definition,
            state,
            Fraction(i),
            next_delivery=Fraction(i + 1),
            inputs={'host': value},
        )
        assert result.values['value'] == block['value'][i]
        state = result.state
    assert state.inputs['host'] == 1


def test_failed_prepared_command_does_not_change_snapshot_containers() -> None:
    definition = patch.PreparedPatch(
        envelfos={'wave': envelfo.LFO(rate=1)}, outputs={'value': 'wave'}
    )
    state = patch.initial_patch(definition, Fraction(0))
    before = state.model_dump_json()
    with pytest.raises(ValueError):
        patch.patch_event(
            definition,
            state,
            'wave',
            envelfo.EnvelfoEvent(at=Fraction(1), ordinal=0, action='sample'),
        )
    assert state.model_dump_json() == before


def test_block_requires_equal_channel_lengths_and_returns_empty_outputs() -> None:
    body = patch.PreparedPatch(
        envelfos={n: envelfo.LFO(rate=1) for n in ('a', 'b')}, outputs={'level': 'a'}
    )
    assert patch.observe_block(body, {}) == {'level': []}
    for channels in ({'a': [1.0], 'b': []}, {'b': [], 'a': [1.0]}):
        with pytest.raises(ValueError, match='frame count'):
            patch.observe_block(body, channels)


def test_host_samples_cannot_replace_an_operator_or_hide_missing_inputs() -> None:
    body = patch.PreparedPatch(
        envelfos={
            'host': envelfo.LFO(rate=1),
            'level': envelfo.Affine(input='host', scale=1, offset=0),
        },
        inputs=['host'],
        outputs={'level': 'level'},
    )
    state = patch.initial_patch(body, Fraction(0))
    for samples in ({'level': 1.0}, {'host': float('inf')}, {}):
        with pytest.raises(ValueError, match='host input|missing signal'):
            patch.advance_patch(
                body, state, Fraction(0), next_delivery=Fraction(1), inputs=samples
            )
    body.signal_order.clear()
    body.envelfos['gain'] = envelfo.Affine(input='level', scale=2, offset=0)
    body.outputs['level'] = 'gain'
    assert patch.observe_block(body, {'host': [0.25]}) == {'level': [0.5]}
    del body.envelfos['level']
    with pytest.raises(ValueError, match='missing Patch signal dependency: level'):
        patch.observe_block(body, {'host': [0.25]})
    body.connection_identities.append('extra')
    with pytest.raises(ValueError, match='identity count'):
        patch.initial_patch(body, Fraction(0))


def test_threshold_export_fanout_rolls_back_at_the_limit() -> None:
    body = patch.PreparedPatch(
        envelfos={
            'host': envelfo.LFO(rate=1),
            'edge': envelfo.Threshold(input='host', lower=0, upper=1),
        },
        inputs=['host'],
        outputs={'value': 'edge'},
        event_outputs={str(i): 'edge.rising' for i in range(4097)},
    )
    state = patch.initial_patch(body, Fraction(0))
    state = patch.advance_patch(
        body, state, Fraction(0), next_delivery=Fraction(1), inputs={'host': 0.0}
    ).state
    with pytest.raises(ValueError, match='emitted event capacity'):
        patch.advance_patch(
            body, state, Fraction(1), next_delivery=Fraction(2), inputs={'host': 1.0}
        )
    body.event_outputs.pop('4096')
    assert (
        len(
            patch.advance_patch(
                body,
                state,
                Fraction(1),
                next_delivery=Fraction(2),
                inputs={'host': 1.0},
            ).events
        )
        == 4096
    )


def test_host_input_cannot_receive_routed_or_direct_commands() -> None:
    body = patch.PreparedPatch(
        envelfos={
            'clock': envelfo.LFO(
                rate=1, markers=[envelfo.Marker(name='tick', position=Fraction(1, 4))]
            ),
            'held': envelfo.SampleHold(minimum=0, maximum=1),
        },
        inputs=['held'],
        outputs={'x': 'held'},
        events=[
            envelfo.PatchEventConnection(
                source='clock.tick', target='held', action='sample'
            )
        ],
    )
    with pytest.raises(ValueError, match='sample target: held'):
        patch.initial_patch(body, Fraction(0))
    body.events.clear()
    state = patch.initial_patch(body, Fraction(0))
    event = envelfo.EnvelfoEvent(at=Fraction(0), ordinal=0, action='sample')
    with pytest.raises(ValueError, match='not executable: held'):
        patch.patch_event(body, state, 'held', event)


def test_overflow_is_rejected_before_export_or_threshold_and_can_retry() -> None:
    body = patch.PreparedPatch(
        envelfos={
            'host': envelfo.LFO(rate=1),
            'gain': envelfo.Affine(input='host', scale=2, offset=0),
        },
        inputs=['host'],
        outputs={'x': 'gain'},
    )
    with pytest.raises(ValueError, match='nonfinite Patch signal: gain'):
        patch.observe_block(body, {'host': [1e308]})
    body.envelfos['edge'] = envelfo.Threshold(input='gain', lower=0, upper=1)
    body.outputs['x'] = 'edge'
    state = patch.initial_patch(body, Fraction(0))
    with pytest.raises(ValueError, match='nonfinite Patch signal: gain'):
        patch.advance_patch(
            body, state, Fraction(0), next_delivery=Fraction(1), inputs={'host': 1e308}
        )
    assert not state.retained
    result = patch.advance_patch(
        body, state, Fraction(0), next_delivery=Fraction(1), inputs={'host': 0.5}
    )
    assert result.values == {'x': 1}


def test_block_recomputes_chained_signals_for_each_frame() -> None:
    body = patch.PreparedPatch(
        envelfos={
            'product': envelfo.Product(inputs=['sum', 'b']),
            'sum': envelfo.Sum(inputs=['a', 'b']),
            'a': envelfo.LFO(rate=1),
            'b': envelfo.LFO(rate=2),
        },
        outputs={'level': 'product'},
    )
    inputs = {'a': [0.5, 1.0, -0.5], 'b': [0.5, 0.0, -1.0]}
    assert patch.observe_block(body, inputs) == {'level': [0.5, 0.0, 1.5]}
    with pytest.raises(ValueError, match='missing signal'):
        patch.observe_block(body, {'a': inputs['a']})
