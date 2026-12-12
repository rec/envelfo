# enveLFO

How loud should a note be half a second after you play it? What if
you’ve already let go of the key?

enveLFO calculates values like these for your synthesizer, sampler or
MIDI controller. You supply the time and decide what each value controls.
The examples use Python (`envelfo`) and Rust (`engelfo`).

- [Envelopes](envelopes.md) shape a note as you play, hold and release it.
- [Low-frequency oscillators](lfo.md) make a sound pulse or waver.
- [Patches](patches.md) connect signals and give the results names.
- [MIDI expression](midi.md) turns a changing level into controller messages.
- [Rust audio callbacks](performance.md) run a Patch during playback.
