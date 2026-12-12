use engelfo::Error;
use engelfo::approach::ExponentialApproach;
use engelfo::envelope::{Envelope, Segment, Start};
use engelfo::lfo::{Command, LFO, Shape};
use engelfo::patch::{
    Child, ChildCommand, ChildEvent, ClockMapping, Connection, ConnectionAction, EventOutput, Node,
    Output, Patch, Port, Seconds,
};
use engelfo::random::{random_word, stream_key};
use engelfo::sample_hold::SampleHold;
use engelfo::signal::Operator;
use engelfo::stages::{Action, Body, Stage, Stages, Transition};
use engelfo::time::Time;

#[path = "support/allocations.rs"]
mod allocations;
use allocations::ALLOCATIONS;

fn captured_patch() -> Patch {
    let envelope = Envelope::new(
        0.0,
        vec![Segment {
            duration: Some(Time::ZERO),
            to: 1.0,
            curve: 0.0,
            progress_table: None,
            approach: Some(ExponentialApproach {
                clock_units_per_second: Time::ONE,
                asymptote: 1.0,
                time_constant: 0.1,
                minimum_time_constant: 0.0,
                threshold: 0.8,
                transition_to: 1.0,
                transition_seconds: 0.01,
                minimum_transition_distance: 0.0,
            }),
        }],
    )
    .unwrap();
    Patch {
        children: vec![child("envelope", Node::Envelope(envelope))],
        outputs: vec![output("value", "envelope")],
        event_outputs: vec![],
        connections: vec![],
    }
}

#[test]
fn patch_state_rejects_added_or_reordered_children() {
    let mut body = captured_patch();
    let mut state = body
        .initial(Time::ZERO, "voice", 0, None, &Seconds)
        .unwrap();
    body.children.push(child("host", Node::Input));
    assert!(body.set_input(&mut state, "host", 1.0).is_err());
    let mut state = body
        .initial(Time::ZERO, "voice", 0, None, &Seconds)
        .unwrap();
    body.children.swap(0, 1);
    assert!(body.set_input(&mut state, "host", 1.0).is_err());
    assert!(body.next_ordinal(&state, "envelope").is_err());
    assert!(
        body.child_value(&state, "envelope", Time::ZERO, &Seconds)
            .is_err()
    );
}

#[test]
fn allocating_patch_counts_each_export_and_rolls_back_on_overflow() {
    let mut body = clock_patch(ConnectionAction::Sample);
    let source = body.event_outputs[0].source.clone();
    body.connections.clear();
    body.event_outputs = (0..64)
        .map(|i| EventOutput {
            name: format!("export{i}"),
            source: source.clone(),
        })
        .collect();
    let mut state = body
        .initial(Time::ZERO, "voice", 0, None, &Seconds)
        .unwrap();
    let original = state.clone();
    assert_eq!(
        body.advance(&mut state, t(65, 1), t(66, 1), &Seconds),
        Err(Error::Capacity)
    );
    assert_eq!(state, original);
    assert_eq!(
        body.advance(&mut state, t(64, 1), t(65, 1), &Seconds)
            .unwrap()
            .events
            .len(),
        4096
    );
}

#[test]
fn captured_patch_observations_reuse_storage_across_cloned_continuations_and_errors() {
    let body = captured_patch();
    let mut expected = body
        .initial(Time::ZERO, "capture", 0, None, &Seconds)
        .unwrap();
    let mut actual = expected.clone();
    let mut storage = body.prepare_storage(&mut actual, 8, 8).unwrap();
    for i in 0..32 {
        if i == 8 {
            actual = actual.clone();
            storage = storage.clone();
        }
        let at = t(i, 100);
        let next = t(i + 1, 100);
        let result = body.advance(&mut expected, at, next, &Seconds).unwrap();
        ALLOCATIONS.set(Some(0));
        let observed = body.advance_into(&mut actual, at, next, &Seconds, &mut storage);
        let operations = ALLOCATIONS.replace(None).unwrap();
        assert_eq!(operations, 0);
        observed.unwrap();
        assert_eq!(actual, expected);
        assert_eq!(storage.values().next(), Some(result.values["value"]));
    }
    let before = actual.clone();
    ALLOCATIONS.set(Some(0));
    let rejected = body.advance_into(&mut actual, Time::ZERO, Time::ONE, &Seconds, &mut storage);
    let operations = ALLOCATIONS.replace(None).unwrap();
    assert_eq!(operations, 0);
    assert_eq!(rejected, Err(Error::TimeReversed));
    assert_eq!(actual, before);
}

#[test]
fn captured_patch_commands_and_reset_reuse_prepared_envelope_storage() {
    let mut body = captured_patch();
    let Node::Envelope(envelope) = &mut body.children[0].node else {
        unreachable!()
    };
    let mut release = envelope.segments[0].clone();
    release.to = 0.0;
    let approach = release.approach.as_mut().unwrap();
    approach.asymptote = 0.0;
    approach.threshold = 0.01;
    approach.transition_to = 0.0;
    envelope.release = vec![release];
    let mut expected = body
        .initial(Time::ZERO, "capture", 0, None, &Seconds)
        .unwrap();
    let mut actual = expected.clone();
    let mut storage = body.prepare_storage(&mut actual, 8, 8).unwrap();
    for (ordinal, (at, command)) in [
        (Time::ZERO, Command::NoteOn),
        (t(1, 20), Command::NoteOff),
        (t(6, 100), Command::Pause),
        (t(7, 100), Command::Resume),
        (t(8, 100), Command::NoteOn),
    ]
    .into_iter()
    .enumerate()
    {
        let event = event(at, ordinal as u64, ChildCommand::Playback(command));
        body.command(&mut expected, "envelope", &event, &Seconds, true)
            .unwrap();
        let borrowed = ChildEvent {
            at,
            ordinal: ordinal as u64,
            command: ChildCommand::<&str>::Playback(command),
        };
        ALLOCATIONS.set(Some(0));
        let result = body.command_into(
            &mut actual,
            "envelope",
            &borrowed,
            &Seconds,
            true,
            &mut storage,
        );
        let operations = ALLOCATIONS.replace(None).unwrap();
        assert_eq!(operations, 0);
        result.unwrap();
        assert_eq!(actual, expected);
    }
    let before = actual.clone();
    let event = ChildEvent {
        at: Time::ZERO,
        ordinal: 99,
        command: ChildCommand::<&str>::Playback(Command::NoteOff),
    };
    ALLOCATIONS.set(Some(0));
    let failed = body.command_into(
        &mut actual,
        "envelope",
        &event,
        &Seconds,
        true,
        &mut storage,
    );
    let operations = ALLOCATIONS.replace(None).unwrap();
    assert_eq!(operations, 0);
    assert_eq!(failed, Err(Error::TimeReversed));
    assert_eq!(actual, before);
    actual = actual.clone();
    storage = storage.clone();
    for at in [Time::ONE, t(5, 2)] {
        let expected = body.initial(at, "capture", 123, None, &Seconds).unwrap();
        ALLOCATIONS.set(Some(0));
        let result = body.reset_into(&mut actual, at, 123, None, &Seconds, &mut storage);
        let operations = ALLOCATIONS.replace(None).unwrap();
        assert_eq!(operations, 0);
        result.unwrap();
        assert_eq!(actual, expected);
    }
}

#[test]
fn prepared_voice_reset_matches_fresh_initialization_without_heap_operations() {
    for mut body in [
        clock_patch(ConnectionAction::Sample),
        clock_patch(ConnectionAction::Start),
        staged_patch(),
    ] {
        body.connections[0].probability = 0.5;
        let keys = engelfo::patch::StreamKeys {
            samples: [("held".into(), 123)].into(),
            connections: vec![456],
        };
        let mut state = body
            .initial(Time::ZERO, "reused", 17, Some(&keys), &Seconds)
            .unwrap();
        let mut storage = body.prepare_storage(&mut state, 32, 32).unwrap();
        body.advance_into(&mut state, t(1, 2), t(3, 5), &Seconds, &mut storage)
            .unwrap();
        for (seed, supplied) in [(99, None), (7, Some(&keys)), (31, None)] {
            let at = t(3, 2);
            let fresh = body
                .initial(at, "reused", seed, supplied, &Seconds)
                .unwrap();
            ALLOCATIONS.set(Some(0));
            let reset = body.reset_into(&mut state, at, seed, supplied, &Seconds, &mut storage);
            let heap_operations = ALLOCATIONS.replace(None).unwrap();
            assert_eq!(heap_operations, 0);
            reset.unwrap();
            assert_eq!(state, fresh);
            assert_eq!(storage.events().len(), 0);
            assert_eq!(storage.values().len(), 0);
            let mut expected = fresh;
            body.advance(
                &mut expected,
                Time::from_integer(10),
                Time::from_integer(11),
                &Seconds,
            )
            .unwrap();
            ALLOCATIONS.set(Some(0));
            let continued = body.advance_into(
                &mut state,
                Time::from_integer(10),
                Time::from_integer(11),
                &Seconds,
                &mut storage,
            );
            let heap_operations = ALLOCATIONS.replace(None).unwrap();
            assert_eq!(heap_operations, 0);
            continued.unwrap();
            assert_eq!(state, expected);
        }
    }
}

#[test]
fn failed_prepared_reset_preserves_the_running_voice() {
    struct BrokenClock;
    impl ClockMapping for BrokenClock {
        fn local_time(&self, child: &str, at: Time) -> Result<Time, Error> {
            if child == "held" {
                Err(Error::Overflow)
            } else {
                Ok(at)
            }
        }
        fn host_time(&self, _: &str, at: Time) -> Result<Option<Time>, Error> {
            Ok(Some(at))
        }
    }
    let body = clock_patch(ConnectionAction::Sample);
    let mut state = body
        .initial(Time::ZERO, "reused", 17, None, &Seconds)
        .unwrap();
    let mut storage = body.prepare_storage(&mut state, 32, 32).unwrap();
    body.advance_into(&mut state, t(1, 2), t(3, 5), &Seconds, &mut storage)
        .unwrap();
    let saved = state.clone();
    ALLOCATIONS.set(Some(0));
    let result = body.reset_into(&mut state, Time::ONE, 99, None, &BrokenClock, &mut storage);
    let heap_operations = ALLOCATIONS.replace(None).unwrap();
    assert_eq!(heap_operations, 0);
    assert_eq!(result, Err(Error::Overflow));
    assert_eq!(state, saved);
    assert_eq!(storage.events().len(), 0);
    assert_eq!(storage.values().len(), 0);
}

#[test]
fn prepared_storage_matches_allocating_execution_without_heap_operations() {
    let mut signals = clock_patch(ConnectionAction::Sample);
    signals.children.push(child(
        "edge",
        Node::Signal(Operator::Threshold {
            input: "clock".into(),
            lower: -0.25,
            upper: 0.25,
        }),
    ));
    signals.children.push(child(
        "slew",
        Node::Signal(Operator::Slew {
            input: "held".into(),
            rise: 2.0,
            fall: 1.0,
            initial: Some(0.0),
        }),
    ));
    signals.outputs.push(output("slew", "slew"));
    signals.connections[0].source = port("edge", "rising");
    signals.event_outputs[0] = EventOutput {
        name: "rise".into(),
        source: port("edge", "rising"),
    };
    for mut body in [
        clock_patch(ConnectionAction::Sample),
        clock_patch(ConnectionAction::Start),
        clock_patch(ConnectionAction::Capture),
        staged_patch(),
        signals,
    ] {
        body.connections[0].probability = 0.5;
        body.connections[0].delay = t(1, 10);
        let mut expected = body
            .initial(Time::ZERO, "bounded", 17, None, &Seconds)
            .unwrap();
        let mut actual = expected.clone();
        let mut storage = body.prepare_storage(&mut actual, 32, 32).unwrap();
        for i in 0..40 {
            let at = t(i, 8);
            let next = t(i + 1, 8);
            let result = body.advance(&mut expected, at, next, &Seconds).unwrap();
            ALLOCATIONS.set(Some(0));
            let bounded = body.advance_into(&mut actual, at, next, &Seconds, &mut storage);
            let heap_operations = ALLOCATIONS.replace(None).unwrap();
            assert_eq!(heap_operations, 0);
            bounded.unwrap();
            assert_eq!(actual, expected);
            assert_eq!(
                storage.values().collect::<Vec<_>>(),
                body.outputs
                    .iter()
                    .map(|o| result.values[&o.name])
                    .collect::<Vec<_>>()
            );
            let events: Vec<_> = storage
                .events()
                .map(|e| (e.at, e.port, e.stage, e.activation))
                .collect();
            let expected_events: Vec<_> = result
                .events
                .iter()
                .map(|e| (e.at, e.port.as_str(), e.stage.as_str(), e.activation))
                .collect();
            assert_eq!(events, expected_events);
        }
    }
}

#[cfg(feature = "snapshots")]
#[test]
fn snapshot_pending_cues_keep_their_wire_format_and_resume_with_prepared_storage() {
    use engelfo::snapshot::Snapshot;
    let body = staged_patch();
    let mut state = body
        .initial(Time::ZERO, "bounded", 17, None, &Seconds)
        .unwrap();
    let mut storage = body.prepare_storage(&mut state, 8, 8).unwrap();
    body.advance_into(&mut state, t(1, 2), t(3, 5), &Seconds, &mut storage)
        .unwrap();
    let json = Snapshot::Patch {
        definition: body.clone(),
        state: state.clone(),
    }
    .to_json()
    .unwrap();
    let document: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(
        document["snapshot"]["state"]["pending"][0]["action"],
        serde_json::json!({"Cue": "go"})
    );
    let Snapshot::Patch {
        definition,
        state: mut restored,
    } = Snapshot::from_json(&json).unwrap()
    else {
        unreachable!()
    };
    let mut prepared = definition.prepare_storage(&mut restored, 8, 8).unwrap();
    ALLOCATIONS.set(Some(0));
    let continued = body.advance_into(&mut state, Time::ONE, t(11, 10), &Seconds, &mut storage);
    let resumed =
        definition.advance_into(&mut restored, Time::ONE, t(11, 10), &Seconds, &mut prepared);
    let heap_operations = ALLOCATIONS.replace(None).unwrap();
    assert_eq!(heap_operations, 0);
    continued.unwrap();
    resumed.unwrap();
    assert_eq!(state, restored);
    assert_eq!(
        storage.events().collect::<Vec<_>>(),
        prepared.events().collect::<Vec<_>>()
    );
}

#[test]
fn bounded_cues_and_settling_preserve_command_phases_without_heap_operations() {
    let body = staged_patch();
    let mut state = body
        .initial(Time::ZERO, "bounded", 0, None, &Seconds)
        .unwrap();
    let mut expected = state.clone();
    let mut storage = body.prepare_storage(&mut state, 8, 8).unwrap();
    let cue = String::from("go");
    let command = ChildEvent {
        at: t(1, 2),
        ordinal: 0,
        command: ChildCommand::Cue(cue.as_str()),
    };
    body.command(
        &mut expected,
        "receiver",
        &event(t(1, 2), 0, ChildCommand::Cue(cue.clone())),
        &Seconds,
        false,
    )
    .unwrap();
    let expected_events = body
        .settle(&mut expected, t(7, 10), true, &Seconds)
        .unwrap();
    ALLOCATIONS.set(Some(0));
    let commanded = body.command_into(
        &mut state,
        "receiver",
        &command,
        &Seconds,
        false,
        &mut storage,
    );
    let settled = body.settle_into(&mut state, t(7, 10), true, &Seconds, &mut storage);
    let heap_operations = ALLOCATIONS.replace(None).unwrap();
    assert_eq!(heap_operations, 0);
    commanded.unwrap();
    settled.unwrap();
    assert_eq!(state, expected);
    assert_eq!(
        storage.events().map(|e| (e.at, e.port)).collect::<Vec<_>>(),
        expected_events
            .iter()
            .map(|e| (e.at, e.port.as_str()))
            .collect::<Vec<_>>()
    );
    assert_eq!(storage.values().len(), 0);
}

#[test]
fn cloned_prepared_storage_keeps_capacity_for_independent_continuation() {
    let body = staged_patch();
    let mut state = body
        .initial(Time::ZERO, "bounded", 17, None, &Seconds)
        .unwrap();
    let mut storage = body.prepare_storage(&mut state, 8, 8).unwrap();
    body.advance_into(&mut state, t(1, 2), t(3, 5), &Seconds, &mut storage)
        .unwrap();
    let mut copied = state.clone();
    let mut prepared = storage.clone();
    ALLOCATIONS.set(Some(0));
    let original = body.advance_into(&mut state, Time::ONE, t(11, 10), &Seconds, &mut storage);
    let cloned = body.advance_into(&mut copied, Time::ONE, t(11, 10), &Seconds, &mut prepared);
    let heap_operations = ALLOCATIONS.replace(None).unwrap();
    assert_eq!(heap_operations, 0);
    original.unwrap();
    cloned.unwrap();
    assert_eq!(state, copied);
    assert_eq!(
        storage.events().collect::<Vec<_>>(),
        prepared.events().collect::<Vec<_>>()
    );
}

#[test]
fn bounded_capacity_failures_restore_random_draws_and_allow_retry() {
    let mut body = clock_patch(ConnectionAction::Sample);
    body.connections[0].probability = 0.5;
    for (pending, emitted, error) in [(0, 32, Error::PendingCapacity), (32, 0, Error::Capacity)] {
        let mut state = body
            .initial(Time::ZERO, "bounded", 17, None, &Seconds)
            .unwrap();
        let saved = state.clone();
        let mut short = body.prepare_storage(&mut state, pending, emitted).unwrap();
        let mut enough = body.prepare_storage(&mut state, 32, 32).unwrap();
        ALLOCATIONS.set(Some(0));
        let failed = body.advance_into(
            &mut state,
            Time::from_integer(8),
            Time::from_integer(9),
            &Seconds,
            &mut short,
        );
        let unchanged = state == saved;
        let retried = body.advance_into(
            &mut state,
            Time::from_integer(8),
            Time::from_integer(9),
            &Seconds,
            &mut enough,
        );
        let heap_operations = ALLOCATIONS.replace(None).unwrap();
        assert_eq!(heap_operations, 0);
        assert_eq!(failed, Err(error));
        assert!(unchanged);
        assert_eq!(short.events().len(), 0);
        assert_eq!(short.values().len(), 0);
        retried.unwrap();
        let mut expected = saved;
        body.advance(
            &mut expected,
            Time::from_integer(8),
            Time::from_integer(9),
            &Seconds,
        )
        .unwrap();
        assert_eq!(state, expected);
    }
}

#[test]
fn independently_clocked_children_route_in_host_time_across_command_phases() {
    struct Clocks;
    impl ClockMapping for Clocks {
        fn local_time(&self, child: &str, at: Time) -> Result<Time, Error> {
            if child == "clock" {
                at.checked_mul(Time::from_integer(2))
            } else {
                Ok(at)
            }
        }
        fn host_time(&self, child: &str, at: Time) -> Result<Option<Time>, Error> {
            Ok(Some(if child == "clock" {
                at.checked_div(Time::from_integer(2))?
            } else {
                at
            }))
        }
    }
    let body = clock_patch(ConnectionAction::Sample);
    let mut state = body
        .initial(Time::ZERO, "gesture", 0, None, &Clocks)
        .unwrap();
    let before = body
        .advance(&mut state, Time::ZERO, t(1, 8), &Clocks)
        .unwrap();
    body.settle(&mut state, t(1, 8), false, &Clocks).unwrap();
    let snapshot = state.clone();
    let after = body.advance(&mut state, t(1, 8), t(1, 4), &Clocks).unwrap();
    assert_eq!(after.events[0].at, t(1, 8));
    assert_ne!(after.values["value"], before.values["value"]);
    let mut restored = snapshot;
    assert_eq!(
        body.advance(&mut restored, t(1, 8), t(1, 4), &Clocks)
            .unwrap(),
        after
    );
}

#[test]
fn prepared_random_keys_and_host_inputs_preserve_stream_identity() {
    let mut body = clock_patch(ConnectionAction::Sample);
    body.children.push(Child {
        name: "host".into(),
        node: Node::Input,
    });
    body.outputs.push(Output {
        name: "host".into(),
        source: "host".into(),
    });
    let keys = engelfo::patch::StreamKeys {
        samples: [("held".into(), 123)].into(),
        connections: vec![456],
    };
    let mut state = body
        .initial(Time::ZERO, "graph", 17, Some(&keys), &Seconds)
        .unwrap();
    body.set_input(&mut state, "host", 0.75).unwrap();
    let result = observe(&body, &mut state, Time::ZERO);
    let mut random = 17 ^ 123;
    let expected = (random_word(&mut random) >> 11) as f64 / (1_u64 << 53) as f64;
    assert_eq!(result.values["value"], expected);
    assert_eq!(result.values["host"], 0.75);
    assert!(body.set_input(&mut state, "clock", 1.0).is_err());
}

#[test]
fn delayed_random_samples_and_cloned_continuation_keep_exact_deliveries() {
    let mut body = clock_patch(ConnectionAction::Sample);
    body.connections[0].delay = t(1, 10);
    let mut state = body
        .initial(Time::ZERO, "gesture", 81, None, &Seconds)
        .unwrap();
    let initial = state.clone();
    let first = body
        .advance(&mut state, t(1, 4), t(3, 10), &Seconds)
        .unwrap();
    assert_eq!(first.events[0].at, t(1, 4));
    assert_eq!(state.next_delivery(), Some(t(7, 20)));
    let restored = state.clone();
    assert_eq!(
        observe(&body, &mut state, t(1, 3)).values["value"],
        first.values["value"]
    );
    let after = observe(&body, &mut state, t(7, 20));
    let mut random = 81 ^ stream_key(0, "patch-gesture-held:sample-hold");
    random_word(&mut random);
    let expected = (random_word(&mut random) >> 11) as f64 / (1_u64 << 53) as f64;
    assert_eq!(after.values["value"], expected);
    assert_eq!(after.values["second"], 1.0 + 2.0 * expected);
    assert_eq!(state.pending_count(), 0);
    assert_eq!(initial.pending_count(), 0);
    let mut restored = restored;
    assert_eq!(observe(&body, &mut restored, t(7, 20)), after);
}

#[test]
fn every_offset_and_chance_gates_match_independent_portable_streams() {
    for (every, offset) in [(1, 0), (3, 0), (3, 2), (3, 5)] {
        for probability in [0.0, 0.5, 1.0] {
            let mut body = clock_patch(ConnectionAction::Sample);
            let connection = &mut body.connections[0];
            connection.every = every;
            connection.offset = offset;
            connection.probability = probability;
            let mut state = body
                .initial(Time::ZERO, "patch", 19, None, &Seconds)
                .unwrap();
            let mut sample_random = 19 ^ stream_key(0, "patch-patch-held:sample-hold");
            let mut expected =
                (random_word(&mut sample_random) >> 11) as f64 / (1_u64 << 53) as f64;
            let mut gate_random = 19 ^ stream_key(0, "patch-patch-held:start-0");
            for index in 0..20 {
                let eligible = index >= offset && (index - offset) % every == 0;
                let forward = eligible
                    && match probability {
                        0.0 => false,
                        1.0 => true,
                        _ => random_word(&mut gate_random) >> 11 < 1_u64 << 52,
                    };
                if forward {
                    expected =
                        (random_word(&mut sample_random) >> 11) as f64 / (1_u64 << 53) as f64;
                }
                let result = observe(
                    &body,
                    &mut state,
                    Time::from_integer(index as i64)
                        .checked_add(t(1, 4))
                        .unwrap(),
                );
                assert_eq!(
                    result.values["value"], expected,
                    "every={every} offset={offset} probability={probability} at {index}"
                );
            }
        }
    }
}

#[test]
fn natural_connections_are_partition_independent_without_inventing_observations() {
    for action in [
        ConnectionAction::Start,
        ConnectionAction::Sample,
        ConnectionAction::Capture,
    ] {
        let mut body = clock_patch(action.clone());
        let connection = &mut body.connections[0];
        connection.delay = t(1, 10);
        connection.every = 3;
        connection.offset = 2;
        connection.probability = 0.5;
        let mut initial = body
            .initial(Time::ZERO, "patch", 18, None, &Seconds)
            .unwrap();
        observe(&body, &mut initial, Time::ZERO);
        let mut whole = initial.clone();
        let expected = observe(&body, &mut whole, t(9, 2));
        let mut split = initial;
        let mut events = vec![];
        let mut values = None;
        for at in [t(1, 7), t(1, 4), t(7, 20), t(3, 2), t(25, 8), t(9, 2)] {
            let result = observe(&body, &mut split, at);
            events.extend(result.events);
            values = Some(result.values);
        }
        assert_eq!(events, expected.events);
        assert_eq!(split.pending_count(), whole.pending_count());
        if action != ConnectionAction::Capture {
            assert_eq!(values.unwrap(), expected.values);
        }
    }
}

#[test]
fn capture_reads_the_next_observation_after_delivery_not_the_emission_value() {
    let mut body = clock_patch(ConnectionAction::Capture);
    body.connections[0].delay = t(1, 10);
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    assert_eq!(
        observe(&body, &mut state, Time::ZERO).values["capture"],
        -1.0
    );
    assert_eq!(observe(&body, &mut state, t(1, 4)).values["capture"], -1.0);
    let delivered = observe(&body, &mut state, t(2, 5));
    assert!((delivered.values["capture"] - 0.6).abs() < 1e-12);
    assert_eq!(
        observe(&body, &mut state, t(1, 2)).values["capture"],
        delivered.values["capture"]
    );
}

#[test]
fn threshold_edges_wait_for_host_delivery_and_then_seconds_delay() {
    let mut body = clock_patch(ConnectionAction::Sample);
    body.children.push(child(
        "edge",
        Node::Signal(Operator::Threshold {
            input: "clock".into(),
            lower: -0.25,
            upper: 0.25,
        }),
    ));
    body.event_outputs[0] = EventOutput {
        name: "rise".into(),
        source: port("edge", "rising"),
    };
    body.connections[0].source = port("edge", "rising");
    body.connections[0].delay = t(1, 10);
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    assert!(observe(&body, &mut state, Time::ZERO).events.is_empty());
    let result = body
        .advance(&mut state, t(2, 5), t(1, 2), &Seconds)
        .unwrap();
    assert_eq!(result.events[0].at, t(1, 2));
    assert_eq!(state.next_delivery(), Some(t(3, 5)));
    assert_eq!(
        observe(&body, &mut state, t(11, 20)).values["value"],
        result.values["value"]
    );
    assert_ne!(
        observe(&body, &mut state, t(3, 5)).values["value"],
        result.values["value"]
    );
}

#[test]
fn external_seek_commands_do_not_add_observations_or_replay_lfo_markers() {
    let body = clock_patch(ConnectionAction::Sample);
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    assert!(
        body.command(
            &mut state,
            "clock",
            &event(t(1, 8), 0, ChildCommand::Playback(Command::Seek(t(1, 2)))),
            &Seconds,
            true,
        )
        .unwrap()
        .is_empty()
    );
    assert_eq!(state.observed_at(), None);
    assert!(observe(&body, &mut state, t(1, 4)).events.is_empty());
}

#[test]
fn staged_cues_route_completion_and_preserve_partitioned_continuation() {
    let body = staged_patch();
    let initial = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    let mut split = initial.clone();
    let first = observe(&body, &mut split, t(1, 2));
    assert_eq!(first.events[0].at, t(1, 2));
    assert_eq!(first.events[0].port, "finished");
    assert_eq!(split.next_delivery(), Some(t(3, 5)));
    let mut split = split.clone();
    let second = observe(&body, &mut split, Time::ONE);
    assert_eq!(second.values["value"], 1.0);
    assert_eq!(second.events[0].at, t(7, 10));
    let mut whole = initial;
    let expected = observe(&body, &mut whole, Time::ONE);
    let mut events = first.events;
    events.extend(second.events);
    assert_eq!(events, expected.events);
    assert_eq!(split, whole);
}

#[test]
fn child_command_at_completion_preempts_obsolete_routed_event() {
    let body = staged_patch();
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    let emitted = body
        .command(
            &mut state,
            "attack",
            &event(t(1, 2), 0, ChildCommand::Playback(Command::NoteOff)),
            &Seconds,
            true,
        )
        .unwrap();
    assert!(emitted.is_empty());
    assert_eq!(state.pending_count(), 0);
    assert_eq!(observe(&body, &mut state, Time::ONE).values["value"], 0.0);
}

#[test]
fn elapsed_beat_boundaries_ignore_song_seeks_and_delays_remain_host_seconds() {
    let body = staged_patch();
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &PausedBeats)
        .unwrap();
    let result = body
        .advance(&mut state, t(7, 8), Time::ONE, &PausedBeats)
        .unwrap();
    assert_eq!(result.events[0].at, t(7, 8));
    assert_eq!(state.next_delivery(), Some(t(39, 40)));
    assert_eq!(result.values["value"], 0.0);
    assert_eq!(
        body.advance(&mut state, Time::ONE, t(11, 10), &PausedBeats)
            .unwrap()
            .values["value"],
        1.0
    );
    assert_eq!(state.pending_count(), 0);
}

#[test]
fn slew_uses_seconds_while_transport_is_stopped_and_cues_keep_host_timestamps() {
    let body = Patch {
        children: vec![
            child(
                "constant",
                Node::LFO {
                    body: LFO {
                        center: 1.0,
                        depth: 0.0,
                        ..LFO::new(Time::ZERO).unwrap()
                    },
                    markers: vec![],
                },
            ),
            child(
                "slew",
                Node::Signal(Operator::Slew {
                    input: "constant".into(),
                    rise: 2.0,
                    fall: 1.0,
                    initial: Some(0.0),
                }),
            ),
        ],
        outputs: vec![output("value", "slew")],
        event_outputs: vec![],
        connections: vec![],
    };
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Stopped)
        .unwrap();
    assert_eq!(
        body.advance(&mut state, Time::ZERO, t(1, 10), &Stopped)
            .unwrap()
            .values["value"],
        0.0
    );
    assert_eq!(
        body.advance(&mut state, t(1, 4), t(1, 2), &Stopped)
            .unwrap()
            .values["value"],
        0.5
    );
    let mut body = staged_patch();
    if let Node::Stages(stages) = &mut body.children[0].node {
        stages.transitions.push(Transition {
            from: vec!["on".into()],
            event: "cue.finish".into(),
            action: Action::Finish,
        });
    }
    body.connections[0].source = port("attack", "done");
    body.event_outputs[0].source = port("attack", "done");
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Stopped)
        .unwrap();
    let emitted = body
        .command(
            &mut state,
            "attack",
            &event(Time::ONE, 0, ChildCommand::Cue("finish".into())),
            &Stopped,
            true,
        )
        .unwrap();
    assert_eq!(emitted[0].at, Time::ONE);
    assert_eq!(state.next_delivery(), Some(t(11, 10)));
    assert_eq!(
        body.advance(&mut state, t(11, 10), t(6, 5), &Stopped)
            .unwrap()
            .values["value"],
        1.0
    );
}

#[test]
fn same_time_connections_follow_declaration_order_not_target_name_order() {
    let mut body = clock_patch(ConnectionAction::Start);
    body.children
        .push(child("another", Node::Envelope(attack())));
    body.connections.push(Connection {
        target: "another".into(),
        ..body.connections[0].clone()
    });
    body.connections.push(body.connections[0].clone());
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    observe(&body, &mut state, t(1, 4));
    let saved = state.clone();
    assert_eq!(
        body.command(
            &mut state,
            "held",
            &event(t(1, 4), 1, ChildCommand::Start),
            &Seconds,
            true,
        ),
        Err(Error::EventOrder)
    );
    assert_eq!(state, saved);
    assert!(
        body.command(
            &mut state,
            "held",
            &event(t(1, 4), 2, ChildCommand::Start),
            &Seconds,
            true,
        )
        .is_ok()
    );
}

#[test]
fn zero_delay_cues_execute_in_connection_order_and_route_cascaded_done_once() {
    for finish_first in [false, true] {
        let mut body = clock_patch(ConnectionAction::Sample);
        let receiver = staged_patch().children.remove(1);
        body.children.push(receiver);
        if let Node::Stages(stages) = &mut body.children.last_mut().unwrap().node {
            stages.transitions.push(Transition {
                from: vec!["waiting".into(), "high".into()],
                event: "cue.finish".into(),
                action: Action::Finish,
            });
        }
        let first = Connection {
            source: port("clock", "tick"),
            target: "receiver".into(),
            action: ConnectionAction::Cue("go".into()),
            every: 1,
            offset: 0,
            probability: 1.0,
            delay: Time::ZERO,
        };
        let second = Connection {
            action: ConnectionAction::Cue("finish".into()),
            ..first.clone()
        };
        body.connections = if finish_first {
            vec![second, first]
        } else {
            vec![first, second]
        };
        body.connections.push(Connection {
            source: port("receiver", "done"),
            target: "held".into(),
            action: ConnectionAction::Sample,
            every: 1,
            offset: 0,
            probability: 1.0,
            delay: Time::ZERO,
        });
        body.outputs.push(output("receiver", "receiver"));
        body.event_outputs.push(EventOutput {
            name: "done".into(),
            source: port("receiver", "done"),
        });
        let mut state = body
            .initial(Time::ZERO, "patch", 0, None, &Seconds)
            .unwrap();
        let initial = observe(&body, &mut state, Time::ZERO);
        let result = observe(&body, &mut state, t(1, 4));
        assert_eq!(
            result.values["receiver"],
            if finish_first { 0.0 } else { 1.0 }
        );
        assert_eq!(
            result
                .events
                .iter()
                .map(|e| e.port.as_str())
                .collect::<Vec<_>>(),
            ["tick", "done"]
        );
        assert_eq!(result.events[1].activation, u64::from(!finish_first));
        assert_ne!(result.values["value"], initial.values["value"]);
        assert_eq!(state.pending_count(), 0);
    }
}

#[test]
fn observation_failure_after_routing_rolls_back_streams_and_retained_signals() {
    for overflowing in [false, true] {
        let mut body = clock_patch(ConnectionAction::Sample);
        body.connections[0].probability = 0.5;
        body.connections[0].delay = t(1, 20);
        body.children.push(child("host", Node::Input));
        if overflowing {
            body.children.push(child(
                "slew",
                Node::Signal(Operator::Slew {
                    input: "host".into(),
                    rise: 1.0,
                    fall: 1.0,
                    initial: None,
                }),
            ));
            body.children.push(child(
                "overflow",
                Node::Signal(Operator::Affine {
                    input: "slew".into(),
                    scale: 2.0,
                    offset: 0.0,
                }),
            ));
            body.outputs.push(output("overflow", "overflow"));
        }
        let keys = engelfo::patch::StreamKeys {
            samples: [("held".into(), 0)].into(),
            connections: vec![0],
        };
        let mut state = body
            .initial(Time::ZERO, "patch", 0, Some(&keys), &Seconds)
            .unwrap();
        let initial = body
            .child_value(&state, "held", Time::ZERO, &Seconds)
            .unwrap()
            .value;
        if overflowing {
            body.set_input(&mut state, "host", f64::MAX).unwrap();
        }
        let saved = state.clone();
        assert_eq!(
            body.advance(
                &mut state,
                Time::from_integer(2),
                Time::from_integer(3),
                &Seconds
            ),
            Err(if overflowing {
                Error::InvalidSignal
            } else {
                Error::InvalidDefinition("host signal has not been supplied")
            })
        );
        assert_eq!(state, saved);
        let mut expected = saved;
        body.set_input(&mut expected, "host", 0.5).unwrap();
        body.set_input(&mut state, "host", 0.5).unwrap();
        let result = body
            .advance(
                &mut state,
                Time::from_integer(2),
                Time::from_integer(3),
                &Seconds,
            )
            .unwrap();
        assert_eq!(
            result,
            body.advance(
                &mut expected,
                Time::from_integer(2),
                Time::from_integer(3),
                &Seconds
            )
            .unwrap()
        );
        assert_ne!(result.values["value"], initial);
        assert_eq!(state, expected);
    }
}

#[test]
fn host_clock_failure_rolls_back_deliveries_and_random_draws() {
    struct Failing;
    impl ClockMapping for Failing {
        fn local_time(&self, _: &str, at: Time) -> Result<Time, Error> {
            Ok(at)
        }
        fn host_time(&self, _: &str, _: Time) -> Result<Option<Time>, Error> {
            Err(Error::Overflow)
        }
    }
    let body = clock_patch(ConnectionAction::Sample);
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    let saved = state.clone();
    assert_eq!(
        body.advance(&mut state, Time::ONE, Time::from_integer(2), &Failing),
        Err(Error::Overflow)
    );
    assert_eq!(state, saved);
}

#[test]
fn lfo_pause_reverse_and_rate_commands_retime_markers_exactly() {
    let body = clock_patch(ConnectionAction::Sample);
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    body.command(
        &mut state,
        "clock",
        &event(t(1, 8), 0, ChildCommand::Playback(Command::Pause)),
        &Seconds,
        true,
    )
    .unwrap();
    assert!(observe(&body, &mut state, t(1, 2)).events.is_empty());
    body.command(
        &mut state,
        "clock",
        &event(t(1, 2), 0, ChildCommand::Playback(Command::Resume)),
        &Seconds,
        true,
    )
    .unwrap();
    body.command(
        &mut state,
        "clock",
        &event(
            t(1, 2),
            1,
            ChildCommand::Playback(Command::Rate(Time::from_integer(2))),
        ),
        &Seconds,
        true,
    )
    .unwrap();
    assert_eq!(observe(&body, &mut state, t(9, 16)).events[0].at, t(9, 16));
    body.command(
        &mut state,
        "clock",
        &event(t(5, 8), 0, ChildCommand::Playback(Command::Reverse)),
        &Seconds,
        true,
    )
    .unwrap();
    assert_eq!(
        observe(&body, &mut state, t(11, 16)).events[0].at,
        t(11, 16)
    );
}

#[test]
fn invalid_schedules_commands_overflow_and_capacity_leave_snapshot_unchanged() {
    let body = clock_patch(ConnectionAction::Sample);
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    let saved = state.clone();
    assert!(
        body.advance(&mut state, Time::ZERO, Time::ZERO, &Seconds)
            .is_err()
    );
    assert_eq!(state, saved);
    assert!(
        body.command(
            &mut state,
            "missing",
            &event(Time::ONE, 0, ChildCommand::Sample),
            &Seconds,
            true,
        )
        .is_err()
    );
    assert_eq!(state, saved);
    assert!(
        body.command(
            &mut state,
            "clock",
            &event(Time::ONE, 0, ChildCommand::Sample),
            &Seconds,
            true,
        )
        .is_err()
    );
    assert_eq!(state, saved);
    assert_eq!(
        body.advance(
            &mut state,
            Time::from_integer(4097),
            Time::from_integer(4098),
            &Seconds
        ),
        Err(Error::Capacity)
    );
    assert_eq!(state, saved);
    let mut body = body;
    body.connections[0].delay = Time::from_integer(i64::MAX);
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    let saved = state.clone();
    assert_eq!(
        body.advance(&mut state, t(1, 4), t(1, 2), &Seconds),
        Err(Error::Overflow)
    );
    assert_eq!(state, saved);
    let mut body = clock_patch(ConnectionAction::Sample);
    body.connections[0].delay = Time::from_integer(10000);
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    body.settle(&mut state, Time::ONE, true, &Seconds).unwrap();
    let saved = state.clone();
    assert_eq!(
        body.advance(
            &mut state,
            Time::from_integer(4097),
            Time::from_integer(4098),
            &Seconds
        ),
        Err(Error::PendingCapacity)
    );
    assert_eq!(state, saved);
}

#[test]
fn normalized_graphs_reject_lfos_unknown_ports_invalid_targets_and_nonfinite_ranges() {
    let mut body = clock_patch(ConnectionAction::Sample);
    body.children
        .push(child("self", Node::Signal(Operator::Latch("self".into()))));
    assert!(
        body.initial(Time::ZERO, "patch", 0, None, &Seconds)
            .is_err()
    );
    body.children.pop();
    body.connections[0].source.port = "unknown".into();
    assert!(
        body.initial(Time::ZERO, "patch", 0, None, &Seconds)
            .is_err()
    );
    body.connections[0].source.port = "tick".into();
    body.connections[0].target = "clock".into();
    assert!(
        body.initial(Time::ZERO, "patch", 0, None, &Seconds)
            .is_err()
    );
    body.connections.clear();
    body.children.push(child(
        "infinite",
        Node::Signal(Operator::Affine {
            input: "clock".into(),
            scale: f64::MAX,
            offset: f64::MAX,
        }),
    ));
    assert_eq!(
        body.initial(Time::ZERO, "patch", 0, None, &Seconds),
        Err(Error::InvalidSignal)
    );
}

struct PausedBeats;
impl ClockMapping for PausedBeats {
    fn local_time(&self, _: &str, seconds: Time) -> Result<Time, Error> {
        if seconds < t(1, 4) {
            Ok(seconds)
        } else if seconds <= t(3, 4) {
            Ok(t(1, 4))
        } else {
            t(1, 4).checked_add(
                seconds
                    .checked_sub(t(3, 4))?
                    .checked_mul(Time::from_integer(2))?,
            )
        }
    }
    fn host_time(&self, _: &str, local: Time) -> Result<Option<Time>, Error> {
        Ok(Some(if local <= t(1, 4) {
            local
        } else {
            t(3, 4).checked_add(
                local
                    .checked_sub(t(1, 4))?
                    .checked_div(Time::from_integer(2))?,
            )?
        }))
    }
}
struct Stopped;
impl ClockMapping for Stopped {
    fn local_time(&self, _: &str, _: Time) -> Result<Time, Error> {
        Ok(Time::ZERO)
    }
    fn host_time(&self, _: &str, local: Time) -> Result<Option<Time>, Error> {
        Ok((local == Time::ZERO).then_some(Time::ZERO))
    }
}
fn observe(
    body: &Patch,
    state: &mut engelfo::patch::PatchState,
    at: Time,
) -> engelfo::patch::PatchAdvance {
    body.advance(state, at, at.checked_add(t(1, 100)).unwrap(), &Seconds)
        .unwrap()
}
fn clock_patch(action: ConnectionAction) -> Patch {
    let mut lfo = LFO::new(Time::ONE).unwrap();
    lfo.shape = Shape::Triangle;
    let held = if action == ConnectionAction::Start {
        Node::Envelope(attack())
    } else {
        Node::SampleHold(SampleHold {
            minimum: 0.0,
            maximum: 1.0,
        })
    };
    Patch {
        children: vec![
            child(
                "clock",
                Node::LFO {
                    body: lfo,
                    markers: vec![engelfo::envelope::Marker {
                        name: "tick".into(),
                        position: t(1, 4),
                    }],
                },
            ),
            child("held", held),
            child("left", Node::Signal(Operator::Latch("clock".into()))),
            child(
                "scaled",
                Node::Signal(Operator::Affine {
                    input: "held".into(),
                    scale: 2.0,
                    offset: 1.0,
                }),
            ),
        ],
        outputs: vec![
            output("value", "held"),
            output("second", "scaled"),
            output("capture", "left"),
        ],
        event_outputs: vec![EventOutput {
            name: "tick".into(),
            source: port("clock", "tick"),
        }],
        connections: vec![Connection {
            source: port("clock", "tick"),
            target: if action == ConnectionAction::Capture {
                "left"
            } else {
                "held"
            }
            .into(),
            action,
            every: 1,
            offset: 0,
            probability: 1.0,
            delay: Time::ZERO,
        }],
    }
}
#[test]
fn inconsistent_inverse_clock_rolls_back_in_both_schedulers() {
    struct Early;
    impl ClockMapping for Early {
        fn local_time(&self, _: &str, at: Time) -> Result<Time, Error> {
            Ok(at)
        }
        fn host_time(&self, _: &str, _: Time) -> Result<Option<Time>, Error> {
            Ok(Some(Time::ZERO))
        }
    }
    let body = staged_patch();
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    let saved = state.clone();
    let mut storage = body.prepare_storage(&mut state, 8, 8).unwrap();
    assert!(
        body.advance(&mut state, Time::ONE, Time::from_integer(2), &Early)
            .is_err()
    );
    assert_eq!(state, saved);
    assert!(
        body.advance_into(
            &mut state,
            Time::ONE,
            Time::from_integer(2),
            &Early,
            &mut storage
        )
        .is_err()
    );
    assert_eq!(state, saved);
}

fn staged_patch() -> Patch {
    let attack = Stages {
        initial_stage: "on".into(),
        stages: vec![
            stage(
                "on",
                Body::Envelope(
                    Envelope::new(
                        0.0,
                        vec![Segment {
                            progress_table: None,
                            approach: None,
                            duration: Some(t(1, 2)),
                            to: 1.0,
                            curve: 0.0,
                        }],
                    )
                    .unwrap(),
                ),
            ),
            stage(
                "off",
                Body::Envelope(
                    Envelope::new(
                        0.0,
                        vec![Segment {
                            progress_table: None,
                            approach: None,
                            duration: None,
                            to: 0.0,
                            curve: 0.0,
                        }],
                    )
                    .unwrap(),
                ),
            ),
        ],
        transitions: vec![Transition {
            from: vec!["on".into()],
            event: "note_off".into(),
            action: Action::Enter("off".into()),
        }],
    };
    let receiver = Stages {
        initial_stage: "waiting".into(),
        stages: vec![
            stage(
                "waiting",
                Body::Envelope(
                    Envelope::new(
                        0.0,
                        vec![Segment {
                            progress_table: None,
                            approach: None,
                            duration: None,
                            to: 0.0,
                            curve: 0.0,
                        }],
                    )
                    .unwrap(),
                ),
            ),
            stage(
                "high",
                Body::Envelope(
                    Envelope::new(
                        1.0,
                        vec![Segment {
                            progress_table: None,
                            approach: None,
                            duration: Some(t(1, 10)),
                            to: 1.0,
                            curve: 0.0,
                        }],
                    )
                    .unwrap(),
                ),
            ),
        ],
        transitions: vec![Transition {
            from: vec!["waiting".into(), "high".into()],
            event: "cue.go".into(),
            action: Action::Enter("high".into()),
        }],
    };
    Patch {
        children: vec![
            child("attack", Node::Stages(attack)),
            child("receiver", Node::Stages(receiver)),
        ],
        outputs: vec![output("value", "receiver")],
        event_outputs: vec![
            EventOutput {
                name: "finished".into(),
                source: port("attack", "stage.done"),
            },
            EventOutput {
                name: "received".into(),
                source: port("receiver", "stage.done"),
            },
        ],
        connections: vec![Connection {
            source: port("attack", "stage.done"),
            target: "receiver".into(),
            action: ConnectionAction::Cue("go".into()),
            every: 1,
            offset: 0,
            probability: 1.0,
            delay: t(1, 10),
        }],
    }
}
fn attack() -> Envelope {
    let mut envelope = Envelope::new(
        0.0,
        vec![Segment {
            progress_table: None,
            approach: None,
            duration: Some(t(1, 2)),
            to: 1.0,
            curve: 0.0,
        }],
    )
    .unwrap();
    envelope.start = Start::Event;
    envelope
}
fn stage(name: &str, body: Body) -> Stage {
    Stage {
        name: name.into(),
        body,
        markers: vec![],
    }
}
fn child(name: &str, node: Node) -> Child {
    Child {
        name: name.into(),
        node,
    }
}
fn output(name: &str, source: &str) -> Output {
    Output {
        name: name.into(),
        source: source.into(),
    }
}
fn port(child: &str, port: &str) -> Port {
    Port {
        child: child.into(),
        port: port.into(),
    }
}
fn event(at: Time, ordinal: u64, command: ChildCommand) -> ChildEvent {
    ChildEvent {
        at,
        ordinal,
        command,
    }
}
fn t(n: i64, d: i64) -> Time {
    Time::new(n, d).unwrap()
}

#[test]
fn command_budget_includes_work_before_and_at_the_command() {
    let body = clock_patch(ConnectionAction::Sample);
    let mut state = body
        .initial(Time::ZERO, "patch", 0, None, &Seconds)
        .unwrap();
    let saved = state.clone();
    let at = t(8193, 4);
    let result = body.command(
        &mut state,
        "held",
        &event(at, 0, ChildCommand::Sample),
        &Seconds,
        true,
    );
    assert_eq!(result, Err(Error::Capacity));
    assert_eq!(state, saved);
}

#[cfg(feature = "snapshots")]
#[test]
fn restored_sampled_attack_releases_without_freeing_tables() {
    use engelfo::envelope::{EnvelopeCommand, ProgressTable};
    use engelfo::snapshot::Snapshot;
    let mut patch = captured_patch();
    let Node::Envelope(body) = &mut patch.children[0].node else {
        unreachable!()
    };
    body.release = std::mem::take(&mut body.segments);
    body.segments.push(Segment {
        duration: Some(Time::ONE),
        to: 0.5,
        curve: 0.0,
        progress_table: Some(ProgressTable::new(&[0.0, 0.3, 1.0]).unwrap()),
        approach: None,
    });
    let mut state = body.initial(Time::ZERO).unwrap();
    body.command(
        &mut state,
        Time::ZERO,
        0,
        EnvelopeCommand::Playback(Command::NoteOn),
    )
    .unwrap();
    let json = Snapshot::Envelope {
        definition: body.clone(),
        state,
    }
    .to_json()
    .unwrap();
    let Snapshot::Envelope {
        definition,
        mut state,
    } = Snapshot::from_json(&json).unwrap()
    else {
        unreachable!()
    };
    let mut storage = definition.prepare_commands(&mut state).unwrap();
    ALLOCATIONS.set(Some(0));
    let result = definition.command_with_storage(
        &mut state,
        &mut storage,
        t(1, 2),
        0,
        EnvelopeCommand::Playback(Command::NoteOff),
    );
    assert_eq!(ALLOCATIONS.replace(None), Some(0));
    result.unwrap();

    let mut state = patch
        .initial(Time::ZERO, "table", 0, None, &Seconds)
        .unwrap();
    patch
        .command(
            &mut state,
            "envelope",
            &event(Time::ZERO, 0, ChildCommand::Playback(Command::NoteOn)),
            &Seconds,
            true,
        )
        .unwrap();
    let json = Snapshot::Patch {
        definition: patch,
        state,
    }
    .to_json()
    .unwrap();
    let Snapshot::Patch {
        definition,
        mut state,
    } = Snapshot::from_json(&json).unwrap()
    else {
        unreachable!()
    };
    let mut storage = definition.prepare_storage(&mut state, 0, 0).unwrap();
    let command = ChildEvent {
        at: t(1, 2),
        ordinal: 0,
        command: ChildCommand::Playback(Command::NoteOff),
    };
    ALLOCATIONS.set(Some(0));
    let result = definition.command_into(
        &mut state,
        "envelope",
        &command,
        &Seconds,
        true,
        &mut storage,
    );
    assert_eq!(ALLOCATIONS.replace(None), Some(0));
    result.unwrap();
}
