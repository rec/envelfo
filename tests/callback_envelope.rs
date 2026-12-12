use engelfo::envelope::Segment;
use engelfo::stage_capture::callback::{
    CallbackControl, CallbackEnvelope, ControlEvent, queued_control_value,
};
use engelfo::stage_capture::{ControlDepth, Stage};
use engelfo::time::Time;

#[path = "support/allocations.rs"]
mod allocations;
use allocations::ALLOCATIONS;

#[cfg(feature = "snapshots")]
#[test]
fn restored_release_advances_past_binary32_limit_and_rejects_bad_indices() {
    let envelope = CallbackEnvelope::prepare(
        vec![stage(Time::ONE, 1.0)],
        vec![stage(Time::from_integer(600), 0.0)],
        48000,
        false,
    )
    .unwrap();
    let mut saved = serde_json::json!({
        "phase": "release", "index": 0, "started": true, "elapsed": 512.0,
        "duration": 512.0000610351562, "entry": 1.0, "value": 0.0, "target": 0.0
    });
    let mut state = serde_json::from_value(saved.clone()).unwrap();
    for offset in 0..3 {
        envelope.sample(&mut state, offset, false, &[]).unwrap();
    }
    for offset in 3..5 {
        assert_eq!(
            envelope
                .sample(&mut state, offset, false, &[])
                .unwrap()
                .status,
            engelfo::Status::Complete
        );
    }
    for (phase, index) in [("on", 1), ("release", 2)] {
        saved["phase"] = phase.into();
        saved["index"] = index.into();
        let mut bad = serde_json::from_value(saved.clone()).unwrap();
        assert!(envelope.sample(&mut bad, 0, false, &[]).is_err());
    }
}

#[test]
fn cancelled_duration_enters_next_stage_at_the_target() {
    let mut attack = stage(Time::new(7, 10).unwrap(), 1.0);
    for (source, numerator) in [(0, -4), (1, -3)] {
        attack.controls.push(ControlDepth {
            source,
            duration_seconds: Time::new(numerator, 10).unwrap(),
            target: 0.0,
        });
    }
    let envelope = CallbackEnvelope::prepare(
        vec![attack, stage(Time::ONE, 0.0)],
        vec![stage(Time::ONE, 0.0)],
        16,
        false,
    )
    .unwrap();
    let controls = [CallbackControl::new(1.0, &[]).unwrap(); 2];
    let value = envelope
        .sample(&mut envelope.start(), 0, false, &controls)
        .unwrap();
    assert!((value.value - 15.0 / 16.0).abs() < 1e-7);
}

#[test]
fn callback_control_keeps_the_held_value_at_zero_and_uses_queued_events_at_refresh() {
    let events = [
        ControlEvent {
            offset: 37,
            value: 0.25,
        },
        ControlEvent {
            offset: 37,
            value: 0.5,
        },
        ControlEvent {
            offset: 79,
            value: 1.0,
        },
    ];
    let track = CallbackControl::new(0.125, &events).unwrap();
    for offset in 0..=80 {
        assert_eq!(
            queued_control_value(0.125, offset, events),
            track.value(offset)
        );
    }
    assert_eq!(
        [0, 16, 32, 37, 48, 79, 80].map(|offset| track.value(offset)),
        [0.125, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0]
    );
    let boundary = [ControlEvent {
        offset: 0,
        value: 0.75,
    }];
    assert_eq!(
        CallbackControl::new(0.125, &boundary).unwrap().value(0),
        0.75
    );
    assert!(CallbackControl::new(0.0, &[events[2], events[1]]).is_err());
}

#[test]
fn callback_envelope_refresh_follows_declared_blocks_and_replays_inside_them() {
    let mut attack = stage(Time::new(1, 16).unwrap(), 0.25);
    attack.controls.push(ControlDepth {
        source: 0,
        duration_seconds: Time::ZERO,
        target: 0.5,
    });
    let envelope = CallbackEnvelope::prepare(
        vec![attack, stage(Time::ZERO, 0.5)],
        vec![stage(Time::new(1, 32).unwrap(), 0.0)],
        48_000,
        true,
    )
    .unwrap();
    for (size, refresh) in [(256, 1552), (257, 1558)] {
        let callback = (1544 / size) * size;
        let event = [ControlEvent {
            offset: 1544 - callback,
            value: 1.0,
        }];
        let mut state = envelope.start();
        let mut elapsed = 0.0f32;
        let mut last = 0.0;
        let release = refresh + 32;
        ALLOCATIONS.set(Some(0));
        for frame in 512..release {
            let start = (frame / size) * size;
            let control = if start == callback {
                CallbackControl::new(0.0, &event)
            } else {
                CallbackControl::new(if start < callback { 0.0 } else { 1.0 }, &[])
            }
            .unwrap();
            let offset = frame - start;
            if frame == refresh - 1 {
                #[cfg(feature = "snapshots")]
                {
                    assert_eq!(ALLOCATIONS.replace(None), Some(0));
                    state = serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
                    ALLOCATIONS.set(Some(0));
                }
            }
            elapsed += 1.0 / 48_000.0;
            let output = envelope
                .sample(&mut state, offset, false, &[control])
                .unwrap();
            let target = if frame < refresh { 0.25 } else { 0.75 };
            let expected = target * elapsed / 0.0625;
            assert!((output.value - f64::from(expected)).abs() < 2e-7);
            last = output.value;
        }
        let control = CallbackControl::new(0.0, &event).unwrap();
        let output = envelope
            .sample(&mut state, release - callback, true, &[control])
            .unwrap();
        assert!((output.value - last * (1.0 - 1.0 / 1500.0)).abs() < 2e-7);
        assert_eq!(ALLOCATIONS.replace(None), Some(0));
    }
}

#[test]
fn callback_envelope_release_takes_precedence_over_a_zero_duration_refresh() {
    let mut attack = stage(Time::from_integer(4), 0.25);
    attack.controls.push(ControlDepth {
        source: 0,
        duration_seconds: Time::from_integer(-4),
        target: 0.5,
    });
    let envelope = CallbackEnvelope::prepare(
        vec![attack, stage(Time::ONE, 0.5)],
        vec![stage(Time::ONE, 0.0)],
        16,
        true,
    )
    .unwrap();
    for (control_at_refresh, entry) in [(0.875, 0.0625), (1.0, 0.75)] {
        let event = [ControlEvent {
            offset: 16,
            value: control_at_refresh,
        }];
        let controls = [CallbackControl::new(0.0, &event).unwrap()];
        let mut state = envelope.start();
        for offset in 0..16 {
            envelope
                .sample(&mut state, offset, false, &controls)
                .unwrap();
        }
        let mut released = state;
        let after = envelope.sample(&mut state, 16, false, &controls).unwrap();
        let released = envelope.sample(&mut released, 16, true, &controls).unwrap();
        assert!((after.value - (entry + (0.5 - entry) / 16.0)).abs() < 1e-7);
        assert!((released.value - 0.0625 * (1.0 - 1.0 / 16.0)).abs() < 1e-7);
    }
}

fn stage(duration: Time, to: f64) -> Stage {
    Stage {
        segment: Segment {
            duration: Some(duration),
            to,
            curve: 0.0,
            progress_table: None,
            approach: None,
        },
        controls: vec![],
    }
}
