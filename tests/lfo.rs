use engelfo::lfo::{AudioLFO, Clock, Command, Driver, LFO, Reset, Shape, Value};
use engelfo::time::Time;
use engelfo::{Error, Status};

#[path = "support/allocations.rs"]
mod allocations;
use allocations::ALLOCATIONS;

#[test]
fn audio_lfo_samples_before_integration_and_restores_during_fade() {
    let mut definition = LFO::new(Time::ONE).unwrap();
    definition.delay = Time::new(1, 8).unwrap();
    definition.fade = Time::new(1, 2).unwrap();
    definition.center = 0.25;
    definition.depth = 0.75;
    let mut voice = AudioLFO::new(&definition, 8, None).unwrap();
    let delayed = voice.step(1.5, 0.75).unwrap();
    assert_eq!(delayed.value, 0.25);
    assert_eq!(delayed.weight, 0.0);
    assert_eq!(voice.step(0.5, 0.75).unwrap().weight, 0.0);
    assert_eq!(
        voice.step(0.0, 0.5),
        Ok(Value {
            value: 0.75,
            weight: 0.25,
            status: Status::Running,
        })
    );
    let saved = voice.snapshot();
    #[cfg(feature = "snapshots")]
    let saved = serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
    let mut restored = AudioLFO::new(&definition, 8, Some(saved)).unwrap();
    assert!(restored.step(f64::NAN, 0.5).is_err());
    assert!(restored.step(0.0, 0.8).is_err());
    assert_eq!(restored.snapshot(), saved);
    ALLOCATIONS.set(Some(0));
    let sample = restored.step(0.0, 0.25);
    let operations = ALLOCATIONS.replace(None).unwrap();
    assert_eq!(operations, 0);
    let sample = sample.unwrap();
    assert_eq!(sample.value, 0.5);
    assert_eq!(sample.weight, 0.5);
    assert_eq!(sample, voice.step(0.0, 0.25).unwrap());
    assert_eq!(restored.snapshot(), voice.snapshot());
}

#[test]
fn audio_lfo_reset_reuses_a_restored_voice_from_authored_phase_without_allocating() {
    let mut definition = LFO::new(Time::ONE).unwrap();
    definition.phase = Time::new(1, 4).unwrap();
    definition.delay = Time::new(1, 8).unwrap();
    let mut fresh = AudioLFO::new(&definition, 8, None).unwrap();
    let mut advanced = fresh.clone();
    advanced.step(2.0, 1.0).unwrap();
    let mut restored = AudioLFO::new(&definition, 8, Some(advanced.snapshot())).unwrap();
    ALLOCATIONS.set(Some(0));
    restored.reset();
    let operations = ALLOCATIONS.replace(None).unwrap();
    assert_eq!(operations, 0);
    assert_eq!(restored.snapshot(), fresh.snapshot());
    assert_eq!(restored.step(0.0, 1.0), fresh.step(0.0, 1.0));
}

#[test]
fn marker_queries_follow_commands_and_preserve_snapshots() {
    let definition = LFO::new(Time::ONE).unwrap();
    let marker = Time::new(1, 3).unwrap();
    let mut state = definition.initial(Time::ZERO).unwrap();
    let saved = state.clone();
    assert_eq!(
        definition
            .next_marker(&state, marker, Time::ZERO, marker, false)
            .unwrap(),
        None
    );
    assert_eq!(
        definition
            .next_marker(&state, marker, Time::ZERO, marker, true)
            .unwrap(),
        Some(marker)
    );
    assert_eq!(state, saved);
    definition
        .command(&mut state, Time::new(1, 4).unwrap(), 0, Command::Pause)
        .unwrap();
    assert_eq!(
        definition
            .next_marker(&state, marker, Time::ONE, Time::from_integer(2), true)
            .unwrap(),
        None
    );
    definition
        .command(&mut state, Time::ONE, 0, Command::Resume)
        .unwrap();
    assert_eq!(
        definition
            .next_marker(&state, marker, Time::ONE, Time::from_integer(2), true)
            .unwrap(),
        Some(Time::new(13, 12).unwrap())
    );
    definition
        .command(&mut state, Time::ONE, 1, Command::Reverse)
        .unwrap();
    assert_eq!(
        definition
            .next_marker(&state, Time::ZERO, Time::ONE, Time::from_integer(2), true)
            .unwrap(),
        Some(Time::new(5, 4).unwrap())
    );
    definition
        .command(&mut state, Time::ONE, 2, Command::Seek(marker))
        .unwrap();
    assert_eq!(
        definition
            .next_marker(&state, marker, Time::ZERO, Time::from_integer(2), true)
            .unwrap(),
        Some(Time::from_integer(2))
    );
    let saved = state.clone();
    assert_eq!(
        definition.next_marker(&state, Time::ONE, Time::ZERO, Time::ONE, true),
        Err(Error::InvalidDefinition("LFO marker must be in [0, 1)"))
    );
    assert_eq!(state, saved);
}

#[test]
fn reverse_seek_shift_and_clone_preserve_exact_position() {
    let mut definition = LFO::new(Time::ONE).unwrap();
    definition.shape = Shape::Triangle;
    let mut state = definition.initial(Time::ZERO).unwrap();
    definition
        .command(&mut state, Time::new(1, 4).unwrap(), 0, Command::Reverse)
        .unwrap();
    assert_eq!(
        definition
            .value(&state, Time::new(1, 2).unwrap())
            .unwrap()
            .value,
        -1.0
    );
    definition
        .command(
            &mut state,
            Time::new(1, 2).unwrap(),
            0,
            Command::Seek(Time::new(3, 4).unwrap()),
        )
        .unwrap();
    definition
        .command(
            &mut state,
            Time::new(1, 2).unwrap(),
            1,
            Command::Shift(Time::new(1, 4).unwrap()),
        )
        .unwrap();
    let restored = state.clone();
    assert_eq!(
        definition
            .value(&restored, Time::new(1, 2).unwrap())
            .unwrap()
            .value,
        -1.0
    );
    assert_eq!(
        definition
            .value(&state, Time::new(3, 4).unwrap())
            .unwrap()
            .value,
        0.0
    );
}

#[test]
fn failed_commands_leave_the_complete_snapshot_unchanged() {
    let mut definition = LFO::new(Time::from_integer(i64::MAX)).unwrap();
    let mut state = definition.initial(Time::ZERO).unwrap();
    let before = state.clone();
    assert_eq!(
        definition.command(&mut state, Time::from_integer(2), 0, Command::Pause),
        Err(Error::Overflow)
    );
    assert_eq!(state, before);
    definition.rate = Time::ONE;
    for command in [
        Command::Rate(Time::from_integer(-1)),
        Command::Seek(Time::from_integer(2)),
    ] {
        assert!(
            definition
                .command(&mut state, Time::ZERO, 0, command)
                .is_err()
        );
        assert_eq!(state, before);
    }
    definition
        .command(&mut state, Time::ZERO, 0, Command::Pause)
        .unwrap();
    let paused = state.clone();
    assert_eq!(
        definition.command(&mut state, Time::ZERO, 0, Command::Resume),
        Err(Error::EventOrder)
    );
    assert_eq!(state, paused);
    assert_eq!(
        definition.value(&state, Time::from_integer(-1)),
        Err(Error::TimeReversed)
    );
}

#[test]
fn pause_freezes_activation_age_and_reset_restarts_it() {
    let mut definition = LFO::new(Time::ONE).unwrap();
    definition.shape = Shape::Square;
    definition.fade = Time::ONE;
    let mut state = definition.initial(Time::ZERO).unwrap();
    definition
        .command(&mut state, Time::new(1, 4).unwrap(), 0, Command::Pause)
        .unwrap();
    assert_eq!(
        definition
            .value(&state, Time::from_integer(2))
            .unwrap()
            .weight,
        0.25
    );
    definition
        .command(&mut state, Time::from_integer(2), 0, Command::Reset)
        .unwrap();
    assert_eq!(
        definition
            .value(&state, Time::from_integer(3))
            .unwrap()
            .weight,
        0.0
    );
    definition
        .command(&mut state, Time::from_integer(3), 0, Command::Resume)
        .unwrap();
    assert_eq!(
        definition
            .value(&state, Time::new(7, 2).unwrap())
            .unwrap()
            .weight,
        0.5
    );
}

#[test]
fn waveform_decisions_remain_exact_near_i64_limits() {
    let mut definition = LFO::new(Time::ZERO).unwrap();
    definition.phase = Time::new(i64::MAX - 1, i64::MAX).unwrap();
    definition.duty = definition.phase;
    let state = definition.initial(Time::ZERO).unwrap();
    definition.shape = Shape::Square;
    assert_eq!(definition.value(&state, Time::ZERO).unwrap().value, -1.0);
    definition.shape = Shape::Triangle;
    assert_eq!(definition.value(&state, Time::ZERO).unwrap().value, 1.0);
    definition.duty = Time::ZERO;
    assert!(
        definition
            .value(&state, Time::ZERO)
            .unwrap()
            .value
            .is_finite()
    );
    definition.duty = Time::ONE;
    assert!(
        definition
            .value(&state, Time::ZERO)
            .unwrap()
            .value
            .is_finite()
    );
}

#[test]
fn parabolic_scalar_and_audio_lfos_agree_across_wrap() {
    let mut definition = LFO::new(Time::ONE).unwrap();
    definition.shape = Shape::Parabolic;
    definition.phase = Time::new(1, 8).unwrap();
    definition.duty = Time::ZERO;
    let state = definition.initial(Time::ZERO).unwrap();
    let mut audio = AudioLFO::new(&definition, 8, None).unwrap();
    let expected = [0.75, 1.0, 0.75, 0.0, -0.75, -1.0, -0.75, 0.0, 0.75, 1.0];
    for (frame, expected) in expected.into_iter().enumerate() {
        let at = Time::new(frame as i64, 8).unwrap();
        let scalar = definition.value(&state, at).unwrap();
        assert_eq!(scalar.value, expected);
        assert_eq!(audio.step(1.0, 1.0).unwrap(), scalar);
    }
}

#[test]
fn reset_policies_match_trigger_transport_and_free_playback() {
    for reset in [Reset::Trigger, Reset::Transport, Reset::Free] {
        for command in [Command::NoteOn, Command::NoteOff, Command::Transport] {
            let mut definition = LFO::new(Time::ONE).unwrap();
            definition.shape = Shape::Triangle;
            definition.reset = reset;
            let mut state = definition.initial(Time::ZERO).unwrap();
            definition
                .command(&mut state, Time::new(1, 4).unwrap(), 0, command)
                .unwrap();
            let resets = (reset == Reset::Trigger && command == Command::NoteOn)
                || (reset == Reset::Transport && command == Command::Transport);
            assert_eq!(
                definition
                    .value(&state, Time::new(1, 4).unwrap())
                    .unwrap()
                    .value,
                if resets { -1.0 } else { 0.0 }
            );
        }
    }
}

#[test]
fn transport_driver_validates_its_clock_and_rejects_state_commands() {
    let mut definition = LFO::new(Time::ONE).unwrap();
    definition.driver = Driver::Transport;
    assert!(definition.initial(Time::ZERO).is_err());
    definition.clock = Clock::Beats;
    definition.reset = Reset::Transport;
    let mut state = definition.initial(Time::ZERO).unwrap();
    let before = state.clone();
    assert!(
        definition
            .command(&mut state, Time::ZERO, 0, Command::Pause)
            .is_err()
    );
    assert_eq!(state, before);
    definition.fade = Time::ONE;
    assert!(definition.initial(Time::ZERO).is_err());
}

#[test]
fn saturated_fade_does_not_overflow_signal_only_arithmetic() {
    let mut definition = LFO::new(Time::ZERO).unwrap();
    definition.delay = Time::new(1, i64::MAX).unwrap();
    let state = definition.initial(Time::ZERO).unwrap();
    assert_eq!(
        definition
            .value(&state, Time::from_integer(i64::MAX))
            .unwrap()
            .weight,
        1.0
    );
    definition.delay = Time::ZERO;
    definition.fade = Time::new(1, i64::MAX).unwrap();
    let state = definition.initial(Time::ZERO).unwrap();
    assert_eq!(
        definition
            .value(&state, Time::from_integer(i64::MAX))
            .unwrap()
            .weight,
        1.0
    );
}
