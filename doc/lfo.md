# Low-frequency oscillators

A low-frequency oscillator (LFO) repeats a shape over and over.
Use it to vary the volume of a held note and you hear **tremolo**.
Vary the pitch instead and you hear **vibrato**.

For a gentle tremolo, let the volume swing between half and full.
The **center** is the midpoint, 0.75. The **depth** is how far the
wave travels on either side of that midpoint, 0.25.

```python
from fractions import Fraction

from envelfo.runtime import envelfo_at, initial_envelfo
from ufor.envelfo import LFO

tremolo = LFO(rate=1, center=0.75, depth=0.25)
state = initial_envelfo(tremolo, Fraction(0))

for quarter in range(5):
    print(envelfo_at(tremolo, state, Fraction(quarter, 4)).value)
```

The default sine wave starts in the middle and rises. At one cycle per
second, the five readings trace a whole cycle.

| Seconds | 0 | ¼ | ½ | ¾ | 1 |
| --- | --- | --- | --- | --- | --- |
| Volume | 0.75 | 1 | 0.75 | 0.5 | 0.75 |

Change `rate` to 5 for five pulses a second. The loudest and quietest
points stay the same.

## Changing speed as you play

The position within a cycle is its **phase**. To change speed without
jumping to a different phase, step the oscillator once per audio frame.

```python
from envelfo.audio_lfo import AudioLFO

voice = AudioLFO(tremolo, 48_000)
level, weight = voice.step(5, 0.25)
```

Each call reads the current level, then advances the phase at the
given rate. A rate of zero freezes the wave where it is. With a delay
or fade-in, use `weight` to blend from the original volume to the
tremolo volume.
