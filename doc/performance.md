# Rust Patch playback

Use `Patch::advance_into` to run a [Patch](patches.md) in an audio
callback. Each voice needs its own playback state and `PatchStorage`.
Prepare them together before playback and reuse the pair for every
observation. Use an allocation-free clock mapping such as `Seconds`.

## Sizing the buffers

The two capacities cover different workloads. The first limits
deliveries waiting inside the Patch. The second limits events returned
to the host in one call. An event exported under three names takes
three output slots.

```rust
use engelfo::{patch::Seconds, time::Time};

let mut state = patch.initial(Time::ZERO, "voice", 0, None, &Seconds)?;
let mut storage = patch.prepare_storage(&mut state, 8, 4)?;
```

This voice can queue eight deliveries and report four events per call.
If capacity runs out, the call leaves the state unchanged. Prepare
larger buffers outside the callback before retrying.

## Reading a block

For one observation per block, pass the start of this block as `now`
and the start of the next as `next_delivery`, both in host seconds.

```rust
patch.advance_into(&mut state, now, next_delivery, &Seconds, &mut storage)?;
let level = storage.values().next();
```

`values()` follows the Patch’s output order. Here the first output is
the level. Read `storage.events()` as well as the values before the
next call replaces them.

Use `reset_into` to reuse a voice. After restoring state from JSON,
prepare fresh storage before rendering.

Run `cargo bench --locked --bench patch` from the repository root to
measure Patch playback on your machine.
