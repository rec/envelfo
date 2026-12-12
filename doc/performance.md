# Run a Rust Patch in an audio callback

Prepare each voice before playback. For a seconds-clock Patch named
`patch`, this reserves room for eight pending deliveries and four exported
events per call.

```rust
use engelfo::{patch::Seconds, time::Time};

let mut state = patch.initial(Time::ZERO, "voice", 0, None, &Seconds)?;
let mut storage = patch.prepare_storage(&mut state, 8, 4)?;
```

In the callback, supply the current time and the next delivery time.
Read the results before reusing the storage.

```rust
patch.advance_into(&mut state, now, next_delivery, &Seconds, &mut storage)?;
let level = storage.values().next();
```

Count every exported name when sizing the event buffer. If capacity runs
out, state stays unchanged. Resize outside the callback and retry. Prepare
again after restoring a JSON snapshot.

To measure Patch performance on the playback machine, run
`cargo bench --locked --bench patch` from the repository root.
