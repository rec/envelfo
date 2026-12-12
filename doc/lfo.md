# LFO and AudioLFO

`LFO` defines a waveform and its timing. For occasional parameter
changes, send timestamped commands and read the signal at any later
time. For a rate or depth that changes every audio frame, give the
same definition to `AudioLFO`.

## Reading an LFO

The default `LFO` starts a sine wave at phase zero when you create
its state. Phase is in turns. The result has two parts.

- `value` is `center + depth * waveform`. The defaults give a range
  of −1 to 1. Both extremes must stay within that range.
- `weight` is zero during `delay`, then rises to one over `fade_in`.
  Phase advances throughout. For a nonlinear mapping, map the value
  first, then use the weight to blend in the result.

A rate command changes the speed from the command time onward.
Here the oscillator reaches a quarter turn, then stops at the peak.

```python
from fractions import Fraction

from envelfo.runtime import envelfo_at, envelfo_event, initial_envelfo
from ufor.envelfo import LFO, EnvelfoEvent

wave = LFO(rate=1, fade_in=1)
state = initial_envelfo(wave, Fraction(0))
stop = EnvelfoEvent(at=Fraction(1, 4), ordinal=0, action="rate", rate=0)
state = envelfo_event(wave, state, stop)
sample = envelfo_at(wave, state, Fraction(1, 2))
print(sample.value, sample.weight)  # 1.0 0.5
```

With the default `reset="trigger"`, a note-on restores the starting
phase and restarts the delay and fade. Use `reset="free"` to keep
running across notes or `reset="transport"` to restart on a transport
command instead.

## Choosing the clock

By default, pass times in seconds and a rate in Hz. With
`clock="beats"`, pass elapsed beats and a rate in cycles per beat.
Both measure progress from the voice’s own start.

To lock all voices to song position, use a beat clock with
`position_driver="transport"` and `reset="transport"`. Pass the song
beat to `envelfo_at`. A seek moves the wave and a stationary beat
holds it. This mode has no delay or fade.

For a voice that should oscillate while stopped, set `stopped_rate_hz`.
Then pass host seconds and a `tempo_map` to `envelfo_at`. While stopped,
phase follows accumulated stopped time since voice start. On resuming
it follows song position again.

## Driving a voice frame by frame

`AudioLFO` takes an elapsed seconds-clock definition without markers.
Supply both effective parameters on every frame, even if only one
changes. Use this path without timestamped commands on that voice.

```python
from envelfo.audio_lfo import AudioLFO
from ufor.envelfo import LFO

voice = AudioLFO(LFO(rate=1), 48_000)
value, weight = voice.step(rate_hz=1.25, depth=0.8)
```

Each call samples the current phase with this frame’s depth, then
advances phase at this frame’s rate. A zero rate still advances the
delay and fade.
