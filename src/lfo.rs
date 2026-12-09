//! Exact LFO position/command state and floating-point signal observations.

use std::f64::consts::TAU;

use crate::playback::{Position, check_order};
use crate::time::Time;
use crate::{Error, Status};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub enum Shape {
    Sine,
    Square,
    Triangle,
    Parabolic,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub enum Reset {
    Trigger,
    Transport,
    Free,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub enum Clock {
    Seconds,
    Beats,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub enum Driver {
    Elapsed,
    Transport,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub struct LFO {
    pub shape: Shape,
    pub rate: Time,
    pub phase: Time,
    pub duty: Time,
    pub delay: Time,
    pub fade: Time,
    pub center: f64,
    pub depth: f64,
    pub reset: Reset,
    pub clock: Clock,
    pub driver: Driver,
}

impl LFO {
    pub fn new(rate: Time) -> Result<Self, Error> {
        let lfo = Self {
            shape: Shape::Sine,
            rate,
            phase: Time::ZERO,
            duty: Time::new(1, 2)?,
            delay: Time::ZERO,
            fade: Time::ZERO,
            center: 0.0,
            depth: 1.0,
            reset: Reset::Trigger,
            clock: Clock::Seconds,
            driver: Driver::Elapsed,
        };
        lfo.validate()?;
        Ok(lfo)
    }
    pub fn validate(&self) -> Result<(), Error> {
        if self.rate < Time::ZERO
            || self.phase < Time::ZERO
            || self.phase >= Time::ONE
            || self.duty < Time::ZERO
            || self.duty > Time::ONE
            || self.delay < Time::ZERO
            || self.fade < Time::ZERO
            || !self.center.is_finite()
            || !self.depth.is_finite()
            || self.depth < 0.0
            || self.center - self.depth < -1.0
            || self.center + self.depth > 1.0
        {
            return Err(Error::InvalidDefinition(
                "invalid LFO range, phase, rate or activation",
            ));
        }
        if self.driver == Driver::Transport
            && (self.clock != Clock::Beats
                || self.reset != Reset::Transport
                || self.delay != Time::ZERO
                || self.fade != Time::ZERO)
        {
            return Err(Error::InvalidDefinition(
                "transport-position LFO requires beat clock, transport reset and no delay/fade",
            ));
        }
        Ok(())
    }

    pub fn initial(&self, at: Time) -> Result<LFOState, Error> {
        self.validate()?;
        Ok(LFOState {
            ordinal: None,
            position: Position::new(at, self.phase, self.rate),
        })
    }

    pub fn value(&self, state: &LFOState, at: Time) -> Result<Value, Error> {
        self.validate()?;
        let (coordinate, weight) = if self.driver == Driver::Transport {
            (self.phase.checked_add(self.rate.checked_mul(at)?)?, 1.0)
        } else {
            let position = state.position.advanced(at)?;
            let weight = if position.age < self.delay {
                0.0
            } else if self.fade == Time::ZERO {
                1.0
            } else {
                let active = position.age.checked_sub(self.delay)?;
                if active >= self.fade {
                    1.0
                } else {
                    active.as_f64() / self.fade.as_f64()
                }
            };
            (position.coordinate, weight)
        };
        self.signal(coordinate, weight, false)
    }

    /// Next crossing of a normalized marker, strictly after the supplied cursor.
    /// Commands at the cursor preempt obsolete crossings; this query does not mutate state.
    pub fn next_marker(
        &self,
        state: &LFOState,
        marker: Time,
        after: Time,
        limit: Time,
        inclusive: bool,
    ) -> Result<Option<Time>, Error> {
        self.validate()?;
        if self.driver != Driver::Elapsed {
            return Err(Error::Unsupported(
                "transport-position LFO has no elapsed markers",
            ));
        }
        if marker < Time::ZERO || marker >= Time::ONE {
            return Err(Error::InvalidDefinition("LFO marker must be in [0, 1)"));
        }
        if limit < after {
            return Err(Error::TimeReversed);
        }
        let position = &state.position;
        if position.paused || position.rate == Time::ZERO {
            return Ok(None);
        }
        let previous = after.max(position.at);
        if previous > limit {
            return Ok(None);
        }
        let coordinate = position.advanced(previous)?.coordinate;
        let offset = coordinate.checked_sub(marker)?;
        let turn = if position.direction == Direction::Forward {
            offset.floor().checked_add(1)
        } else {
            offset.ceil().checked_sub(1)
        }
        .ok_or(Error::Overflow)?;
        let target = Time::from_integer(turn).checked_add(marker)?;
        let at = previous.checked_add(
            target
                .checked_sub(coordinate)?
                .checked_abs()?
                .checked_div(position.rate)?,
        )?;
        Ok(if at < limit || inclusive && at == limit {
            Some(at)
        } else {
            None
        })
    }

    pub(crate) fn staged_value(&self, position: &Position) -> Result<Value, Error> {
        let weight = if position.age < self.delay {
            0.0
        } else if self.fade == Time::ZERO {
            1.0
        } else {
            let active = position.age.checked_sub(self.delay)?;
            if active >= self.fade {
                1.0
            } else {
                active.as_f64() / self.fade.as_f64()
            }
        };
        self.signal(position.coordinate, weight, true)
    }

    fn signal(&self, coordinate: Time, weight: f64, staged: bool) -> Result<Value, Error> {
        let phase = coordinate.modulo_one();
        let shape = match self.shape {
            Shape::Sine => (TAU * phase.as_f64()).sin(),
            Shape::Parabolic => parabolic(phase.as_f64()),
            Shape::Square => {
                if phase < self.duty {
                    1.0
                } else {
                    -1.0
                }
            }
            Shape::Triangle if phase < self.duty => {
                2.0 * (phase.as_f64() / self.duty.as_f64()) - 1.0
            }
            Shape::Triangle => {
                2.0 * (Time::ONE.checked_sub(phase)?.as_f64()
                    / Time::ONE.checked_sub(self.duty)?.as_f64())
                    - 1.0
            }
        };
        Ok(Value {
            value: self.center + self.depth * shape * if staged { weight } else { 1.0 },
            weight: if staged { 1.0 } else { weight },
            status: Status::Running,
        })
    }

    /// Errors leave state untouched, including overflow while advancing position.
    pub fn command(
        &self,
        state: &mut LFOState,
        at: Time,
        ordinal: u64,
        command: Command,
    ) -> Result<(), Error> {
        self.validate()?;
        if self.driver == Driver::Transport {
            return Err(Error::Unsupported(
                "transport-position LFO does not accept phase commands",
            ));
        }
        check_order(state.position.at, state.ordinal, at, ordinal)?;
        let mut next = state.position.advanced(at)?;
        match command {
            Command::Pause
            | Command::Resume
            | Command::Reverse
            | Command::Seek(_)
            | Command::Shift(_)
            | Command::Rate(_) => next.command(command)?,
            Command::Reset => {
                next.coordinate = self.phase;
                next.age = Time::ZERO;
            }
            Command::NoteOn if self.reset == Reset::Trigger => {
                next.coordinate = self.phase;
                next.age = Time::ZERO;
            }
            Command::Transport if self.reset == Reset::Transport => {
                next.coordinate = self.phase;
                next.age = Time::ZERO;
            }
            Command::NoteOn | Command::NoteOff | Command::Transport => {}
        }
        *state = LFOState {
            position: next,
            ordinal: Some(ordinal),
        };
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
pub enum Direction {
    Forward,
    Reverse,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LFOState {
    pub(crate) ordinal: Option<u64>,
    pub(crate) position: Position,
}

#[cfg(feature = "snapshots")]
pub(crate) mod snapshot {
    use super::*;

    #[derive(serde::Serialize, serde::Deserialize)]
    #[serde(remote = "LFOState", deny_unknown_fields)]
    pub(crate) struct State {
        ordinal: Option<u64>,
        position: Position,
    }

    pub(crate) fn validate(body: &LFO, state: &LFOState) -> Result<(), Error> {
        body.validate()?;
        state.position.validate_snapshot()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Pause,
    Resume,
    Reverse,
    Seek(Time),
    Shift(Time),
    Rate(Time),
    Reset,
    NoteOn,
    NoteOff,
    Transport,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Value {
    pub value: f64,
    pub weight: f64,
    pub status: Status,
}

/// Phase and voice age at the next frame. Save the definition and sample rate
/// alongside this state, and resume with the same effective input stream.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub struct AudioLFOState {
    phase: f64,
    age_frames: u64,
}

/// One voice's audio-rate LFO. The host supplies the effective rate and depth
/// on each frame and owns all event scheduling and voice lifetime.
#[derive(Clone, Debug)]
pub struct AudioLFO {
    state: AudioLFOState,
    initial: AudioLFOState,
    sample_rate: f64,
    shape: Shape,
    duty: f64,
    delay: f64,
    fade: f64,
    center: f64,
    maximum_depth: f64,
}

impl AudioLFO {
    /// Prepare for a fresh voice or restore its saved phase and age.
    /// Use only for elapsed seconds-clock LFOs with no markers or commands.
    pub fn new(
        definition: &LFO,
        sample_rate: u32,
        state: Option<AudioLFOState>,
    ) -> Result<Self, Error> {
        definition.validate()?;
        if definition.clock != Clock::Seconds || definition.driver != Driver::Elapsed {
            return Err(Error::Unsupported("audio LFO requires elapsed seconds"));
        }
        if sample_rate == 0 {
            return Err(Error::InvalidDefinition("sample rate must be positive"));
        }
        let initial = AudioLFOState {
            phase: definition.phase.as_f64().min(1.0_f64.next_down()),
            age_frames: 0,
        };
        let state = state.unwrap_or(initial);
        if !(0.0..1.0).contains(&state.phase) {
            return Err(Error::InvalidDefinition("invalid audio LFO phase"));
        }
        Ok(Self {
            state,
            initial,
            sample_rate: f64::from(sample_rate),
            shape: definition.shape,
            duty: definition.duty.as_f64(),
            delay: definition.delay.as_f64(),
            fade: definition.fade.as_f64(),
            center: definition.center,
            maximum_depth: 1.0 - definition.center.abs(),
        })
    }

    pub fn snapshot(&self) -> AudioLFOState {
        self.state
    }

    /// Reuse this voice from its authored phase and zero age without allocation.
    pub fn reset(&mut self) {
        self.state = self.initial;
    }

    /// Return the current signal and its separate activation weight, then advance
    /// phase and age by one frame. Uses no heap storage. Errors leave state untouched.
    pub fn step(&mut self, rate_hz: f64, depth: f64) -> Result<Value, Error> {
        if !rate_hz.is_finite() || rate_hz < 0.0 {
            return Err(Error::InvalidDefinition(
                "audio LFO rate must be finite and nonnegative",
            ));
        }
        if !(0.0..=self.maximum_depth).contains(&depth) {
            return Err(Error::InvalidDefinition(
                "audio LFO depth exceeds its allowed range",
            ));
        }
        let next_age = self
            .state
            .age_frames
            .checked_add(1)
            .ok_or(Error::Overflow)?;
        let phase = self.state.phase;
        let shape = match self.shape {
            Shape::Sine => (TAU * phase).sin(),
            Shape::Parabolic => parabolic(phase),
            Shape::Square if phase < self.duty => 1.0,
            Shape::Square => -1.0,
            Shape::Triangle if phase < self.duty => 2.0 * (phase / self.duty) - 1.0,
            Shape::Triangle => 2.0 * ((1.0 - phase) / (1.0 - self.duty)) - 1.0,
        };
        let elapsed = self.state.age_frames as f64 / self.sample_rate - self.delay;
        let weight = if elapsed < 0.0 {
            0.0
        } else if self.fade == 0.0 {
            1.0
        } else {
            (elapsed / self.fade).min(1.0)
        };
        self.state = AudioLFOState {
            phase: (phase + (rate_hz % self.sample_rate) / self.sample_rate) % 1.0,
            age_frames: next_age,
        };
        Ok(Value {
            value: self.center + depth * shape,
            weight,
            status: Status::Running,
        })
    }
}

fn parabolic(phase: f64) -> f64 {
    let centered = 2.0 * phase - 1.0;
    -4.0 * centered * (1.0 - centered.abs())
}
