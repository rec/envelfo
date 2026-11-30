use engelfo::envelope::{ProgressTable, Segment};
use engelfo::stage_capture::{ControlDepth, Stage, StageEntryEnvelope};
use engelfo::time::Time;
use engelfo::{Error, Status};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[path = "support/allocations.rs"]
mod allocations;
use allocations::ALLOCATIONS;

const CONTROLS: [&str; 3] = ["accent", "slow", "tail"];

#[test]
fn stage_controls_capture_boundary_values_and_replay_from_snapshots() {
    let case = fixture();
    let envelope = prepare(&case["definition"], case["sample_rate"].as_i64().unwrap());
    let onset = case["onset"].as_i64().unwrap();
    let note_off = case["note_off"].as_i64().unwrap();
    let snapshot_frame = case["snapshot_frame"].as_i64().unwrap();
    let observations = case["observations"].as_array().unwrap();
    let mut reads = [(usize::MAX, -1i64); 4];
    let mut count = 0;
    let lookup = |source, frame| lookup(&case, source, frame);
    let mut observe = |source, frame| {
        reads[count] = (source, frame);
        count += 1;
        lookup(source, frame)
    };

    ALLOCATIONS.set(Some(0));
    let mut state = envelope.start(onset, &mut observe).unwrap();
    let mut saved = state;
    let mut saved_release = state;
    let mut after_transition = state;
    let mut after_release = state;
    for row in observations {
        let frame = row[0].as_i64().unwrap();
        state = if frame == note_off {
            envelope.note_off(state, frame, &mut observe).unwrap()
        } else {
            envelope.settle(state, frame, &mut observe).unwrap()
        };
        let value = envelope.value(state, frame).unwrap();
        let status = match row[2].as_str().unwrap() {
            "running" => Status::Running,
            "complete" => Status::Complete,
            _ => panic!("unexpected status"),
        };
        assert_eq!(value.status, status);
        assert!((value.value - row[1].as_f64().unwrap()).abs() < 1e-14);
        if frame == snapshot_frame {
            saved = state;
        } else if frame == 14 {
            after_transition = state;
        } else if frame == 16 {
            saved_release = state;
        } else if frame == 20 {
            after_release = state;
        }
    }
    assert_eq!(ALLOCATIONS.replace(None), Some(0));
    let reads = reads[..count]
        .iter()
        .map(|&(source, frame)| json!([CONTROLS[source], frame]))
        .collect::<Vec<_>>();
    assert_eq!(json!(reads), case["capture_reads"]);

    #[cfg(feature = "snapshots")]
    {
        saved = serde_json::from_value(serde_json::to_value(saved).unwrap()).unwrap();
        saved_release =
            serde_json::from_value(serde_json::to_value(saved_release).unwrap()).unwrap();
    }
    assert_eq!(
        envelope.settle(saved, 14, lookup).unwrap(),
        after_transition
    );
    assert_eq!(
        envelope.note_off(saved_release, 20, lookup).unwrap(),
        after_release
    );
    let transition = case["release_at_transition"][0].as_i64().unwrap();
    let state = envelope
        .note_off(envelope.start(onset, lookup).unwrap(), transition, lookup)
        .unwrap();
    assert_eq!(
        envelope.value(state, transition).unwrap().value,
        case["release_at_transition"][1].as_f64().unwrap()
    );
}

#[test]
fn stage_capture_ceil_follows_exact_boundary_and_fractional_weights() {
    let case = fixture();
    for row in case["rounding"].as_array().unwrap() {
        let definition = json!({
            "segments": [{"duration": row["base"], "to": 0.5}],
            "release": [{"duration": "0 s", "to": 0}],
            "stage_controls": [
                {"phase": "on", "segment_index": 0, "duration_depths": row["depths"]}
            ],
        });
        let envelope = prepare(&definition, case["sample_rate"].as_i64().unwrap());
        let state = envelope
            .start(0, |source, _| {
                Ok(row["values"][CONTROLS[source]].as_f64().unwrap())
            })
            .unwrap();
        assert_eq!(state.end_frame(), row["first_end"].as_i64(), "{row}");
        if state.end_frame().is_none() {
            let value = envelope.value(state, 0).unwrap();
            assert_eq!(value.status, Status::Held);
            assert_eq!(value.value, 0.5);
        }
    }
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("../conformance/stage-entry-envelope.json")).unwrap()
}

fn lookup(case: &Value, source: usize, frame: i64) -> Result<f64, Error> {
    Ok(case["controls"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|row| row[1] == CONTROLS[source] && row[0].as_i64().unwrap() <= frame)
        .map_or(0.0, |row| row[2].as_f64().unwrap()))
}

fn prepare(definition: &Value, rate: i64) -> StageEntryEnvelope {
    let stages = |key: &str, phase: &str| {
        definition[key]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(index, part)| {
                let control = definition["stage_controls"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| row["phase"] == phase && row["segment_index"] == index);
                let depths = control.map_or_else(Vec::new, |row| {
                    let durations = row["duration_depths"].as_object();
                    let targets = row["target_depths"].as_object();
                    durations
                        .into_iter()
                        .chain(targets)
                        .flat_map(|m| m.keys())
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .map(|name| ControlDepth {
                            source: CONTROLS.iter().position(|&n| n == name).unwrap(),
                            duration_seconds: durations
                                .and_then(|m| m.get(name))
                                .map_or(Time::ZERO, seconds),
                            target: targets
                                .and_then(|m| m.get(name))
                                .and_then(Value::as_f64)
                                .unwrap_or(0.0),
                        })
                        .collect()
                });
                Stage {
                    segment: Segment {
                        duration: Some(seconds(&part["duration"])),
                        to: part["to"].as_f64().unwrap(),
                        curve: 0.0,
                        approach: None,
                        progress_table: part["progress_table"].as_array().map(|points| {
                            let values = points
                                .iter()
                                .map(|v| v.as_f64().unwrap())
                                .collect::<Vec<_>>();
                            ProgressTable::new(&values).unwrap()
                        }),
                    },
                    controls: depths,
                }
            })
            .collect()
    };
    StageEntryEnvelope::prepare(
        0.0,
        stages("segments", "on"),
        stages("release", "release"),
        rate,
    )
    .unwrap()
}

fn seconds(value: &Value) -> Time {
    value
        .as_str()
        .unwrap()
        .strip_suffix(" s")
        .unwrap()
        .parse()
        .unwrap()
}
