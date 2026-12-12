//! Callback-timed stages with binary32 levels and a clock that advances past rounding stalls.

use super::{Phase, PreparedStage, Stage, prepare_phase};
use crate::lfo::Value;
use crate::time::Time;
use crate::{Error, Status};

const REFRESH_FRAMES: u32 = 16;
const CURVE_KNOTS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControlEvent {
    pub offset: u32,
    pub value: f32,
}

/// One control's ordered events and the value carried in from the prior callback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CallbackControl<'a> {
    initial: f32,
    events: &'a [ControlEvent],
}

impl<'a> CallbackControl<'a> {
    pub fn new(initial: f32, events: &'a [ControlEvent]) -> Result<Self, Error> {
        if !(0.0..=1.0).contains(&initial)
            || events.iter().any(|e| !(0.0..=1.0).contains(&e.value))
            || events.windows(2).any(|p| p[0].offset > p[1].offset)
        {
            return Err(Error::InvalidSignal);
        }
        Ok(Self { initial, events })
    }

    pub fn value(self, offset: u32) -> f32 {
        if offset == 0 && self.events.first().is_none_or(|e| e.offset != 0) {
            return self.initial;
        }
        let next = self.events.partition_point(|e| e.offset < offset);
        let Some(event) = self.events.get(next) else {
            return self.events.last().map_or(self.initial, |e| e.value);
        };
        // Events at an identical offset replace the earlier value.
        let count = self.events[next..].partition_point(|e| e.offset == event.offset);
        self.events[next + count - 1].value
    }
}

/// Read a sorted stream of events without materializing a per-control slice.
/// Equal offsets retain the final submitted value.
pub fn queued_control_value(
    initial: f32,
    offset: u32,
    events: impl IntoIterator<Item = ControlEvent>,
) -> f32 {
    let mut result = initial;
    let mut selected = None;
    for event in events {
        if (offset == 0 && event.offset != 0) || selected.is_some_and(|first| event.offset > first)
        {
            break;
        }
        result = event.value;
        if event.offset >= offset {
            selected = Some(event.offset);
        }
    }
    result
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(
    feature = "snapshots",
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
pub struct CallbackEnvelopeState {
    phase: Phase,
    index: usize,
    elapsed: f64,
    entry: f32,
    value: f32,
    duration: f32,
    target: f32,
    started: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CallbackEnvelope {
    on: Vec<PreparedStage>,
    release: Vec<PreparedStage>,
    period: f32,
    dynamic: bool,
}

impl CallbackEnvelope {
    /// Supply depths in ascending controller-number order. Stage durations
    /// are in seconds. Shapes use either a linear ramp or 128 sampled knots.
    pub fn prepare(
        on: Vec<Stage>,
        release: Vec<Stage>,
        sample_rate: i64,
        dynamic: bool,
    ) -> Result<Self, Error> {
        if sample_rate <= 0
            || on.is_empty()
            || release.last().is_none_or(|last| {
                last.segment.to != 0.0 || last.controls.iter().any(|d| d.target != 0.0)
            })
            || on.iter().chain(&release).any(|stage| {
                stage.segment.curve != 0.0
                    || stage
                        .segment
                        .progress_table
                        .as_ref()
                        .is_some_and(|table| table.points().len() != CURVE_KNOTS)
            })
        {
            return Err(Error::InvalidDefinition("Invalid callback envelope"));
        }
        Ok(Self {
            // A unit rate retains the exact seconds in the validated stages.
            on: prepare_phase(on, Time::ONE)?,
            release: prepare_phase(release, Time::ONE)?,
            period: (1.0 / sample_rate as f64) as f32,
            dynamic,
        })
    }

    pub fn start(&self) -> CallbackEnvelopeState {
        CallbackEnvelopeState {
            phase: Phase::On,
            index: 0,
            elapsed: 0.0,
            entry: 0.0,
            value: 0.0,
            duration: 0.0,
            target: 0.0,
            started: false,
        }
    }

    /// Advance one emitted sample using its offset within the declared callback.
    /// The caller retains the full callback inputs and offset across restore.
    pub fn sample(
        &self,
        state: &mut CallbackEnvelopeState,
        offset: u32,
        release: bool,
        controls: &[CallbackControl<'_>],
    ) -> Result<Value, Error> {
        self.sample_with(state, offset, release, |source, at| {
            Ok(controls.get(source).ok_or(Error::InvalidSignal)?.value(at))
        })
    }

    /// Advance using the host's read-only lookup over the complete callback.
    pub fn sample_with(
        &self,
        state: &mut CallbackEnvelopeState,
        offset: u32,
        release: bool,
        mut observe: impl FnMut(usize, u32) -> Result<f32, Error>,
    ) -> Result<Value, Error> {
        let count = self.parts(state.phase).len();
        if state.index > count
            || (state.index == count && (state.phase != Phase::Release || state.value != 0.0))
            || (!state.started && *state != self.start())
            || !(0.0..=f64::from(f32::MAX)).contains(&state.elapsed)
            || !(0.0..=f32::MAX).contains(&state.duration)
            || [state.entry, state.value, state.target]
                .iter()
                .any(|v| !(0.0..=1.0).contains(v))
        {
            return Err(Error::InvalidDefinition("Invalid callback envelope state"));
        }
        let mut next = *state;
        if release && next.phase == Phase::On {
            next.phase = Phase::Release;
            next.index = 0;
            self.enter(&mut next, &mut observe)?;
        } else if !next.started {
            next.started = true;
            // Prior refreshes in the onset callback observed controls while the
            // stage was waiting to emit. Only their final values are needed.
            let refresh = if self.dynamic {
                offset - offset % REFRESH_FRAMES
            } else {
                0
            };
            self.capture(&mut next, refresh, &mut observe)?;
        } else if self.dynamic && offset % REFRESH_FRAMES == 0 {
            self.capture(&mut next, offset, &mut observe)?;
        }
        let stages = self.parts(next.phase);
        while let Some(stage) = stages.get(next.index) {
            let sustained = next.phase == Phase::On && next.index + 1 == stages.len();
            if sustained || next.elapsed < f64::from(next.duration) {
                // Keep binary32 rounding until it can no longer advance the clock.
                let rounded = next.elapsed as f32;
                let elapsed = rounded + self.period;
                next.elapsed = if elapsed == rounded {
                    (next.elapsed + f64::from(self.period)).max(next.elapsed.next_up())
                } else {
                    f64::from(elapsed)
                };
                let progress = next.elapsed as f32 * (1.0 / next.duration);
                let shaped = curve_progress(stage, progress);
                next.value = next.entry + shaped * (next.target - next.entry);
                *state = next;
                return Ok(Value {
                    value: f64::from(next.value),
                    weight: 1.0,
                    status: if sustained && next.elapsed >= f64::from(next.duration) {
                        Status::Held
                    } else {
                        Status::Running
                    },
                });
            }
            if next.duration == 0.0 {
                next.value = next.target;
            }
            next.index += 1;
            self.enter(&mut next, &mut observe)?;
        }
        next.value = 0.0;
        *state = next;
        Ok(Value {
            value: 0.0,
            weight: 1.0,
            status: Status::Complete,
        })
    }

    fn parts(&self, phase: Phase) -> &[PreparedStage] {
        match phase {
            Phase::On => &self.on,
            Phase::Release => &self.release,
        }
    }

    fn enter(
        &self,
        state: &mut CallbackEnvelopeState,
        observe: &mut impl FnMut(usize, u32) -> Result<f32, Error>,
    ) -> Result<(), Error> {
        state.elapsed = 0.0;
        state.entry = state.value;
        state.started = true;
        self.capture(state, 0, observe)
    }

    fn capture(
        &self,
        state: &mut CallbackEnvelopeState,
        offset: u32,
        observe: &mut impl FnMut(usize, u32) -> Result<f32, Error>,
    ) -> Result<(), Error> {
        if let Some(stage) = self.parts(state.phase).get(state.index) {
            let mut duration = stage.duration.as_f64() as f32;
            let mut target = stage.segment.to as f32;
            for depth in &stage.depths {
                let value = observe(depth.source, offset)?;
                if !(0.0..=1.0).contains(&value) {
                    return Err(Error::InvalidSignal);
                }
                duration += value * depth.duration.as_f64() as f32;
                target += value * depth.target as f32;
            }
            state.duration = duration.max(0.0);
            state.target = target.clamp(0.0, 1.0);
        }
        Ok(())
    }
}

fn curve_progress(stage: &PreparedStage, progress: f32) -> f32 {
    let last = CURVE_KNOTS - 1;
    let position = (progress * last as f32).clamp(0.0, last as f32);
    let left = position as usize;
    let right = (left + 1).min(last);
    let point = |index| match &stage.segment.progress_table {
        Some(table) => table.points()[index] as f32,
        None if index == last => 1.0,
        None => index as f32 * (1.0 / last as f32),
    };
    let left_value = point(left);
    left_value + (position - left as f32) * (point(right) - left_value)
}
