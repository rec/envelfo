# enveLFO review resolutions

The [original review](https://github.com/rec/envelfo/blob/339f1b1/plan/issues.md)
records the reproductions. All 17 findings have been addressed.

## Playback and continuation

1. Callback elapsed time advances in binary64 when a binary32 step stalls.
   Both backends test continuation from 512 seconds at 48 kHz.
2. Patch scheduling rejects a boundary that consumes no work or leaves
   Stage events behind. A bad inverse clock exercises rollback in both Rust APIs.
3. Rust Envelope and Stages states retain their definitions across clones and
   restore. Changed definitions fail before cursor access. The stage name
   borrows from the original state.
4. Preparing restored envelopes reuses authored progress tables. Allocator
   tests count frees as well as allocations through standalone and Patch release.
5. Dynamic reads before the settled frame require replay.
6. Callback capture clamps cancellation errors before zero-duration transitions.
7. Callback restore checks phase bounds, levels and the release sentinel.
   Hosts must still supply the original definition for compatible indices.
8. Python checks host bindings, ports and command targets at initialization.
   Connection count mismatches and invalid queued destinations fail by name
   or connection error. Reinitialize after edits to preserve stream identity.
9. Python rejects nonfinite intermediate results before downstream evaluation.
   Tests cover block output, threshold state and retry.
10. Stage and Patch commands share a single event budget across phases.
    Tests cross the limit with a finishing cue or same-time delivery.
11. MIDI mappers reserve both bytes of each fine CC on its channel. Tests
    reject either collision in either declaration order.

## Cost and structure

12. Sustained seeks read at most two refreshes. Earlier stages and release
    can transition at any refresh, so hosts bound work with `next_boundary`.
    Tests seek 172,800,000 frames and check the previous level at note-off.
13. Rust binds signal, output and route indices once and shares them across
    clones. Due storage follows prepared capacity. Definition comparison on
    `set_input` remains necessary because callers can mutate public fields.
    The [benchmark](../doc/performance.md) covers preparation and playback at
    1, 16 and 64 voices, plus late sustain separately.
14. Python boundary selection and shared duration preparation now have
    dedicated modules. Rust Patch preparation is separate from playback.
    Duration fields support both seconds and frames. Ramp end and next
    boundary are documented separately.
15. Rust shares delay and fade calculation. Python compares all audio shapes
    against uFor at duty endpoints and phase wraps. Both languages check
    [stream keys](../conformance/envelfo-streams.json) against the same vectors.
    Keeping the Rust implementation local avoids a uFor runtime dependency.

## Documentation

16. The [timing guide](../README.md#sampler-timing) distinguishes fixed,
    dynamic and callback evaluation, including event lookup and restore.
17. Independent examples precede specialist guidance. Migration notes and
    repeated API lists have been removed.

## Additional work beyond the prompt

None.
