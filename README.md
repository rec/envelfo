# enveLFO

Run envelopes, LFOs and event-driven control graphs in Python or Rust.
The host supplies time, commands and observations. Python uses uFor definitions.
Rust takes normalized values and exact rational times.

## Quick start

Install Python dependencies with `uv sync --no-editable`. This samples a 1 Hz
oscillator a quarter second after it starts.

```python
from fractions import Fraction

from envelfo.runtime import envelfo_at, initial_envelfo
from ufor.envelfo import LFO

definition = LFO(rate=Fraction(1))
state = initial_envelfo(definition, Fraction(0))
value = envelfo_at(definition, state, Fraction(1, 4))
assert value.value == 1.0
```

For Rust, use the Git dependency `engelfo`. Set `default-features = false` to
build without MIDI. Use `Time` for integer or fractional seconds or beats.
Arithmetic returns an error if either reduced component exceeds signed 64 bits.

```rust
use engelfo::{lfo::LFO, time::Time};

fn main() -> Result<(), engelfo::Error> {
    let wave = LFO::new(Time::ONE)?;
    let state = wave.initial(Time::ZERO)?;
    assert_eq!(wave.value(&state, Time::new(1, 4)?)?.value, 1.0);
    Ok(())
}
```

## Commands and envelopes

Use `envelfo.runtime.envelfo_event` for scalar commands and `advance_envelfo`
for Stages. Keep the returned state and any ordered events. Rust updates state
in place. Give same-time commands increasing ordinals. A command at a Stage
boundary can preempt completion. Markers precede loop boundaries, and a finish
transition emits `done`.

A zero-duration segment reaches its target immediately. A null duration holds
the incoming level until `advance`. Note-off bypasses attack waits and starts
release at the current level. A release wait also needs `advance`. Avoid
normalized seeks, markers and loops on envelopes with waits.

For a one-shot seconds-clock envelope, `exponential_approach` captures the
entry level. Use `runtime.resolved_envelope` to read the resulting segments for
block playback. Rust frame-clock hosts set `clock_units_per_second` so durations
round to nanoseconds before conversion. Captured approaches cannot be nested
in Stages or combined with markers, waits or repeats.

To choke a voice whose release starts with a captured exponential, call
`runtime.choke_release(definition, state, at, ordinal, time_constant_seconds)`
or Rust's `Envelope::choke_release_with_storage`. Positive values honor the
authored minimum. Zero skips the exponential. The threshold, terminal fade
and later segments remain in effect. A repeated choke can shorten a running
exponential and leaves a fade already in progress alone.

## Patches

This Patch maps a bipolar oscillator to a level between zero and one.

```python
from fractions import Fraction

from envelfo.patch import advance_patch, initial_patch
from ufor.envelfo import Affine, LFO, Patch

definition = Patch(
    envelfos={
        'wave': LFO(rate=Fraction(1)),
        'level': Affine(input='wave', scale=0.5, offset=0.5),
    },
    outputs={'expression': 'level'},
)
state = initial_patch(definition, Fraction(0), name='expression')
result = advance_patch(definition, state, Fraction(1, 4), next_delivery=Fraction(1, 2))
assert result.values['expression'] == 1.0
state = result.state
```

Supply host seconds and a `next_delivery` strictly after the observation.
Initialization sends no note-on. Use `patch_event` for addressed commands.
For a same-time batch, pass `inclusive=False` and finish with `settle_patch`.
These calls add no observations. Natural events precede queued deliveries.
Connections at the same time run in declaration order.

Threshold initializes silently. Later edges are delivered at `next_delivery`
plus any connection delay. Latch captures at the next observation after
delivery. Delays and Slew use host seconds even when beats stop. For beat
clocks, supply a Python `TempoMap` or Rust `ClockMapping` with monotonic elapsed
beats and an inverse that reaches the requested boundary. Use song position
only for signal-only transport LFOs.

Use Python `PreparedPatch` for independently clocked children. Its `inputs`
are host-sampled generators. Supply finite values through `inputs=`. These
children cannot send or receive events. For stateless graphs, `observe_block`
takes equal-length lists of finite samples. In Rust, use `Node::Input` and
`set_input`.

Keep definitions fixed for the life of a state. Reinitialize after editing
children, inputs, routing, connection order or stream keys. Queued events and
random streams depend on those bindings. To reproduce a run, keep the same
instance name, seed, sample keys, connection identities and observation times.

Stages allow 4,096 emitted events per call. Patch processing has one budget of
4,096 events across all phases of an operation. Pending deliveries and exported
events have separate limits of 4,096 each in the owning API. Each matching
export counts. On failure the supplied state remains unchanged. Split long
spans with settling calls or increase prepared buffer capacity before retrying.

## Sampler timing

Choose one evaluator per voice and retain the same timing on restore.

* **Fixed stage entry** uses `StageEntryEnvelope`. Supply raw controls in
  [0, 1] at each requested absolute frame, including earlier entries during a
  late settle. Apply changes before settling that frame. Later changes affect
  future stages. Note-off captures the analytic level at the release frame.
* **Dynamic stage controls** use the same evaluator with
  `dynamic_stage_controls` enabled. Refresh the current stage every 16 frames
  from onset. Note-off takes the previous sample. Read from the settled frame
  up to, but excluding, `next_boundary`. Replay older state for earlier reads.
  The ramp end can differ from the next boundary. Sustain seeks need at most
  two refreshes. Earlier stages and release may need every refresh. To bound
  work, settle one `next_boundary` at a time until the host's budget runs out.
* **Callback timing** uses `CallbackEnvelope` for linear or 128-knot shapes.
  Supply the carried value and complete ordered event queue for each callback.
  Dynamic refresh offsets are multiples of 16 within the callback. Offset zero
  uses the last zero-offset event or the carried value. Positive offsets use
  the first event at or after the offset, including a future event, or the final
  value if none remains. At ties the last value wins. Entry uses offset zero.
  Note-off takes the preceding level before refresh. Save the callback offset,
  boundaries and queues alongside the voice. Changing callback size can change
  both the refresh grid and the selected event.

For stage entry, order depths by control name and round duration up once in
frames. Binary controls use exact sums when representable. Other sums use
binary64. For callback timing, order depths by controller number and use
binary32 seconds. Elapsed time continues in binary64 when a binary32 step
would stall. Rust hosts supply the corresponding order before binding indices.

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

## Rust callbacks and continuation

Prepare buffers outside the callback. Use `Envelope::prepare_commands` with
`command_with_storage` and a preallocated event vector with `Stages::advance_into`.
For a Patch, call `prepare_storage` with pending capacity from 0 to 4,096 and
enough event capacity for output fan-out. Use `advance_into`, `command_into`
and `settle_into` with an allocation-free clock. Read `storage.values()` in
output order and `storage.events()` before the next call. Errors clear partial
outputs. Use `reset_into` to reuse a voice slot.

Clone state and prepared storage together outside rendering. Prepare again
after an owning call or JSON restore. Python state supports Pydantic JSON.
In Rust, enable `snapshots` and use `Snapshot::to_json` and `Snapshot::from_json`
for a definition and state together. Keep 64-bit counters and seeds exact.
The formats are language-specific. Save host clock mappings, external queues
and the observation schedule separately.

See [MIDI output and delivery recovery](doc/midi.md) and
[Patch benchmarks](doc/performance.md).
