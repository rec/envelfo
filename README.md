# 〰️ `envelfo`: Reusable envelopes, LFOs, and event-driven control signals 〰️

One-shot seconds-clock Envelopes also support uFor's `exponential_approach`
stage. Entry captures the phase level and resolves the stage to ordinary curved
and linear segments, with derived durations rounded once to nearest nanoseconds
(ties to even). Python continuation state and Rust snapshots retain the resolved
sequence. Hosts sampling blocks use `runtime.resolved_envelope` rather than the
unresolved authored list. The original authored phase stays in the definition.
Captured stages reject normalized markers, repeated playback, indefinite holds
and nesting in Stages. Existing Segment timing is unchanged.

Positive time constants honor the stage's `minimum_time_constant`; zero still
skips the exponential phase and preserves the captured terminal fade.
Rust callback hosts prepare `Envelope::prepare_commands(&mut state)` outside
processing, then use `command_with_storage`. The same transactional evaluator
reuses bounded continuation and scratch buffers, including after cloned host
snapshots. Prepare storage again after deserializing a standalone state or
changing its definition. The owning `command` API remains available outside
real-time processing. Captured resolution never grows prepared buffers.
Python and Rust share `conformance/captured-envelope.json`. Rust hosts using
frame clocks set `clock_units_per_second` so rounding occurs in seconds before
conversion to frame coordinates. Run `cargo test -p engelfo --features
snapshots` for native conformance and continuation checks.

For sampler chokes, use `envelfo.runtime.choke_release(definition, state, at,
ordinal, time_constant_seconds)` in Python. Rust hosts use
`Envelope::choke_release_with_storage(state, storage, at, ordinal,
time_constant_seconds)` with buffers from `prepare_commands`. Rust mutates
state in place without heap operations. Python returns the updated state.

The first release segment must be a captured exponential. The override
captures the current level and retains the authored minimum, threshold,
terminal fade and later segments. Zero skips the exponential and starts the
authored fade. A repeated choke replaces a running exponential only when the
new release finishes sooner. During the terminal fade or a later segment, the
release continues along its existing curve. The operation uses the envelope's
clock for `at` and seconds for the time constant. Save continuation through
the existing envelope snapshots and prepare Rust command buffers again after
restoring.

Envelope segments may have `duration: null`: they hold the incoming level until
an explicit `advance` command enters the next segment. There is no destination
or curve on an indefinite segment. Note-off bypasses attack/sustain waits and
enters release, which may itself contain waits. JSON snapshots retain the segment
cursor. In TOML, an empty segment table represents the same wait.
Normalized seek/shift, markers and looping are unavailable on indefinite
Envelopes. Stages use these Envelopes in place of the removed Hold generator.

Python `runtime.envelfo_at` observes sampled finite segments through uFor's
`envelope.segment_progress`. Finite phases use it through `envelope.curve_at`,
and phases with indefinite holds use it directly. A note-off observes the
curve at the exact event time. The release table then scales from that
captured level. `runtime.resolved_envelope` preserves sampled segments when a
host reads a phase from restored continuation state. Rust hosts attach the
same normalized knots with `engelfo::envelope::ProgressTable::new` and use
`Segment::progress_table` for their finite stages. Rust playback interpolates
the table in both directions. Prepared release commands share the immutable
knots across captures and snapshots.

Independent Python and Rust control libraries for envelopes, LFOs, Stages,
composition and events.

uFor owns the portable definitions. enveLFO owns their execution. The Python
library requires neither NumPy nor an audio engine. The Rust core now
supports exact LFO, Envelope, Stages and Patch execution, including signal
operators, connection scheduling and portable random streams. enge's Python and
native renderers consume these schedulers; arpeg has optional Python and Rust
bridges for hit-triggered Envelopes and named expression outputs.

The periodic Envelfo body is `LFO`, with discriminator `kind = "lfo"` and state
type `LFOState`. This replaces `Cycle` without compatibility aliases. Rust uses
`engelfo::lfo`. The `cycle` event port still names a completed loop traversal;
it is not a body type. Oscillator duty cycles and graph dependency cycles also
keep their existing meaning.

`Envelope`, `LFO`, `Stages`, `SampleHold` and `Patch` inherit from `EnveLFO`.
Definitions are flat: `LFO(rate=1, clock="seconds", scope="voice")`.
Patch and Stage children inherit clock and scope without authored overrides.
`EnveLFOReference` represents a library reference until materialization.

`ufor.envelfo.Envelope` is the single envelope model for modulation and voice
amplitude. There are no `VoiceEnvelope` types or evaluator aliases. The runtime
uses `EnvelfoEvent`, `EnvelfoState` and `EnvelfoValue`; Rust uses
`engelfo::envelope`. Audio voice retirement and amplitude renderer support
restrictions belong to enge, not the standalone envelope runtime.

The former low-level `ufor.lfo.LFO`, its state/event/value models and its execution
functions are removed, with no aliases. Lighting and enge block sampling use
the same canonical LFO definition; state transitions execute only in enveLFO.
uFor retains reset declarations and stateless waveform/activation mathematics.

## Python

Install from this repository with `uv sync`. The reference library uses uFor's
Pydantic definitions and reccy's unit normalization; it has no NumPy, enge,
audio-device, or compiled-extension dependency.

```python
from fractions import Fraction

from envelfo.runtime import envelfo_at, initial_envelfo
from ufor.envelfo import LFO

definition = LFO(rate=Fraction(1))
state = initial_envelfo(definition, Fraction(0))
value = envelfo_at(definition, state, Fraction(1, 4))
assert value.value == 1.0
```

Execution functions live in `envelfo.runtime`; authored definitions, typed
commands, values, and snapshot records remain in `ufor.envelfo`. Use
`envelfo_event` for timestamped LFO/Envelope/SampleHold commands and
`advance_envelfo` for Stages, retaining its returned state and ordered events.
`next_stage_event` exposes the next natural staged boundary. Snapshot records
support Pydantic JSON serialization and restoration without native bindings.

Times are exact `Fraction` positions in the definition's clock. The host supplies
seconds or beats and transport observations; the library does not acquire time.
It also exposes the existing Latch, Slew, Threshold, and transform helpers.
Portable random words live in `envelfo.random`; stream identities remain in
`ufor.envelfo_random` because document traces also use them.

## Standalone Patches

`envelfo.patch.initial_patch` accepts a materialized uFor `Patch`.
`advance_patch` processes exact natural boundaries and pending
connections, then observes the named outputs once. Supply `at` and
`next_delivery` as exact host seconds, with `next_delivery > at`. There is no
implicit sample rate or observation grid.

```python
from envelfo.patch import advance_patch, initial_patch
from ufor.envelfo import Affine, Patch

definition = Patch(
        envelfos={
            'wave': LFO(rate=Fraction(1)),
            'level': Affine(input='wave', scale=0.5, offset=0.5),
        },
        outputs={'expression': 'level'},
)
state = initial_patch(definition, Fraction(0), name='expression')
result = advance_patch(
    definition,
    state,
    Fraction(1, 4),
    next_delivery=Fraction(1, 2),
)
assert result.values['expression'] == 1.0
state = result.state
```

`patch_event` accepts a child name and an existing `EnvelfoEvent` in host seconds.
It returns state and exported events without adding an observation. Initializing
a Patch does not manufacture note-on commands; the host delivers lifecycle
commands to the appropriate children. A command precedes obsolete same-time
natural completion, as in scalar Stages.

Natural events retain exact boundary times. Threshold initialization is silent;
edges export at `next_delivery` and connection delays start there. Delays always
use seconds. Latch captures read the first host observation after delivery, and
Slew rates use elapsed host seconds, even while a beat clock is stopped. Such
operators require the same observation schedule for equivalent continuation;
adding observations is not merely splitting a processing span.

For beat-clock Patches, supply the host's `TempoMap` to initialization, commands,
and advancement. Local running beats exclude transport jumps. Resupply the same
accepted map after restoring `PatchState.model_validate_json(...)`; snapshots
contain child state, retained values, counters, random streams, queued deliveries,
and the previous observation time, not an independently acquired clock.

A transport LFO with `stopped_rate_hz` uses the host beat while playback runs.
While stopped, it advances its own phase for the stopped time since voice
onset. For scalar observation, initialize and observe it in host seconds and
pass the `TempoMap` to `envelfo_at`. Prepared Patch observation forwards the
same map and retains each child's physical onset across snapshot restore.

Connections execute in declaration order at a shared time. Division is first
aligned with explicit offset; chance draws only on eligible events and not for
probabilities zero or one. The host supplies the instance name and unsigned
64-bit seed. SampleHold streams use `patch-{name}-{child}:sample-hold`; connection
streams use target identity and declaration index, with the existing capture,
cue and start suffixes. Prepared host graphs can supply the existing flattened
identities, so audio snapshots and seeded results retain their random streams.
Standalone and audio-host traces must use matching identities when comparing
chance streams, rather than assuming a global host connection index.

The pending queue and scheduler processing budget each have a limit of 4096.
Each public advance, command or settle call can also return up to 4096 exported
events, counting every matching output name, including threshold edges.
Capacity errors leave the supplied snapshot unchanged.
NumPy block acceleration and voice ownership remain enge adapter responsibilities.

`PreparedPatch` joins already validated generators and signal operators into one
execution graph without imposing a common child clock or scope. Its `inputs`
name host-owned generators; `advance_patch(..., inputs=...)` supplies their sampled
values. Other child playback stays in `PatchState.children`. `sample_keys` and
`connection_identities` optionally preserve prepared random-stream identities.
Authored uFor Patches continue to inherit their declared clock and scope.

`patch_event(..., inclusive=False)` and `settle_patch` bracket same-time command
batches without manufacturing signal observations or losing unrelated boundaries.
`next_patch_event` queries the next exact host boundary. Audio hosts can sample
event-free leaves in blocks and pass their lists to `observe_block` for shared
stateless graph evaluation. Supply equal-length channels with finite samples.
A zero-frame block, including an empty input mapping, returns an empty list
for each declared output. Retained operators still require explicit individual
observations. These APIs do not import NumPy or acquire their own clocks.

enge now uses this scheduler for Python graph playback and routed connections,
including synth, FM, noise and sampler snapshots. Its audio snapshots store the
shared state under `graphs`; the former per-source execution-state layout is not
a backwards-compatible serialized snapshot format.

### Stage-entry envelope controls

`StageEntryEnvelope` in Python's `envelfo.stage_capture` and Rust's
`engelfo::stage_capture` prepares finite forward amplitude stages at an output
sample rate. The host supplies a raw part-control value in [0, 1] for each
requested absolute entry frame. Settle the envelope through an event frame after
making that frame's control changes visible. A late settle requests each crossed
stage's original entry frame. A snapshot retains the captured interval and level
endpoints, so later controls affect only stages entered after restore.

Preparation converts authored seconds to exact frame magnitudes. At entry,
duration uses an exact sum when all contributing controls are 0 or 1 and the
sum fits the portable rational range. Otherwise, start from the base frame
magnitude in binary64, multiply each depth by its control, and add each product
in ascending control-name order. Take the ceiling once after summing. The Rust
host binds names to indices during preparation and supplies depths in the same
order. Zero-frame stages reach their target at entry and settle immediately.
Note-off settles due transitions, evaluates the analytic outgoing level at the
release frame, and uses that level to start release. Rust capture and observation
use prepared definitions and a copyable state without heap operations.

## Rust library

`engelfo` is the repository's single Rust library, with generator execution and
MIDI mapping in ordinary modules. It has no Python, PyO3, NumPy or audio dependency.
Build and test it directly with `cargo test`;
also check optimized overflow behavior with `cargo test --workspace --release`.
`cargo clippy --workspace --all-targets -- -D warnings` checks the Rust source.
The tested API example lives in the crate's documentation.

The crate is distributed through Git with `publish = false`. Rust consumers use
`engelfo` in Cargo dependencies and imports; MIDI mapping is `engelfo::midi`.
Use `default-features = false` for a control-only dependency without middy
or its native MIDI build requirements.
Existing consumers pinned to the former crate names need an explicit dependency
and import update when adopting this revision.

`LFO::new(rate)` uses the existing LFO defaults. Pass exact positions in
the LFO's declared seconds/beat clock; a transport-position LFO receives
song beats directly. Hosts normalize authored quantities and supply clocks.
The core does not parse Pint quantities, acquire tempo or interpret frame counts.
Commands preserve phase, activation age, pause/reverse and reset behavior;
failed commands leave the supplied state untouched. `LFOState::clone` provides
in-memory continuation; the optional JSON snapshots below provide persistence.

`Time` holds a reduced signed i64 numerator and positive i64 denominator. It
accepts integer or rational literals, not floating-point or unit expressions.
Construction and arithmetic return explicit errors for zero denominators,
division by zero and values outside the normalized 64-bit component range.
Intermediate products use i128 and reduce before checking the final components;
the API never exposes unchecked arithmetic operators. Ordering and phase wraps
stay exact, even when adjacent positions round to the same floating-point value.
Conversions to and from arpeg's `num_rational::Ratio<i64>` are provided; incoming
ratios are checked before normalization. Signal observations use floating point.
The runtime dependency disables num-rational's default BigInt feature.

`Envelope::new(initial, segments)` supplies ordinary attack defaults. Segment
durations are exact times in the host's chosen seconds or beat clock; target
levels and curve shapes are floating point. The host resolves named loop bounds
to marker positions. Release starts at the captured current level, and retrigger,
pause/reverse, seek/shift, looping and finite repeats follow the Python contract.
Zero-duration segments apply immediately. Nonzero curves are supported here,
unlike enge's existing persistent native preparation.

`Stages::initial(at)` validates normalized Stage bodies and transitions.
`Stages::advance(state, at, event)` processes natural boundaries and returns a
scalar value plus ordered output events. `Stages::value` only observes state;
it does not run transitions. `Stages::next_event` inspects the next boundary
without advancing or allocating, with names borrowed from the definition.
Commands at a boundary preempt obsolete natural completion;
markers precede loop boundaries, and finite repeats emit the boundary then
`stage.done`. A finish transition emits `done`. LFO markers are stored on their
Stage; Envelope markers are part of the Envelope definition. Envelope/Stage states
can be cloned for continuation, and failed advances leave the supplied state
unchanged. One advance is limited to 4096 emitted events, with an explicit
capacity error rather than dropped events. Public Rust definition fields are
normalized host inputs, not an authored-document/Pint parser; initialize state
again after changing a definition.

`Stages::advance_into(state, at, event, events)` uses a caller-preallocated
`Vec<OutputEvent<&str>>` and optional `Event<&str>` with a borrowed cue name.
It clears prior events, borrows names from the Stage
definition, and does not allocate. If the buffer capacity or 4096-event limit is
exceeded, it returns `Error::Capacity`, restores state, and clears partial output.
Allocate the buffer before rendering and keep the definition unchanged while its
events are borrowed. The allocating `advance` API uses the same execution logic.
Patch hosts can use the prepared storage API described below.

`Patch::initial(at, name, seed, keys, clock)` validates the materialized graph, signal
dependencies, event ports, output names, action targets and finite signal ranges.
Child, connection and event-output vectors preserve declaration order. Signal
ordering matches Python's first-encountered dependency order. Nodes include
LFOs with markers, Envelopes, Stages, SampleHold, and Sum/Product/Affine/Quantize/
Latch/Threshold/Slew operators. Signals remain dimensionless and are not clipped.

`Patch::advance(state, at, next_delivery, clock)` processes exact natural events
and queued commands, then observes the graph once. Times `at`, `next_delivery`
and connection delays are host seconds. `Seconds` supplies the identity clock;
hosts implement `ClockMapping` for each named child, with monotonic elapsed beats
and their inverse host times. Signal-only transport LFOs may receive seekable
song positions; event-producing children require monotonic clocks. No tempo-map implementation,
MIDI clock acquisition, implicit observation grid or audio rate is imposed.
Slew always measures host seconds, including when the beat clock is stopped.
Threshold initializes silently; later edges are timestamped at `next_delivery`,
and any connection delay is added to that time. Capture clears Latch state at
delivery so the next observation captures the current input.

Optional prepared `StreamKeys` preserve existing sample and connection identities
when hosts materialize several graphs together. `Node::Input` accepts host-owned
signals through `set_input`; executable children remain owned by `PatchState`.

`Patch::command` delivers an addressed child command without adding a signal
observation. Its inclusion flag and `Patch::settle` let hosts bracket a same-time
command batch without adding observations or losing unrelated boundaries.
Same-time external commands can preempt Stage completion. Natural
events are routed before pending deliveries; connections run in declaration
order and zero-delay cascades are processed at the same exact host time.
Every/offset gates are first-aligned; probability zero/one consumes no random
word. `random::stream_key` preserves uFor's SHA-256 identity bytes. The core uses
RustCrypto's SHA-256 implementation, with no Python or audio dependency.

Patch state can be cloned for independent continuation. Failed calls roll back
all child state, retained observations, gates, random draws and pending events.
Pending queues, processed events and returned events have separate 4096 limits
in the allocating API. Each matching output name consumes one returned event. This
allocating API does not promise an allocation-free real-time callback. Public
normalized definitions must remain unchanged while using initialized state.
State shares a copy of its initialization definition across clones. Public Patch
operations compare the supplied definition against that copy and reject changes.

For bounded execution, call
`Patch::prepare_storage(state, pending_capacity, event_capacity)` outside the
callback. It allocates caller-owned `PatchStorage` containing transaction state,
signal scratch, indexed event buffers and shared immutable connection actions.
Pending capacity is 0 through 4096; event capacity includes declared output fan-out.
The existing 4096 processed-event limit still applies. Preparation preserves
logical state and the version 1 snapshot representation, including queued cues.

Use `advance_into`, `command_into` and `settle_into` with that storage. They run
the same scheduler as the allocating methods without allocating or freeing heap
storage. Commands use `ChildEvent<&str>` so cue names can be borrowed. Read
`storage.values()` in declared output order and `storage.events()` for named
events. Each call replaces the previous outputs; commands and settling do not
produce observed values. Capacity errors roll back all state and clear partial
outputs. Host `ClockMapping` implementations must also avoid allocation for
callback use.

Keep the definition unchanged and use the storage only with its prepared state
lineage. Between preparations, use the bounded methods and `set_input`. Prepare
again after restoring a snapshot or calling an allocating execution method.
Cloning prepared state and storage preserves their capacities for independent
bounded continuation; perform the cloning itself outside the callback.
`reset_into` reuses a prepared voice slot at a supplied host time and seed, with
optional prepared stream keys. It matches fresh initialization under the same
Patch name, clearing inputs, queued events and retained signals. Reset performs
no heap operations and rolls back if child initialization or clock lookup fails.
Allocation-counting tests cover random and delayed connections, cues, retained
signals, threshold edges, snapshot continuation, capacity failure and retry.
These checks establish storage behavior, not hardware callback deadlines.

Shared body, Patch, host-clock and portable random/identity traces execute
directly in both languages. Host traces include independently clocked children,
elapsed beats across stops and song seeks, direct song-position signals,
seconds-based delayed capture, Slew during stopped beats, event division/offset,
curved release and continuation. Native enge event ordering uses exact rational
times and shared Patch state; only signal evaluation becomes floating point.

### Rust JSON snapshots

Enable the `snapshots` Cargo feature to use `engelfo::snapshot::Snapshot`.
It is off by default, so ordinary library builds do not depend on Serde or JSON.
Each variant bundles a normalized definition and its complete playback state:

```rust
use engelfo::{lfo::LFO, snapshot::Snapshot, time::Time};

let definition = LFO::new(Time::ONE)?;
let state = definition.initial(Time::ZERO)?;
let json = Snapshot::LFO { definition, state }.to_json()?;
let restored = Snapshot::from_json(&json)?;
```

Variants cover LFO, Envelope, Stages, SampleHold and Patch. Patch snapshots retain
child state, signal memory, host input values, stream identity, random words,
gate counters, pending connections and observation/delivery cursors. Restoring
does not advance time, draw random values or add an observation. Definitions and
state are validated together on save and load. Unknown versions, unknown fields,
invalid indexes, incompatible child states and invalid definitions are rejected.

Version 1 JSON uses `version` and `snapshot` fields, with a `kind` discriminator.
Rational times are normalized `numerator/denominator` strings. Counters, seeds
and random words are exact 64-bit JSON integers; external editors must not round
them through floating point. Signal floats round-trip exactly. No automatic
version migration or cross-language snapshot interchange is provided.

Hosts still save their clock mappings and external delivery queues, then supply
the same mapping and observation schedule when resuming. enge audio snapshots
and arpeg's combined player/bridge snapshots are separate host-owned formats.
Serialization allocates and is not intended for a real-time callback.

Rust hosts supply clock mappings; a second built-in tempo-map implementation is
not an extraction requirement. Standalone Python bindings to Rust remain optional.
arpeg now provides scheduling/realization phases in Python and Rust, allowing its
bridge to observe newly triggered expression before note-on.

## Verification

See [Rust Patch benchmarks](doc/performance.md) for the benchmark command and
how to read the results.

Run `uv run pytest` for the reference tests and the language-neutral cases in
`conformance/envelfo-runtime.json`, `conformance/envelfo-patch.json` and
`conformance/envelfo-host.json` and `conformance/envelfo-streams.json`. These
preserve exact event ordering and
random words, with explicit tolerances for floating-point signal values.
Linux, Windows, and macOS checks are release gates, not per-commit jobs.
The release workflow checks Python 3.13/3.15, repeats the tests against a built
wheel outside the source tree without NumPy or enge, and tests Rust
independently in debug and release builds, with JSON snapshots disabled and
enabled. See the [release workflow](.github/workflows/test.yml) for the commands.

## Audio-rate LFOs

For a named voice LFO with live rate or depth, prepare
`envelfo.audio_lfo.AudioLFO(definition, sample_rate)` in Python or
`engelfo::lfo::AudioLFO::new(&definition, sample_rate, None)` in Rust. Use an
elapsed seconds-clock LFO with no markers or authored commands on that LFO.
The host selects these voices and supplies a positive integer sample rate.

Call `step(rate_hz, depth)` once per frame with the effective parameters for
that frame, including the resolved authored value for an untargeted parameter.
It samples the current phase with the requested center and depth and returns
the signal and delay/fade weight separately. Python returns `(value, weight)`
and Rust returns `lfo::Value`. Rate is integrated for the following frame. Zero
rate holds phase while activation age advances. Depth must lie between zero
and `1 - abs(center)`.

Save `snapshot()` with the same definition, sample rate and host control state.
Restore by passing that snapshot at construction. Rust provides Serde support
under the `snapshots` feature. Rust `reset()` reuses a voice from its authored
phase and zero age. Both Rust operations use no heap storage. Python
reuses the voice object and performs ordinary Python numeric operations.

## Optional MIDI control output

Install `enveLFO[midi]` (`uv sync --extra midi`) for `envelfo.midi`, or select the
Rust `engelfo::midi` module with the default `midi` feature. Map observed named values to middy CC, fine-CC and
RPN/NRPN Set commands with explicit source ranges, integer quantization and
wire-byte admission limits. The host confirms successful delivery; partial or
uncertain sends require explicit recovery. The mapper owns no ports, clock or
scheduler and never advances an enveLFO graph. Existing arpeg bridge observations
can supply its inputs without another observation or competing expression path.
See the [MIDI integration contract](doc/midi.md).

Rust MIDI mapping is included in `engelfo` and uses middy. The Python MIDI
dependency remains an optional extra; the base Python install has no middy,
NumPy or audio-device dependency.
