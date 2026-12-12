# enveLFO

enveLFO evaluates control signals and delivers events on your program’s
clock. You can sample a single generator at a particular time or run a
graph of generators, signal processors and event connections.

In Python, define the signal with `ufor.envelfo` and run it with
`envelfo`. Share the definition across voices and keep a separate
playback state for each. The Rust crate is `engelfo`.

- [Envelope](envelopes.md) covers start conditions, release and retriggering.
- [LFO and AudioLFO](lfo.md) share a definition but advance phase differently.
- [Patch](patches.md) covers signal routing and event timing.
- [MIDI Mapper](midi.md) converts named outputs to MIDI messages.
- [Rust Patch playback](performance.md) shows how to reuse buffers in an audio callback.
