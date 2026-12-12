# Map a wave to a named output

The [MIDI example](midi.md) takes an expression level from 0 to 1.
Multiply the sine wave by 0.5 and add 0.5 to put it in that range.

```pycon
>>> from fractions import Fraction
>>> from ufor.envelfo import Affine, LFO, Patch
>>> from envelfo.patch import initial_patch, advance_patch
>>> patch = Patch(envelfos={"wave": LFO(rate=1),
...                         "level": Affine(input="wave", scale=0.5, offset=0.5)},
...               outputs={"expression": "level"})
>>> state = initial_patch(patch, Fraction(0))
>>> result = advance_patch(patch, state, Fraction(0), next_delivery=Fraction(1, 100))
>>> result.values
{'expression': 0.5}
>>> state = result.state

```

Use host seconds. Set `next_delivery` to the next time your program can
deliver a detected threshold crossing. Here that is 10 ms later.

Keep the returned state for the next observation. Pass `result.values`
directly to the [MIDI mapper](midi.md).
