# Rust audio callbacks

An audio callback has until the next block is due to finish its work.
At 48 kHz, a block of 48 frames gives you just one millisecond.
To keep memory allocation out of that interval, give each voice its
own state and reusable space for [Patch](patches.md) results.

## Before playback

For a Patch timed in seconds, start the voice at time zero. Here we
allow eight events waiting for delivery and four events to report in
a single call.

```rust
use engelfo::{patch::Seconds, time::Time};

let mut state = patch.initial(Time::ZERO, "voice", 0, None, &Seconds)?;
let mut storage = patch.prepare_storage(&mut state, 8, 4)?;
```

## During playback

Suppose you update the controls once per block. Pass the start of this
block as `now` and the start of the next as `next_delivery`. A threshold
crossing detected now can then trigger a change at the next block.

```rust
patch.advance_into(&mut state, now, next_delivery, &Seconds, &mut storage)?;
let level = storage.values().next();
```

Here the first output controls the level. Read the values in output
order and take any events from `storage.events()` before the next call
replaces them.

If the buffers fill up, the state stays unchanged. Increase capacity
outside the callback before retrying. Count each exported name separately
when one event goes to several outputs.

To measure how much of your block time a Patch takes, run
`cargo bench --locked --bench patch` from the repository root.
