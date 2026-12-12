# Sample a repeating wave

A 1 Hz sine wave peaks a quarter second after it starts. Use fractions
for exact times. You can read several positions from the same state.

```pycon
>>> from fractions import Fraction
>>> from ufor.envelfo import LFO
>>> from envelfo.runtime import initial_envelfo, envelfo_at
>>> wave = LFO(rate=1)
>>> state = initial_envelfo(wave, Fraction(0))
>>> envelfo_at(wave, state, Fraction(1, 4)).value
1.0

```

For live speed changes, step once per audio frame. At 48 kHz, one frame
at 12 kHz advances a quarter cycle. Setting the next rate to zero holds
that phase.

```pycon
>>> from envelfo.audio_lfo import AudioLFO
>>> voice = AudioLFO(wave, 48_000)
>>> voice.step(12_000, 1)
(0.0, 1.0)
>>> voice.step(0, 1)
(1.0, 1.0)

```

The pair is the signal and its activation weight. During delay or fade,
use the weight to blend between the original and modulated values.
