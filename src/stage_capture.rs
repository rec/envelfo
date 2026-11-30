//! Forward finite envelope stages that read part controls at entry.

use crate::envelope::{Segment, segment_progress};
use crate::lfo::Value;
use crate::time::Time;
use crate::{Error, Status};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    feature = "snapshots",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
pub enum Phase {
    On,
    Release,
}

/// One prebound control with an additive duration and target depth.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlDepth {
    pub source: usize,
    pub duration_seconds: Time,
    pub target: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stage {
    /// The fixed shape and base values. Duration is expressed in seconds.
    pub segment: Segment,
    /// Supply controls in portable name order, before binding names to indices.
    pub controls: Vec<ControlDepth>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(
    feature = "snapshots",
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
pub struct StageEntryState {
    phase: Phase,
    at: i64,
    segment_index: usize,
    entry_frame: i64,
    entry_level: f64,
    end_frame: Option<i64>,
    target: f64,
}

impl StageEntryState {
    pub fn phase(self) -> Phase {
        self.phase
    }

    /// The next boundary, absent at the terminal held or completed level.
    pub fn end_frame(self) -> Option<i64> {
        self.end_frame
    }
}

#[derive(Clone, Debug, PartialEq)]
struct PreparedDepth {
    source: usize,
    frames: Time,
    target: f64,
}

#[derive(Clone, Debug, PartialEq)]
struct PreparedStage {
    segment: Segment,
    frames: Time,
    depths: Vec<PreparedDepth>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StageEntryEnvelope {
    initial: f64,
    on: Vec<PreparedStage>,
    release: Vec<PreparedStage>,
}

impl StageEntryEnvelope {
    pub fn prepare(
        initial: f64,
        on: Vec<Stage>,
        release: Vec<Stage>,
        sample_rate: i64,
    ) -> Result<Self, Error> {
        if sample_rate <= 0
            || !(0.0..=1.0).contains(&initial)
            || on.is_empty()
            || release.last().is_none_or(|last| {
                last.segment.to != 0.0 || last.controls.iter().any(|depth| depth.target != 0.0)
            })
            || on
                .iter()
                .chain(&release)
                .all(|stage| stage.controls.is_empty())
        {
            return Err(Error::InvalidDefinition("Invalid stage capture envelope"));
        }
        let rate = Time::from_integer(sample_rate);
        Ok(Self {
            initial,
            on: prepare_phase(on, rate)?,
            release: prepare_phase(release, rate)?,
        })
    }

    /// Capture the first stage using the controls at the activation frame.
    pub fn start(
        &self,
        frame: i64,
        mut observe: impl FnMut(usize, i64) -> Result<f64, Error>,
    ) -> Result<StageEntryState, Error> {
        if frame < 0 {
            return Err(Error::InvalidTime);
        }
        let state = self.enter(Phase::On, 0, frame, self.initial, &mut observe)?;
        self.settle(state, frame, observe)
    }

    /// Capture stages through frame, reading controls at each actual boundary.
    pub fn settle(
        &self,
        mut state: StageEntryState,
        frame: i64,
        mut observe: impl FnMut(usize, i64) -> Result<f64, Error>,
    ) -> Result<StageEntryState, Error> {
        self.validate_state(state)?;
        if frame < state.at {
            return Err(Error::TimeReversed);
        }
        while let Some(end) = state.end_frame.filter(|end| *end <= frame) {
            state = self.enter(
                state.phase,
                state.segment_index + 1,
                end,
                state.target,
                &mut observe,
            )?;
        }
        state.at = frame;
        Ok(state)
    }

    /// Settle through the release frame and capture the analytic outgoing level.
    pub fn note_off(
        &self,
        state: StageEntryState,
        frame: i64,
        mut observe: impl FnMut(usize, i64) -> Result<f64, Error>,
    ) -> Result<StageEntryState, Error> {
        let state = self.settle(state, frame, &mut observe)?;
        if state.phase == Phase::Release {
            return Ok(state);
        }
        let entry = self.value(state, frame)?.value;
        let state = self.enter(Phase::Release, 0, frame, entry, &mut observe)?;
        self.settle(state, frame, observe)
    }

    /// Observe within the captured span or after its settled terminal level.
    pub fn value(&self, state: StageEntryState, frame: i64) -> Result<Value, Error> {
        self.validate_state(state)?;
        if frame < state.entry_frame || state.end_frame.is_some_and(|end| frame >= end) {
            return Err(Error::Unsupported(
                "Settle the envelope before observing a different stage",
            ));
        }
        let (value, status) = match state.end_frame {
            Some(end) => {
                let part = &self.parts(state.phase)[state.segment_index].segment;
                let progress =
                    (frame - state.entry_frame) as f64 / (end - state.entry_frame) as f64;
                (
                    state.entry_level
                        + (state.target - state.entry_level) * segment_progress(part, progress),
                    Status::Running,
                )
            }
            None if state.phase == Phase::On => (state.target, Status::Held),
            None => (state.target, Status::Complete),
        };
        Ok(Value {
            value,
            weight: 1.0,
            status,
        })
    }

    fn validate_state(&self, state: StageEntryState) -> Result<(), Error> {
        let count = self.parts(state.phase).len();
        if state.entry_frame < 0
            || state.at < state.entry_frame
            || match state.end_frame {
                Some(end) => state.segment_index >= count || end < state.at,
                None => state.segment_index != count || state.entry_level != state.target,
            }
            || !(0.0..=1.0).contains(&state.entry_level)
            || !(0.0..=1.0).contains(&state.target)
        {
            return Err(Error::InvalidDefinition("Invalid captured envelope stage"));
        }
        Ok(())
    }

    fn parts(&self, phase: Phase) -> &[PreparedStage] {
        match phase {
            Phase::On => &self.on,
            Phase::Release => &self.release,
        }
    }

    fn enter(
        &self,
        phase: Phase,
        index: usize,
        frame: i64,
        entry: f64,
        observe: &mut impl FnMut(usize, i64) -> Result<f64, Error>,
    ) -> Result<StageEntryState, Error> {
        let (end_frame, target) = match self.parts(phase).get(index) {
            Some(stage) => {
                let (duration, target) = stage.capture(frame, observe)?;
                (
                    Some(frame.checked_add(duration).ok_or(Error::Overflow)?),
                    target,
                )
            }
            None => (None, entry),
        };
        Ok(StageEntryState {
            phase,
            at: frame,
            segment_index: index,
            entry_frame: frame,
            entry_level: entry,
            end_frame,
            target,
        })
    }
}

impl PreparedStage {
    fn capture(
        &self,
        frame: i64,
        observe: &mut impl FnMut(usize, i64) -> Result<f64, Error>,
    ) -> Result<(i64, f64), Error> {
        let mut exact = Some(self.frames);
        let mut frames = self.frames.as_f64();
        let mut target = self.segment.to;
        for depth in &self.depths {
            let control = observe(depth.source, frame)?;
            if !(0.0..=1.0).contains(&control) {
                return Err(Error::InvalidSignal);
            }
            target += depth.target * control;
            frames += depth.frames.as_f64() * control;
            if control != 0.0 && depth.frames != Time::ZERO {
                exact = if control == 1.0 {
                    exact.and_then(|total| total.checked_add(depth.frames).ok())
                } else {
                    None
                };
            }
        }
        let duration = if let Some(value) = exact {
            value.ceil()
        } else {
            let rounded = frames.max(0.0).ceil();
            if rounded >= i64::MAX as f64 {
                return Err(Error::Overflow);
            }
            rounded as i64
        };
        Ok((duration, target.clamp(0.0, 1.0)))
    }
}

fn prepare_phase(parts: Vec<Stage>, rate: Time) -> Result<Vec<PreparedStage>, Error> {
    let mut total_frames = 0i64;
    let mut prepared = Vec::with_capacity(parts.len());
    for Stage { segment, controls } in parts {
        let seconds = segment
            .duration
            .filter(|&value| value >= Time::ZERO)
            .ok_or(Error::InvalidDefinition(
                "Stage capture requires finite durations",
            ))?;
        if segment.approach.is_some()
            || !(0.0..=1.0).contains(&segment.to)
            || !segment.curve.is_finite()
            || (segment.progress_table.is_some() && segment.curve != 0.0)
        {
            return Err(Error::InvalidDefinition(
                "Invalid captured envelope segment",
            ));
        }
        let frames = seconds.checked_mul(rate)?;
        let (mut minimum, mut maximum) = (frames, frames);
        let (mut low, mut high) = (segment.to, segment.to);
        let mut seen = BTreeSet::new();
        let mut depths = Vec::with_capacity(controls.len());
        for ControlDepth {
            source,
            duration_seconds,
            target,
        } in controls
        {
            if !target.is_finite() || !seen.insert(source) {
                return Err(Error::InvalidDefinition(
                    "Invalid stage capture control depths",
                ));
            }
            let frames = duration_seconds.checked_mul(rate)?;
            minimum = minimum.checked_add(frames.min(Time::ZERO))?;
            maximum = maximum.checked_add(frames.max(Time::ZERO))?;
            low += target.min(0.0);
            high += target.max(0.0);
            depths.push(PreparedDepth {
                source,
                frames,
                target,
            });
        }
        if minimum < Time::ZERO || low < 0.0 || high > 1.0 {
            return Err(Error::InvalidDefinition(
                "Stage capture exceeds duration or level bounds",
            ));
        }
        total_frames = total_frames
            .checked_add(maximum.ceil())
            .ok_or(Error::Overflow)?;
        prepared.push(PreparedStage {
            segment,
            frames,
            depths,
        });
    }
    Ok(prepared)
}
