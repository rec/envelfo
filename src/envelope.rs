//! Normalized envelope definitions and exact attack/release playback.

use std::sync::Arc;

use crate::approach::{
    ExponentialApproach, resolve_segments, resolve_segments_into,
    resolve_segments_with_override_into, resolved_capacity,
};
use crate::lfo::{Command, Direction, Value};
use crate::playback::{Position, check_order};
use crate::time::Time;
use crate::{Error, Status};

/// Immutable, evenly spaced knots for normalized finite-segment progress.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize))]
#[cfg_attr(feature = "snapshots", serde(transparent))]
pub struct ProgressTable(Arc<[f64]>);

impl ProgressTable {
    const MAX_POINTS: usize = 128;

    pub(crate) fn points(&self) -> &[f64] {
        &self.0
    }

    pub fn new(points: &[f64]) -> Result<Self, Error> {
        if !(2..=Self::MAX_POINTS).contains(&points.len())
            || points.first() != Some(&0.0)
            || points.last() != Some(&1.0)
            || points.iter().any(|point| !(0.0..=1.0).contains(point))
            || points.windows(2).any(|pair| pair[0] > pair[1])
        {
            return Err(Error::InvalidDefinition(
                "invalid sampled envelope progress",
            ));
        }
        Ok(Self(Arc::from(points)))
    }

    fn interpolate(&self, progress: f64) -> f64 {
        let last = self.0.len() - 1;
        let position = progress * last as f64;
        let index = (position as usize).min(last - 1);
        let start = self.0[index];
        start + (self.0[index + 1] - start) * (position - index as f64)
    }
}

#[cfg(feature = "snapshots")]
impl<'de> serde::Deserialize<'de> for ProgressTable {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct TableVisitor;

        impl<'de> serde::de::Visitor<'de> for TableVisitor {
            type Value = ProgressTable;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(
                    formatter,
                    "2 to {} normalized progress knots",
                    ProgressTable::MAX_POINTS
                )
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error> {
                let mut points = [0.0; ProgressTable::MAX_POINTS];
                let mut count = 0;
                while let Some(value) = seq.next_element()? {
                    let slot = points
                        .get_mut(count)
                        .ok_or_else(|| serde::de::Error::invalid_length(count + 1, &self))?;
                    *slot = value;
                    count += 1;
                }
                ProgressTable::new(&points[..count]).map_err(serde::de::Error::custom)
            }
        }

        deserializer.deserialize_seq(TableVisitor)
    }
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub struct Segment {
    /// None holds the incoming value until Advance; to and curve are unused.
    pub duration: Option<Time>,
    pub to: f64,
    pub curve: f64,
    /// Sampled progress for a finite segment with a zero exponential curve.
    #[cfg_attr(
        feature = "snapshots",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub progress_table: Option<ProgressTable>,
    /// A captured stage; fixed fields must be zero-duration, terminal level, linear.
    #[cfg_attr(
        feature = "snapshots",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub approach: Option<ExponentialApproach>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub struct Marker {
    pub name: String,
    pub position: Time,
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub enum Initial {
    Value(f64),
    Current,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub enum Playback {
    Once,
    Loop,
    PingPong,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub enum Retrigger {
    Current,
    Initial,
    Ignore,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub enum Start {
    Activation,
    Event,
}

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "snapshots", serde(deny_unknown_fields))]
pub struct Envelope {
    pub initial: Initial,
    pub segments: Vec<Segment>,
    pub release: Vec<Segment>,
    pub bipolar: bool,
    pub hold: bool,
    pub retrigger: Retrigger,
    pub start: Start,
    pub playback: Playback,
    pub markers: Vec<Marker>,
    /// Normalized positions resolved from named markers by the host.
    pub loop_bounds: Option<(Time, Time)>,
    pub repeat_count: Option<u64>,
}

impl Envelope {
    pub fn new(initial: f64, segments: Vec<Segment>) -> Result<Self, Error> {
        let envelope = Self {
            initial: Initial::Value(initial),
            segments,
            release: vec![],
            bipolar: false,
            hold: true,
            retrigger: Retrigger::Current,
            start: Start::Activation,
            playback: Playback::Once,
            markers: vec![],
            loop_bounds: None,
            repeat_count: None,
        };
        envelope.validate()?;
        Ok(envelope)
    }

    pub fn validate(&self) -> Result<(), Error> {
        let valid_level =
            |v: f64| v.is_finite() && v <= 1.0 && v >= if self.bipolar { -1.0 } else { 0.0 };
        if self.segments.is_empty()
            || matches!(self.initial, Initial::Value(v) if !valid_level(v))
            || self.segments.iter().chain(&self.release).any(|s| {
                s.duration.is_some_and(|d| d < Time::ZERO)
                    || !valid_level(s.to)
                    || !s.curve.is_finite()
                    || s.duration.is_none() && s.curve != 0.0
                    || s.progress_table.is_some()
                        && (s.duration.is_none() || s.curve != 0.0 || s.approach.is_some())
            })
        {
            return Err(Error::InvalidDefinition(
                "invalid Envelope levels or segments",
            ));
        }
        validate_markers(&self.markers, true)?;
        if self.captured() {
            if self.indefinite() || !self.markers.is_empty() || self.playback != Playback::Once {
                return Err(Error::InvalidDefinition(
                    "captured envelopes require one-shot playback",
                ));
            }
            for segment in self.segments.iter().chain(&self.release) {
                if let Some(approach) = &segment.approach {
                    approach.validate()?;
                    if segment.duration != Some(Time::ZERO)
                        || segment.to != approach.transition_to
                        || segment.curve != 0.0
                        || [
                            approach.asymptote,
                            approach.threshold,
                            approach.transition_to,
                        ]
                        .iter()
                        .any(|v| !valid_level(*v))
                    {
                        return Err(Error::InvalidDefinition(
                            "invalid captured envelope segment",
                        ));
                    }
                }
            }
        }
        if self.indefinite() && (!self.markers.is_empty() || self.playback != Playback::Once) {
            return Err(Error::InvalidDefinition(
                "indefinite Envelope cannot use markers or repeated playback",
            ));
        }
        if self.repeat_count == Some(0)
            || (self.playback == Playback::Once
                && (self.repeat_count.is_some() || self.loop_bounds.is_some()))
        {
            return Err(Error::InvalidDefinition(
                "repeat count and bounds require repeated playback",
            ));
        }
        if self.loop_bounds.is_some_and(|(start, end)| {
            start < Time::ZERO
                || start >= end
                || end > Time::ONE
                || !self.markers.iter().any(|m| m.position == start)
                || !self.markers.iter().any(|m| m.position == end)
                || self.markers.iter().any(|m| m.position > end)
        }) {
            return Err(Error::InvalidDefinition(
                "invalid named Envelope loop bounds",
            ));
        }
        duration(&self.segments)?;
        duration(&self.release)?;
        Ok(())
    }

    pub fn initial(&self, at: Time) -> Result<EnvelopeState, Error> {
        self.validate()?;
        let Initial::Value(value) = self.initial else {
            return Err(Error::InvalidDefinition(
                "current initial level requires a Stage entry",
            ));
        };
        let resolved_segments = if self.captured() {
            Some(resolve_segments(&self.segments, value)?)
        } else {
            None
        };
        let rate = if self.indefinite() {
            Time::ONE
        } else {
            rate(resolved_segments.as_deref().unwrap_or(&self.segments))?
        };
        Ok(EnvelopeState {
            definition: Some(Arc::new(self.clone())),
            position: Position::new(
                at,
                if rate == Time::ZERO {
                    Time::ONE
                } else {
                    Time::ZERO
                },
                rate,
            ),
            ordinal: None,
            phase: if !self.release.is_empty() || self.start == Start::Event {
                Phase::Idle
            } else {
                Phase::On
            },
            start_value: value,
            traversals: 0,
            complete_coordinate: None,
            segment_index: 0,
            resolved_segments,
            release_time_constant: None,
        })
    }

    pub fn value(&self, state: &EnvelopeState, at: Time) -> Result<Value, Error> {
        state.check_definition(self)?;
        if state.phase == Phase::Idle {
            return Ok(Value {
                value: state.start_value,
                weight: 1.0,
                status: Status::Idle,
            });
        }
        let segments = if let Some(parts) = &state.resolved_segments {
            parts
        } else if state.phase == Phase::Release {
            &self.release
        } else {
            &self.segments
        };
        let position = state.position.advanced(at)?;
        if self.indefinite() {
            let (value, mut status, _) = segment_value(
                state.start_value,
                &segments[state.segment_index..],
                position.coordinate.max(Time::ZERO),
            )?;
            if status == Status::Complete
                && state.phase == Phase::On
                && self.hold
                && !self.release.is_empty()
            {
                status = Status::Held;
            }
            return Ok(Value {
                value,
                weight: 1.0,
                status,
            });
        }
        let complete = if state.phase == Phase::On {
            state.complete_coordinate.or(self.completion(state, at)?.1)
        } else {
            None
        };
        let total = duration(segments)?;
        let coordinate = if let Some(boundary) = complete {
            boundary
        } else if total == Time::ZERO {
            Time::ONE
        } else {
            self.coordinate(position.coordinate, state.phase == Phase::Release)?
        };
        let status = if complete.is_some() {
            Status::Complete
        } else if state.phase == Phase::On && self.playback != Playback::Once
            || coordinate < Time::ONE
        {
            Status::Running
        } else if state.phase == Phase::On && self.hold && !self.release.is_empty() {
            Status::Held
        } else {
            Status::Complete
        };
        Ok(Value {
            value: curve_at(state.start_value, segments, coordinate.checked_mul(total)?)?,
            weight: 1.0,
            status,
        })
    }

    /// Prepare transactional scratch outside a real-time command path.
    pub fn prepare_commands(
        &self,
        state: &mut EnvelopeState,
    ) -> Result<EnvelopeCommandStorage, Error> {
        state.check_definition(self)?;
        if self.captured() {
            let capacity =
                resolved_capacity(&self.segments)?.max(resolved_capacity(&self.release)?);
            let parts = state
                .resolved_segments
                .as_mut()
                .ok_or(Error::InvalidDefinition(
                    "captured Envelope requires resolved state",
                ))?;
            // Deserialization gives each resolved table a separate allocation.
            // Keep the authored table alive across both command buffers.
            let authored = if state.phase == Phase::Release {
                &self.release
            } else {
                &self.segments
            };
            for (resolved, table) in parts
                .iter_mut()
                .filter_map(|s| s.progress_table.as_mut())
                .zip(authored.iter().filter_map(|s| s.progress_table.as_ref()))
            {
                resolved.clone_from(table);
            }
            if parts.capacity() < capacity {
                parts.reserve(capacity - parts.len());
            }
        }
        Ok(EnvelopeCommandStorage {
            next: state.clone(),
        })
    }

    /// Owning convenience path; prepared hosts use command_with_storage.
    pub fn command(
        &self,
        state: &mut EnvelopeState,
        at: Time,
        ordinal: u64,
        command: EnvelopeCommand,
    ) -> Result<(), Error> {
        let mut storage = self.prepare_commands(state)?;
        self.command_with_storage(state, &mut storage, at, ordinal, command)
    }

    /// Resolve a choke release from the observed level, using prepared command
    /// buffers. Repeated chokes can shorten only the running exponential.
    pub fn choke_release_with_storage(
        &self,
        state: &mut EnvelopeState,
        storage: &mut EnvelopeCommandStorage,
        at: Time,
        ordinal: u64,
        time_constant_seconds: f64,
    ) -> Result<(), Error> {
        if self
            .release
            .first()
            .is_none_or(|part| part.approach.is_none())
        {
            return Err(Error::Unsupported(
                "choke release requires a first captured exponential release segment",
            ));
        }
        if !time_constant_seconds.is_finite() || time_constant_seconds < 0.0 {
            return Err(Error::InvalidDefinition(
                "invalid choke release time constant",
            ));
        }
        self.check_command_capacity(state, storage)?;
        check_order(state.position.at, state.ordinal, at, ordinal)?;
        let previous_end = if state.phase == Phase::Release {
            self.complete_at(state)?
        } else {
            None
        };
        if previous_end.is_some_and(|end| at >= end) {
            return Ok(());
        }
        let position = state.position.advanced(at)?;
        let can_shorten = if previous_end.is_some() {
            let parts = state.resolved_segments.as_ref().unwrap();
            let first = &parts[0];
            first.curve != 0.0
                && position
                    .coordinate
                    .max(Time::ZERO)
                    .checked_mul(duration(parts)?)?
                    < first.duration.unwrap()
        } else {
            false
        };
        if state.phase == Phase::On || can_shorten {
            let observed = self.value(state, at)?;
            if observed.status != Status::Complete {
                let next = &mut storage.next;
                next.clone_from(state);
                let parts = next.resolved_segments.as_mut().unwrap();
                resolve_segments_with_override_into(
                    &self.release,
                    observed.value,
                    parts,
                    Some(time_constant_seconds),
                )?;
                let total = duration(parts)?;
                if previous_end
                    .map(|end| end.checked_sub(at))
                    .transpose()?
                    .is_none_or(|remaining| total < remaining)
                {
                    next.position = Position::new(at, Time::ZERO, rate(parts)?);
                    next.ordinal = Some(ordinal);
                    next.phase = Phase::Release;
                    next.start_value = observed.value;
                    next.segment_index = 0;
                    next.release_time_constant = Some(time_constant_seconds);
                    state.clone_from(next);
                    return Ok(());
                }
            }
        }
        state.position = position;
        state.ordinal = Some(ordinal);
        Ok(())
    }

    /// Transactional commands with no heap operations after preparation.
    pub fn command_with_storage(
        &self,
        state: &mut EnvelopeState,
        storage: &mut EnvelopeCommandStorage,
        at: Time,
        ordinal: u64,
        command: EnvelopeCommand,
    ) -> Result<(), Error> {
        self.check_command_capacity(state, storage)?;
        check_order(state.position.at, state.ordinal, at, ordinal)?;
        let observed = self.value(state, at)?;
        let next = &mut storage.next;
        next.clone_from(state);
        if state.phase == Phase::On && next.complete_coordinate.is_none() {
            let (crossed, complete) = self.completion(state, at)?;
            next.traversals = next
                .traversals
                .checked_add(crossed)
                .ok_or(Error::Overflow)?;
            next.complete_coordinate = complete;
        }
        next.position = state.position.advanced(at)?;
        match command {
            EnvelopeCommand::Start | EnvelopeCommand::Playback(Command::NoteOn)
                if command == EnvelopeCommand::Start || self.start == Start::Activation =>
            {
                if !matches!(observed.status, Status::Running | Status::Held)
                    || self.retrigger != Retrigger::Ignore
                {
                    next.phase = Phase::On;
                    next.release_time_constant = None;
                    next.start_value = if self.retrigger == Retrigger::Current {
                        observed.value
                    } else {
                        match self.initial {
                            Initial::Value(v) => v,
                            Initial::Current => {
                                return Err(Error::InvalidDefinition(
                                    "current initial requires Stage entry",
                                ));
                            }
                        }
                    };
                    next.traversals = 0;
                    next.complete_coordinate = None;
                    next.segment_index = 0;
                    next.position.coordinate = Time::ZERO;
                    next.position.age = Time::ZERO;
                    if self.captured() {
                        resolve_segments_into(
                            &self.segments,
                            next.start_value,
                            next.resolved_segments.as_mut().unwrap(),
                        )?;
                    }
                    next.position.rate = if self.indefinite() {
                        Time::ONE
                    } else {
                        rate(next.resolved_segments.as_deref().unwrap_or(&self.segments))?
                    };
                }
            }
            EnvelopeCommand::Playback(Command::NoteOff) => {
                if !self.release.is_empty()
                    && next.phase == Phase::On
                    && observed.status != Status::Complete
                {
                    next.phase = Phase::Release;
                    next.release_time_constant = None;
                    next.start_value = observed.value;
                    next.segment_index = 0;
                    next.position.coordinate = Time::ZERO;
                    next.position.age = Time::ZERO;
                    if self.captured() {
                        resolve_segments_into(
                            &self.release,
                            next.start_value,
                            next.resolved_segments.as_mut().unwrap(),
                        )?;
                    }
                    next.position.rate = if self.indefinite() {
                        Time::ONE
                    } else {
                        rate(next.resolved_segments.as_deref().unwrap_or(&self.release))?
                    };
                }
            }
            EnvelopeCommand::Playback(Command::NoteOn) => {}
            EnvelopeCommand::Advance => {
                if next.phase == Phase::Idle || !self.indefinite() {
                    return Err(Error::Unsupported(
                        "advance requires an active indefinite segment",
                    ));
                }
                let parts = if next.phase == Phase::Release {
                    &self.release
                } else {
                    &self.segments
                };
                let (index, value) = advance_segment(
                    next.start_value,
                    &parts[next.segment_index..],
                    next.position.coordinate,
                )?;
                next.segment_index += index;
                next.start_value = value;
                next.position.coordinate = Time::ZERO;
            }
            EnvelopeCommand::Playback(
                c @ (Command::Pause
                | Command::Resume
                | Command::Reverse
                | Command::Seek(_)
                | Command::Shift(_)),
            ) => {
                if self.indefinite() && matches!(c, Command::Seek(_) | Command::Shift(_)) {
                    return Err(Error::Unsupported(
                        "indefinite Envelope cannot use normalized positions",
                    ));
                }
                next.position.command(c)?;
                if matches!(c, Command::Shift(_))
                    && (next.phase == Phase::Release || self.playback == Playback::Once)
                {
                    next.position.coordinate =
                        next.position.coordinate.clamp(Time::ZERO, Time::ONE);
                }
            }
            _ => return Err(Error::Unsupported("unsupported Envelope command")),
        }
        next.ordinal = Some(ordinal);
        state.clone_from(next);
        Ok(())
    }

    fn check_command_capacity(
        &self,
        state: &EnvelopeState,
        storage: &EnvelopeCommandStorage,
    ) -> Result<(), Error> {
        if self.captured() {
            let capacity =
                resolved_capacity(&self.segments)?.max(resolved_capacity(&self.release)?);
            if [
                state.resolved_segments.as_ref(),
                storage.next.resolved_segments.as_ref(),
            ]
            .iter()
            .any(|p| p.is_none_or(|p| p.capacity() < capacity))
            {
                return Err(Error::Capacity);
            }
        }
        state.check_definition(self)?;
        storage.next.check_definition(self)
    }

    pub(crate) fn bounds(&self) -> (Time, Time) {
        self.loop_bounds.unwrap_or((Time::ZERO, Time::ONE))
    }

    pub fn indefinite(&self) -> bool {
        self.segments
            .iter()
            .chain(&self.release)
            .any(|s| s.duration.is_none())
    }

    pub fn captured(&self) -> bool {
        self.segments
            .iter()
            .chain(&self.release)
            .any(|s| s.approach.is_some())
    }

    /// Release completion in the owning clock; None while a wait or pause prevents it.
    pub fn complete_at(&self, state: &EnvelopeState) -> Result<Option<Time>, Error> {
        state.check_definition(self)?;
        if state.phase != Phase::Release {
            return Ok(None);
        }
        let parts =
            &state.resolved_segments.as_deref().unwrap_or(&self.release)[state.segment_index..];
        if parts.iter().any(|s| s.duration.is_none()) {
            return Ok(None);
        }
        let total = duration(parts)?;
        let position = &state.position;
        let target = if self.indefinite() { total } else { Time::ONE };
        if total == Time::ZERO || position.coordinate >= target {
            return Ok(Some(position.at));
        }
        if position.paused
            || position.direction == Direction::Reverse
            || position.rate == Time::ZERO
        {
            return Ok(None);
        }
        Ok(Some(
            position.at.checked_add(
                target
                    .checked_sub(position.coordinate)?
                    .checked_div(position.rate)?,
            )?,
        ))
    }

    pub(crate) fn coordinate(&self, raw: Time, release: bool) -> Result<Time, Error> {
        if release || self.playback == Playback::Once {
            return Ok(raw.clamp(Time::ZERO, Time::ONE));
        }
        let (start, end) = self.bounds();
        let width = end.checked_sub(start)?;
        let named = start != Time::ZERO || end != Time::ONE;
        if named && raw < end {
            return Ok(raw.max(Time::ZERO));
        }
        let raw = if named { raw.checked_sub(end)? } else { raw };
        if self.playback == Playback::Loop {
            return start.checked_add(raw.checked_mod(width)?);
        }
        let phase = raw.checked_mod(width.checked_mul(Time::from_integer(2))?)?;
        if phase <= width {
            if named {
                end.checked_sub(phase)
            } else {
                start.checked_add(phase)
            }
        } else if named {
            start.checked_add(phase.checked_sub(width)?)
        } else {
            end.checked_sub(phase.checked_sub(width)?)
        }
    }

    pub(crate) fn boundary_coordinate(
        &self,
        raw: Time,
        direction: Direction,
    ) -> Result<Time, Error> {
        if self.playback == Playback::Loop {
            let (start, end) = self.bounds();
            Ok(if direction == Direction::Forward {
                end
            } else {
                start
            })
        } else {
            self.coordinate(raw, false)
        }
    }

    fn completion(&self, state: &EnvelopeState, at: Time) -> Result<(u64, Option<Time>), Error> {
        let Some(count) = self.repeat_count else {
            return Ok((0, None));
        };
        if state.complete_coordinate.is_some() {
            return Ok((0, state.complete_coordinate));
        }
        let target = state.position.advanced(at)?.coordinate;
        let coordinate = state.position.coordinate;
        if target == coordinate {
            return Ok((0, None));
        }
        let remaining = count - state.traversals;
        let (start, end) = self.bounds();
        let width = end.checked_sub(start)?;
        let named = self.loop_bounds.is_some();
        let forward = state.position.direction == Direction::Forward;
        let index = if named {
            let offset = coordinate.checked_sub(end)?.checked_div(width)?;
            if forward {
                offset.floor().checked_add(1).ok_or(Error::Overflow)?.max(0)
            } else {
                offset.ceil().checked_sub(1).ok_or(Error::Overflow)?
            }
        } else if forward {
            coordinate.floor().checked_add(1).ok_or(Error::Overflow)?
        } else {
            coordinate.ceil().checked_sub(1).ok_or(Error::Overflow)?
        };
        let first = if named {
            end.checked_add(width.checked_mul(Time::from_integer(index))?)?
        } else {
            Time::from_integer(index)
        };
        if !forward && named && first < end {
            return Ok((0, None));
        }
        let distance = if forward {
            target.checked_sub(first)?
        } else {
            first.checked_sub(target)?
        };
        let crossed = distance
            .checked_div(width)?
            .floor()
            .checked_add(1)
            .ok_or(Error::Overflow)?
            .max(0) as u64;
        if crossed < remaining {
            return Ok((crossed, None));
        }
        let offset = width.checked_mul(Time::from_integer(
            i64::try_from(remaining - 1).map_err(|_| Error::Overflow)?,
        ))?;
        let boundary = if forward {
            first.checked_add(offset)?
        } else {
            first.checked_sub(offset)?
        };
        Ok((
            remaining,
            Some(self.boundary_coordinate(boundary, state.position.direction)?),
        ))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnvelopeCommand {
    Start,
    Advance,
    Playback(Command),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "snapshots", derive(serde::Serialize, serde::Deserialize))]
pub enum Phase {
    Idle,
    On,
    Release,
}

#[derive(Clone, Debug)]
pub struct EnvelopeCommandStorage {
    next: EnvelopeState,
}

#[derive(Debug, PartialEq)]
pub struct EnvelopeState {
    pub(crate) definition: Option<Arc<Envelope>>,
    position: Position,
    pub(crate) ordinal: Option<u64>,
    phase: Phase,
    start_value: f64,
    traversals: u64,
    complete_coordinate: Option<Time>,
    segment_index: usize,
    resolved_segments: Option<Vec<Segment>>,
    release_time_constant: Option<f64>,
}

impl Clone for EnvelopeState {
    fn clone(&self) -> Self {
        Self {
            definition: self.definition.clone(),
            position: self.position.clone(),
            ordinal: self.ordinal,
            phase: self.phase,
            start_value: self.start_value,
            traversals: self.traversals,
            complete_coordinate: self.complete_coordinate,
            segment_index: self.segment_index,
            release_time_constant: self.release_time_constant,
            resolved_segments: self.resolved_segments.as_ref().map(|parts| {
                let mut result = Vec::with_capacity(parts.capacity());
                result.extend_from_slice(parts);
                result
            }),
        }
    }

    fn clone_from(&mut self, source: &Self) {
        self.definition.clone_from(&source.definition);
        self.position.clone_from(&source.position);
        self.ordinal = source.ordinal;
        self.phase = source.phase;
        self.start_value = source.start_value;
        self.traversals = source.traversals;
        self.complete_coordinate = source.complete_coordinate;
        self.segment_index = source.segment_index;
        self.release_time_constant = source.release_time_constant;
        match (&mut self.resolved_segments, &source.resolved_segments) {
            (Some(target), Some(parts)) => target.clone_from(parts),
            (target, parts) => target.clone_from(parts),
        }
    }
}

impl EnvelopeState {
    fn check_definition(&self, body: &Envelope) -> Result<(), Error> {
        if self.definition.as_deref() != Some(body) {
            return Err(Error::InvalidDefinition(
                "state belongs to another Envelope definition",
            ));
        }
        Ok(())
    }
    pub(crate) fn reset_from(&mut self, initial: &Self, at: Time) {
        self.clone_from(initial);
        self.position.at = at;
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }
}

#[cfg(feature = "snapshots")]
pub(crate) mod snapshot {
    use super::*;

    #[derive(serde::Serialize, serde::Deserialize)]
    #[serde(remote = "EnvelopeState", deny_unknown_fields)]
    pub(crate) struct State {
        #[serde(skip)]
        definition: Option<Arc<Envelope>>,
        position: Position,
        ordinal: Option<u64>,
        phase: Phase,
        start_value: f64,
        traversals: u64,
        complete_coordinate: Option<Time>,
        segment_index: usize,
        resolved_segments: Option<Vec<Segment>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        release_time_constant: Option<f64>,
    }

    pub(crate) fn validate(body: &Envelope, state: &EnvelopeState) -> Result<(), Error> {
        state.check_definition(body)?;
        body.validate()?;
        state.position.validate_snapshot()?;
        let parts = if state.phase == Phase::Release {
            &body.release
        } else {
            &body.segments
        };
        let expected = if let Some(seconds) = state.release_time_constant {
            if state.phase != Phase::Release
                || parts.first().is_none_or(|part| part.approach.is_none())
            {
                return Err(Error::InvalidDefinition(
                    "invalid captured release override",
                ));
            }
            let mut resolved = Vec::with_capacity(resolved_capacity(parts)?);
            resolve_segments_with_override_into(
                parts,
                state.start_value,
                &mut resolved,
                Some(seconds),
            )?;
            Some(resolved)
        } else if body.captured() {
            Some(resolve_segments(parts, state.start_value)?)
        } else {
            None
        };
        if expected != state.resolved_segments {
            return Err(Error::InvalidDefinition(
                "invalid captured continuation segments",
            ));
        }
        if body.initial == Initial::Current
            || !state.start_value.is_finite()
            || state.start_value < if body.bipolar { -1.0 } else { 0.0 }
            || state.start_value > 1.0
            || state.segment_index > parts.len()
            || (!body.indefinite() && state.segment_index != 0)
            || (state.phase == Phase::Release && body.release.is_empty())
            || body.repeat_count.is_some_and(|n| state.traversals > n)
            || (body.repeat_count.is_none() && state.traversals != 0)
            || state.complete_coordinate.is_some()
                != body.repeat_count.is_some_and(|n| state.traversals == n)
            || state
                .complete_coordinate
                .is_some_and(|p| p < Time::ZERO || p > Time::ONE)
        {
            return Err(Error::InvalidDefinition("invalid Envelope snapshot state"));
        }
        Ok(())
    }
}

pub(crate) fn validate_markers(markers: &[Marker], include_end: bool) -> Result<(), Error> {
    for (index, marker) in markers.iter().enumerate() {
        if marker.name.is_empty()
            || marker.position < Time::ZERO
            || marker.position > Time::ONE
            || (!include_end && marker.position == Time::ONE)
            || markers[..index].iter().any(|m| m.name == marker.name)
        {
            return Err(Error::InvalidDefinition("invalid or duplicate marker"));
        }
    }
    Ok(())
}

pub(crate) fn duration(segments: &[Segment]) -> Result<Time, Error> {
    segments.iter().try_fold(Time::ZERO, |t, s| {
        t.checked_add(s.duration.unwrap_or(Time::ZERO))
    })
}

pub(crate) fn rate(segments: &[Segment]) -> Result<Time, Error> {
    if segments.iter().any(|s| s.duration.is_none()) {
        return Ok(Time::ONE);
    }
    let total = duration(segments)?;
    if total == Time::ZERO {
        Ok(Time::ZERO)
    } else {
        Time::ONE.checked_div(total)
    }
}

pub(crate) fn curve_at(initial: f64, segments: &[Segment], mut at: Time) -> Result<f64, Error> {
    let mut value = initial;
    for segment in segments {
        let Some(duration) = segment.duration else {
            return Ok(value);
        };
        if at < duration {
            let progress = segment_progress(segment, at.checked_div(duration)?.as_f64());
            return Ok(value + (segment.to - value) * progress);
        }
        at = at.checked_sub(duration)?;
        value = segment.to;
    }
    Ok(value)
}

pub(crate) fn segment_progress(segment: &Segment, progress: f64) -> f64 {
    let curve = segment.curve;
    if progress == 0.0 || progress == 1.0 {
        progress
    } else if let Some(table) = &segment.progress_table {
        table.interpolate(progress)
    } else if curve == 0.0 {
        progress
    } else if curve > 0.0 {
        (curve * (progress - 1.0)).exp() * (-curve * progress).exp_m1() / (-curve).exp_m1()
    } else {
        (curve * progress).exp_m1() / curve.exp_m1()
    }
}

pub(crate) fn segment_value(
    initial: f64,
    segments: &[Segment],
    mut at: Time,
) -> Result<(f64, Status, usize), Error> {
    let mut value = initial;
    at = at.max(Time::ZERO);
    for (index, segment) in segments.iter().enumerate() {
        let Some(duration) = segment.duration else {
            return Ok((value, Status::Held, index));
        };
        if at < duration {
            return Ok((
                curve_at(value, std::slice::from_ref(segment), at)?,
                Status::Running,
                index,
            ));
        }
        at = at.checked_sub(duration)?;
        value = segment.to;
    }
    Ok((value, Status::Complete, segments.len()))
}

pub(crate) fn advance_segment(
    initial: f64,
    segments: &[Segment],
    at: Time,
) -> Result<(usize, f64), Error> {
    let (value, status, index) = segment_value(initial, segments, at)?;
    if status != Status::Held {
        return Err(Error::Unsupported(
            "advance requires an active indefinite segment",
        ));
    }
    Ok((index + 1, value))
}
