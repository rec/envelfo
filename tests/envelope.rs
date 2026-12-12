use engelfo::approach::ExponentialApproach;
use engelfo::envelope::{
    Envelope, EnvelopeCommand, Initial, Marker, Playback, ProgressTable, Retrigger, Segment, Start,
};
use engelfo::lfo::{Command, Direction};
use engelfo::time::Time;
use engelfo::{Error, Status};

#[path = "support/allocations.rs"]
mod allocations;
use allocations::ALLOCATIONS;

#[test]
fn prepared_choke_captures_shortens_and_preserves_the_terminal_fade() {
    let mut body = Envelope::new(1.0, vec![segment(Time::ONE, 1.0)]).unwrap();
    body.release = vec![
        Segment {
            progress_table: None,
            approach: Some(ExponentialApproach {
                clock_units_per_second: Time::ONE,
                asymptote: 0.0,
                time_constant: 1.0,
                minimum_time_constant: 0.1,
                threshold: 0.5,
                transition_to: 0.25,
                transition_seconds: 0.125,
                minimum_transition_distance: 0.0,
            }),
            ..segment(Time::ZERO, 0.25)
        },
        Segment {
            progress_table: Some(ProgressTable::new(&[0.0, 0.25, 1.0]).unwrap()),
            ..segment(t(1, 8), 0.0)
        },
    ];
    let mut state = body.initial(Time::ZERO).unwrap();
    body.command(&mut state, Time::ZERO, 0, EnvelopeCommand::Start)
        .unwrap();
    let mut storage = body.prepare_commands(&mut state).unwrap();
    ALLOCATIONS.set(Some(0));
    let result = body.choke_release_with_storage(&mut state, &mut storage, Time::ZERO, 1, 0.5);
    let operations = ALLOCATIONS.replace(None).unwrap();
    assert_eq!(operations, 0);
    result.unwrap();
    assert_eq!(body.value(&state, Time::ZERO).unwrap().value, 1.0);
    let end = body.complete_at(&state).unwrap().unwrap();
    let at = t(1, 16);
    let captured = body.value(&state, at).unwrap();
    body.choke_release_with_storage(&mut state, &mut storage, at, 0, 2.0)
        .unwrap();
    assert_eq!(body.complete_at(&state).unwrap(), Some(end));
    assert_eq!(body.value(&state, at).unwrap(), captured);

    ALLOCATIONS.set(Some(0));
    let result = body.choke_release_with_storage(&mut state, &mut storage, at, 1, 0.01);
    let operations = ALLOCATIONS.replace(None).unwrap();
    assert_eq!(operations, 0);
    result.unwrap();
    assert_eq!(body.value(&state, at).unwrap(), captured);
    let shortened = body.complete_at(&state).unwrap().unwrap();
    assert!(shortened < end);
    let before = state.clone();
    assert_eq!(
        body.choke_release_with_storage(&mut state, &mut storage, at, 1, 0.0),
        Err(Error::EventOrder)
    );
    assert_eq!(state, before);

    #[cfg(feature = "snapshots")]
    let (body, mut state, mut storage) = {
        use engelfo::snapshot::Snapshot;
        let json = Snapshot::Envelope {
            definition: body,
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
        let storage = definition.prepare_commands(&mut state).unwrap();
        (definition, state, storage)
    };

    let fade = shortened.checked_sub(t(3, 16)).unwrap();
    let fading = body.value(&state, fade).unwrap();
    body.choke_release_with_storage(&mut state, &mut storage, fade, 0, 0.0)
        .unwrap();
    assert_eq!(body.value(&state, fade).unwrap(), fading);
    assert_eq!(body.complete_at(&state).unwrap(), Some(shortened));
    let appended = shortened.checked_sub(t(1, 8)).unwrap();
    assert_eq!(body.value(&state, appended).unwrap().value, 0.25);
    let midpoint = appended.checked_add(t(1, 16)).unwrap();
    assert_eq!(body.value(&state, midpoint).unwrap().value, 0.1875);
    assert_eq!(body.value(&state, shortened).unwrap().value, 0.0);
    let finished = shortened.checked_add(Time::ONE).unwrap();
    body.choke_release_with_storage(&mut state, &mut storage, finished, 0, 0.0)
        .unwrap();
    assert_eq!(body.complete_at(&state).unwrap(), Some(shortened));
}

#[test]
fn sampled_progress_reverses_and_captures_release_from_the_current_level() {
    let mut body = ramp();
    body.segments[0].progress_table = Some(ProgressTable::new(&[0.0, 0.25, 1.0]).unwrap());
    body.release = vec![Segment {
        progress_table: Some(ProgressTable::new(&[0.0, 0.75, 1.0]).unwrap()),
        ..segment(Time::ONE, 0.0)
    }];
    let mut state = body.initial(Time::ZERO).unwrap();
    body.command(&mut state, Time::ZERO, 0, EnvelopeCommand::Start)
        .unwrap();
    assert_eq!(body.value(&state, t(1, 4)).unwrap().value, 0.125);
    body.command(
        &mut state,
        t(5, 8),
        0,
        EnvelopeCommand::Playback(Command::Reverse),
    )
    .unwrap();
    assert_eq!(body.value(&state, t(5, 8)).unwrap().value, 0.4375);
    let gate = t(7, 8);
    body.command(
        &mut state,
        gate,
        0,
        EnvelopeCommand::Playback(Command::NoteOff),
    )
    .unwrap();
    // Release retains the playback direction and starts at progress zero.
    assert_eq!(
        body.value(&state, gate.checked_add(t(1, 4)).unwrap())
            .unwrap()
            .value,
        0.1875
    );
    body.command(
        &mut state,
        gate,
        1,
        EnvelopeCommand::Playback(Command::Reverse),
    )
    .unwrap();
    for (elapsed, expected) in [
        (Time::ZERO, 0.1875),
        (t(1, 4), 0.1171875),
        (t(1, 2), 0.046875),
        (Time::ONE, 0.0),
    ] {
        assert_eq!(
            body.value(&state, gate.checked_add(elapsed).unwrap())
                .unwrap()
                .value,
            expected
        );
    }
}

#[test]
fn sampled_progress_requires_normalized_knots_and_finite_uncurved_stages() {
    for points in [
        &[0.0][..],
        &[0.1, 1.0],
        &[0.0, 0.9],
        &[0.0, 0.75, 0.25, 1.0],
        &[0.0, f64::NAN, 1.0],
        &[0.0, 1.1, 1.0],
    ] {
        assert!(ProgressTable::new(points).is_err());
    }
    let mut points = [0.0; 129];
    points[128] = 1.0;
    assert!(ProgressTable::new(&points).is_err());
    points[127] = 1.0;
    assert!(ProgressTable::new(&points[..128]).is_ok());
    let progress_table = ProgressTable::new(&[0.0, 0.25, 1.0]).unwrap();
    for (duration, curve) in [(None, 0.0), (Some(Time::ONE), 1.0)] {
        assert!(
            Envelope::new(
                0.0,
                vec![Segment {
                    duration,
                    curve,
                    progress_table: Some(progress_table.clone()),
                    ..segment(Time::ONE, 1.0)
                }]
            )
            .is_err()
        );
    }
}

#[test]
fn release_captures_the_in_flight_level_and_retrigger_policy_is_explicit() {
    for (policy, expected) in [
        (Retrigger::Current, 0.25),
        (Retrigger::Initial, 0.0),
        (Retrigger::Ignore, 0.25),
    ] {
        let mut body = ramp();
        body.release = vec![segment(Time::ONE, 0.0)];
        body.retrigger = policy;
        let mut state = body.initial(Time::ZERO).unwrap();
        body.command(
            &mut state,
            Time::ZERO,
            0,
            EnvelopeCommand::Playback(Command::NoteOn),
        )
        .unwrap();
        body.command(
            &mut state,
            t(1, 2),
            0,
            EnvelopeCommand::Playback(Command::NoteOff),
        )
        .unwrap();
        assert_eq!(body.value(&state, t(3, 4)).unwrap().value, 0.375);
        body.command(
            &mut state,
            Time::ONE,
            0,
            EnvelopeCommand::Playback(Command::NoteOn),
        )
        .unwrap();
        assert_eq!(body.value(&state, Time::ONE).unwrap().value, expected);
        assert_eq!(
            body.value(&state, t(3, 2)).unwrap().value,
            if policy == Retrigger::Ignore {
                0.0
            } else {
                (expected + 1.0) / 2.0
            }
        );
    }
}

#[test]
fn event_started_envelope_ignores_note_on_until_explicit_start() {
    let mut body = ramp();
    body.start = Start::Event;
    let mut state = body.initial(Time::ZERO).unwrap();
    body.command(
        &mut state,
        Time::ONE,
        0,
        EnvelopeCommand::Playback(Command::NoteOn),
    )
    .unwrap();
    assert_eq!(body.value(&state, Time::ONE).unwrap().status, Status::Idle);
    body.command(&mut state, Time::ONE, 1, EnvelopeCommand::Start)
        .unwrap();
    assert_eq!(body.value(&state, t(3, 2)).unwrap().value, 0.5);
}

#[test]
fn zero_length_segments_apply_immediately_and_curves_stay_finite() {
    for curve in [-1000.0, -4.0, 0.0, 4.0, 1000.0] {
        let body = Envelope::new(
            0.0,
            vec![
                segment(Time::ZERO, 0.25),
                Segment {
                    progress_table: None,
                    approach: None,
                    duration: Some(Time::ONE),
                    to: 1.0,
                    curve,
                },
            ],
        )
        .unwrap();
        let state = body.initial(Time::ZERO).unwrap();
        assert_eq!(body.value(&state, Time::ZERO).unwrap().value, 0.25);
        let value = body.value(&state, t(1, 2)).unwrap().value;
        let expected = if curve < 0.0 {
            0.25 + 0.75 / (1.0 + (curve / 2.0).exp())
        } else {
            0.25 + 0.75 * (-curve / 2.0).exp() / (1.0 + (-curve / 2.0).exp())
        };
        assert!((value - expected).abs() < 1e-12);
        assert_eq!(body.value(&state, Time::ONE).unwrap().value, 1.0);
    }
    let body = Envelope::new(0.0, vec![segment(Time::ZERO, 1.0)]).unwrap();
    let state = body.initial(Time::ZERO).unwrap();
    assert_eq!(
        body.value(&state, Time::ZERO).unwrap().status,
        Status::Complete
    );
}

#[test]
fn pause_reverse_seek_and_shift_preserve_exact_playback() {
    let body = ramp();
    let mut state = body.initial(Time::ZERO).unwrap();
    body.command(
        &mut state,
        t(1, 4),
        0,
        EnvelopeCommand::Playback(Command::Pause),
    )
    .unwrap();
    assert_eq!(body.value(&state, Time::ONE).unwrap().value, 0.25);
    body.command(
        &mut state,
        Time::ONE,
        0,
        EnvelopeCommand::Playback(Command::Resume),
    )
    .unwrap();
    body.command(
        &mut state,
        Time::ONE,
        1,
        EnvelopeCommand::Playback(Command::Reverse),
    )
    .unwrap();
    assert_eq!(body.value(&state, t(9, 8)).unwrap().value, 0.125);
    body.command(
        &mut state,
        t(9, 8),
        0,
        EnvelopeCommand::Playback(Command::Seek(t(3, 4))),
    )
    .unwrap();
    body.command(
        &mut state,
        t(9, 8),
        1,
        EnvelopeCommand::Playback(Command::Shift(Time::ONE)),
    )
    .unwrap();
    assert_eq!(body.value(&state, t(9, 8)).unwrap().value, 1.0);
}

#[test]
fn finite_repeats_count_actual_forward_and_reverse_crossings() {
    for mode in [Playback::Loop, Playback::PingPong] {
        for direction in [Direction::Forward, Direction::Reverse] {
            let mut body = ramp();
            body.playback = mode;
            body.repeat_count = Some(2);
            let mut state = body.initial(Time::ZERO).unwrap();
            if direction == Direction::Reverse {
                body.command(
                    &mut state,
                    Time::ZERO,
                    0,
                    EnvelopeCommand::Playback(Command::Reverse),
                )
                .unwrap();
            }
            assert_eq!(body.value(&state, t(3, 2)).unwrap().status, Status::Running);
            let value = body.value(&state, Time::from_integer(2)).unwrap();
            assert_eq!(value.status, Status::Complete);
            assert_eq!(
                value.value,
                if mode == Playback::Loop && direction == Direction::Forward {
                    1.0
                } else {
                    0.0
                }
            );
            body.command(
                &mut state,
                Time::ONE,
                1,
                EnvelopeCommand::Playback(Command::Pause),
            )
            .unwrap();
            body.command(
                &mut state,
                Time::from_integer(2),
                0,
                EnvelopeCommand::Playback(Command::Resume),
            )
            .unwrap();
            assert_eq!(body.value(&state, Time::from_integer(3)).unwrap(), value);
        }
    }
}

#[test]
fn named_ping_pong_repeats_hold_the_last_boundary_value() {
    let mut body = ramp();
    body.playback = Playback::PingPong;
    body.repeat_count = Some(2);
    body.markers = vec![marker("lower", t(1, 4)), marker("upper", t(3, 4))];
    body.loop_bounds = Some((t(1, 4), t(3, 4)));
    let state = body.initial(Time::ZERO).unwrap();
    assert_eq!(body.value(&state, Time::ONE).unwrap().value, 0.5);
    let final_value = body.value(&state, t(5, 4)).unwrap();
    assert_eq!(final_value.value, 0.25);
    assert_eq!(final_value.status, Status::Complete);
    assert_eq!(
        body.value(&state, Time::from_integer(3)).unwrap(),
        final_value
    );
}

#[test]
fn invalid_commands_and_time_overflow_leave_snapshot_unchanged() {
    let body = ramp();
    let mut state = body.initial(Time::ZERO).unwrap();
    let saved = state.clone();
    for command in [
        Command::Rate(Time::ONE),
        Command::Reset,
        Command::Seek(Time::from_integer(2)),
    ] {
        assert!(
            body.command(&mut state, t(1, 4), 0, EnvelopeCommand::Playback(command))
                .is_err()
        );
        assert_eq!(state, saved);
    }
    body.command(
        &mut state,
        t(1, 4),
        0,
        EnvelopeCommand::Playback(Command::Pause),
    )
    .unwrap();
    let saved = state.clone();
    assert_eq!(
        body.command(
            &mut state,
            t(1, 4),
            0,
            EnvelopeCommand::Playback(Command::Resume)
        ),
        Err(Error::EventOrder)
    );
    assert_eq!(state, saved);
    let mut body = ramp();
    body.segments[0].duration = Some(t(1, 2));
    let mut state = body.initial(Time::ZERO).unwrap();
    let saved = state.clone();
    assert_eq!(
        body.command(
            &mut state,
            Time::from_integer(i64::MAX),
            0,
            EnvelopeCommand::Playback(Command::Pause)
        ),
        Err(Error::Overflow)
    );
    assert_eq!(state, saved);
}

#[test]
fn current_initial_requires_stage_entry_and_definitions_validate_ranges() {
    let mut body = ramp();
    body.initial = Initial::Current;
    assert!(body.initial(Time::ZERO).is_err());
    body.initial = Initial::Value(0.0);
    body.segments[0].to = -1.0;
    assert!(body.validate().is_err());
    body.bipolar = true;
    assert!(body.validate().is_ok());
    body.playback = Playback::Loop;
    body.repeat_count = Some(0);
    assert!(body.validate().is_err());
}

fn ramp() -> Envelope {
    Envelope::new(0.0, vec![segment(Time::ONE, 1.0)]).unwrap()
}
fn segment(duration: Time, to: f64) -> Segment {
    Segment {
        progress_table: None,
        approach: None,
        duration: Some(duration),
        to,
        curve: 0.0,
    }
}
fn marker(name: &str, position: Time) -> Marker {
    Marker {
        name: name.into(),
        position,
    }
}
fn t(n: i64, d: i64) -> Time {
    Time::new(n, d).unwrap()
}

#[test]
fn changing_wait_segments_rejects_the_saved_cursor() {
    let wait = Segment {
        duration: None,
        ..segment(Time::ZERO, 0.0)
    };
    let mut body = Envelope::new(0.0, vec![wait.clone(), wait, segment(Time::ONE, 1.0)]).unwrap();
    let mut state = body.initial(Time::ZERO).unwrap();
    for ordinal in 0..2 {
        body.command(&mut state, Time::ZERO, ordinal, EnvelopeCommand::Advance)
            .unwrap();
    }
    let saved = state.clone();
    body.segments.truncate(1);
    assert!(body.value(&state, Time::ONE).is_err());
    assert!(body.complete_at(&state).is_err());
    assert!(
        body.command(&mut state, Time::ONE, 0, EnvelopeCommand::Advance)
            .is_err()
    );
    assert_eq!(state, saved);
}
