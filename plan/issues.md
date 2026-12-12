# enveLFO review

Static review of `396aa35` on 2026-12-12, including upstream through `1395d15`.
The cases below describe how to reproduce or test each finding. They were
traced in source. No runtime tests or hardware qualification were run.

## High priority

### 1. Long callback releases can run forever

[Rust](../src/stage_capture/callback.rs#L184) and [Python](../envelfo/callback_envelope.py#L144)
add one sample period to binary32 elapsed seconds. At 48 kHz, the increment
is about 20.83 microseconds. At 512 seconds the next representable value is
61.04 microseconds away. Each addition rounds back to 512. A 600-second
release can stay running indefinitely and prevent voice retirement. At
192 kHz the same problem starts at 128 seconds.

Preserve the required short-span rounding and define how longer spans make
progress. Test both languages by restoring just before the precision limit,
then checking eventual completion. Reject unsupported durations at preparation
if exact callback compatibility requires that limit.

### 2. A host clock error can trap the Rust Patch scheduler in its loop

[Patch::run](../src/patch.rs#L1194) converts the next local Stage boundary to
host time and converts back for delivery. If a host rounds the inverse down,
the second conversion can fall short of the boundary. For example, map local
time directly from seconds but return host time 0 for a local event at 1/2.
Advancing from 0 to 1 repeatedly selects 0, emits nothing and spends none of
the 4,096-event budget. This requires a host violating the inverse contract.

Reject an iteration that selects a boundary without consuming any work.
Exercise both owning and prepared calls with that clock and verify rollback.
Also replace the [final debug assertion](../src/patch.rs#L1360) with a runtime
error so an inconsistent clock cannot silently discard events in release builds.

### 3. Rust Stage and Envelope methods can panic on mismatched state

[Stages::stage_name](../src/stages.rs#L258), [value](../src/stages.rs#L274)
and [candidate](../src/stages.rs#L631) index a supplied state's stage directly.
Initialize a two-stage definition at its second stage, then pass the state to
a one-stage definition. The public fields also let a host shorten a definition
after initialization. [Envelope::value](../src/envelope.rs#L325) and
[complete_at](../src/envelope.rs#L669) similarly slice from a saved segment
index. Advancing past two waits and switching to a one-wait body is sufficient.
[Repeat accounting](../src/envelope.rs#L751) subtracts an unchecked traversal
count, which can panic in debug or wrap in release.

Check state compatibility before indexing or subtracting. Cover shorter and
reordered definitions, including the infallible stage-name API. Preserve the
allocation-free path and keep failures transactional.

### 4. Restoring a sampled captured envelope can free memory in the callback

[ProgressTable](../src/envelope.rs#L18) owns an `Arc<[f64]>`. JSON reconstructs
separate allocations for the authored and resolved copies of a sampled segment.
[Snapshot validation](../src/envelope.rs#L903) compares their contents.
[prepare_commands](../src/envelope.rs#L373) reserves vector space and clones
the state, leaving the two working buffers as owners of the restored table.
When both replace that phase, clearing scratch and committing the replacement
can drop the last reference inside the prepared command.

Restore an attack containing a table with a captured exponential release,
prepare, then count **deallocations** as well as allocations around note-off.
Rebind equivalent restored tables to definition-owned storage during preparation
or restoration. Include a Patch child and avoid keeping a spare state clone
alive during the measurement.

## Playback and continuation

### 5. Dynamic observations can rewrite the apparent past

[Python value](../envelfo/stage_capture.py#L148) and [Rust value](../src/stage_capture.rs#L223)
accept observations back to the original entry frame. Settle a long first
stage through the refresh at frame 16, changing its target from 0.25 to 0.75.
Reading frame 8 now uses the new target. A duration change similarly rewrites
the slope. Restrict dynamic queries to the interval for which captured values
are valid, or require replay from the prior state. Test a read on either side
of a refresh and document the earliest readable frame.

### 6. Callback rounding can change a zero-duration transition

[Rust capture](../src/stage_capture/callback.rs#L235) and
[Python capture](../envelfo/callback_envelope.py#L193) add depths in binary32.
A base of 0.7 seconds with depths of -0.4 and -0.3 in that order, both fully
active, passes exact nonnegative duration validation but rounds slightly
negative. The transition code treats exactly zero as an immediate jump to
target and a negative duration as an expired ramp, carrying the old level.
On the sustained stage a negative duration also produces negative progress.
Test this cancellation in both backends and normalize the result to the
validated lower bound before choosing the transition.

### 7. Restored callback state can silently terminate the wrong voice

[CallbackEnvelopeState](../envelfo/callback_envelope.py#L51) permits any
nonnegative index. Its [Rust counterpart](../src/stage_capture/callback.rs#L74)
also deserializes without checking the prepared phase. Both sample loops
interpret an index past the last stage as completion and output zero. A state
from a longer definition therefore looks like a legitimate end of release.
Validate the index, phase and finite levels against the prepared stages.
Permit the exact terminal release sentinel and reject impossible on-phase
completion. Test malformed and cross-definition restores.

### 8. Python Patch preparation leaves invalid routing to fail during playback

[initial_patch](../envelfo/patch.py#L164) omits host-owned children from
runtime state. [_command](../envelfo/patch.py#L488) still indexes that state
for an addressed command, and [due delivery](../envelfo/patch.py#L563) does
the same for routed commands. A host-owned SampleHold targeted by a sample
connection can raise `KeyError` on its first tick. Mutable connection lists
can also outgrow the checked identity list and fail at [routing](../envelfo/patch.py#L455).

Validate host bindings and executable destinations during preparation. Reject
direct commands to host inputs with a named error. Define which edits require
repreparation, including edits that would redirect queued events or random streams.

### 9. Python block output can contain infinity from finite samples

[observe_block](../envelfo/patch.py#L324) checks input samples but appends
operator results directly. An Affine with scale 2 and a finite host sample
of `1e308` produces infinity. In [signal evaluation](../envelfo/patch.py#L130)
an overflowing intermediate can even be consumed by a Threshold and turned
into an apparently valid edge. Rust [checks each result](../src/signal.rs#L162).
Check at the shared Python operator boundary and identify the offending node.
Cover exported values, retained state and retry after rejection.

### 10. Event budgets restart within a single command

[Python Stages](../envelfo/runtime.py#L539) can collect 4,096 events strictly
before a cue, then append a finish event or another same-time batch. The
[limit](../envelfo/runtime.py#L1129) applies to each temporary list. Rust
[Stages](../src/stages.rs#L349) shares one sink. Separately, both Patch
schedulers reset their processed count between the exclusive and inclusive
parts of a command and check only after routing a whole batch.

Test a marker stream at the limit followed by a finishing cue. Give each
public operation a single work budget across phases, charging before costly
delivery. Keep the independent exported-event and pending limits.

### 11. MIDI mappings can overwrite each other's controller bytes

[Python](../envelfo/midi.py#L199) and [Rust](../src/midi.rs#L336) distinguish
ordinary and fine CC destinations by kind. A fine CC on controller 1 writes
controllers 1 and 33. A separate CC 33 mapping on that channel can overwrite
its low byte. After confirmation the mapper suppresses the apparently unchanged
fine value, leaving the device at a different value. Decide whether to reject
these overlaps or give the host explicit ownership rules. Cover both message
orders and the next observation. The [MIDI guide](../doc/midi.md) should
explain what sharing a destination means on the wire.

## Cost, structure and names

### 12. Dynamic catch-up can monopolize a caller

[Rust settle_dynamic](../src/stage_capture.rs#L279) and
[Python _settle_dynamic](../envelfo/stage_capture.py#L192) walk every 16-frame
refresh even on a controlled sustained stage. Jumping an hour at 48 kHz takes
10.8 million refreshes. Near the legal frame limit this is effectively
unbounded work. Document the cost and provide a bounded way to make progress
for hosts that seek. Preserve observations needed for actual transitions
and prior-level capture. Benchmark late settling separately from steady playback.

### 13. Prepared Patches repeatedly resolve names and overreserve scratch

[Observation](../src/patch.rs#L711) linearly searches children for each
operator input. [Routing](../src/patch.rs#L1062) scans every connection and
export for each event. Repeated [set_input](../src/patch.rs#L829) calls also
compare the entire definition per input. [Scratch](../src/patch.rs#L1464)
reserves 4,096 pending-delivery slots for any connected graph, even with a
prepared pending capacity of one. Each independently initialized state owns
a definition copy. These costs multiply across voices.

Measure preparation memory and callback time across voice counts. Bind
indices and source-port routes during preparation, preserve declaration order,
and size due storage to the actual bound. Keep mismatch detection and rollback.

### 14. Separate execution responsibilities and clarify time units

[runtime.py](../envelfo/runtime.py) combines scalar math, command dispatch,
release resolution and the full Stages scheduler. [patch.rs](../src/patch.rs)
combines graph validation, storage, snapshots, routing and scheduling. Extract
the stage scheduler and Patch preparation at their existing boundaries when
changing those paths. Avoid parallel public entry points.

The callback adapters reuse fields called `frames` for **seconds** by preparing
at a rate of one. [Python](../envelfo/callback_envelope.py#L83) also reaches
into another module's private preparation helpers. Use explicit units at this
boundary. [StageEntryState::end_frame](../src/stage_capture.rs#L65) calls its
value the next boundary even when a refresh comes first or sustain has passed
that frame. Direct schedulers to `next_boundary` and describe the field as
the captured ramp end.

### 15. Consolidate repeated calculations where semantics match

- [Rust LFO activation](../src/lfo.rs#L118) repeats delay and fade arithmetic
  in `staged_value`. Share the age-to-weight calculation and keep the distinct
  treatment of center and depth.
- [Python audio LFO](../envelfo/audio_lfo.py#L61) repeats uFor's
  `ufor/oscillator.py` waveform dispatch. Its final catch-all treats a new
  waveform as triangle. Make triangle explicit and use shared vectors for all
  waveforms, duty endpoints and phase wraps. Preserve the floating-point hot path.
- [Rust stream keys](../src/random.rs#L13) also exist in uFor's
  `crates/ufor/src/voice_start.rs` as `envelfo_stream_key`. Keep one set of
  known answers across the repositories. The standalone crate currently has
  no uFor dependency, so importing the whole crate just for hashing adds cost.

## User documentation

### 16. The timing guide describes only fixed stage-entry capture

[README](../README.md#L215) says subsequent controls affect only future stages
and note-off captures the analytic level at the release frame. Dynamic capture
refreshes the current stage every 16 frames from onset and uses the previous
sample for release. Callback timing has a callback-relative grid, binary32
arithmetic and a complete event queue. At positive offsets its [control lookup](../envelfo/callback_envelope.py#L39)
can use a future event, as [the test](../test/test_callback_envelope.py#L11)
explicitly requires. Explain which evaluator to choose, which events to retain
across restore, and why changing callback size can change output. Distinguish
controller-number order from the name order in [Rust Stage](../src/stage_capture.rs#L33).

### 17. Make the first example runnable and shorten the README

The [Patch example](../README.md#L131) relies on `Fraction` and `LFO` imports
from an earlier block. Add them locally. Move the [quick start](../README.md#L92)
above the specialized release material. Remove migration history about Cycle,
Hold, removed aliases and extraction decisions. Leave exhaustive method lists
to API docs. Keep timing, ownership, failure recovery and one working example
per common task. The [performance guide](../doc/performance.md) already
provides a concise home for benchmark instructions.

## Concurrency and memory review

The library owns no worker threads or lock hierarchy. No concrete internal
deadlock, dangling pointer, use-after-free or accumulating leak surfaced.
The [Rust library](../src/lib.rs#L13) forbids unsafe code. The test and bench
allocators forward to the system allocator. Bounds panics, stalled playback,
retained capacity and callback deallocation are the actionable risks above.
Python's [Mapper](../envelfo/midi.py#L85) requires one serialized caller.
Sharing it concurrently can race between the pending check and assignment.
Keep that ownership rule visible in host examples.

## Additional work beyond the prompt

None.
