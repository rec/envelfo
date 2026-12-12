# Patches

A Patch connects signals by name. Think of one LFO driving two controls.
You might want the full wave for pitch, where negative values bend the
note down, and a wave that stays positive for volume.

Here we keep the original wave for pitch and make a second signal for
[MIDI expression](midi.md). The default LFO runs from −1 to 1.
Multiplying by 0.5 and adding 0.5 gives us a level from 0 to 1.

```python
from ufor.envelfo import Affine, LFO, Patch

patch = Patch(
    envelfos={
        "wave": LFO(rate=1),
        "level": Affine(input="wave", scale=0.5, offset=0.5),
    },
    outputs={"pitch": "wave", "expression": "level"},
)
```

The connection is `input="wave"`. Both outputs now follow the same
oscillator. Change its speed and they stay in step.

## Reading the outputs

Your program decides when to read the Patch. Here it reads both
outputs at time zero and can deliver any new threshold events on
the next tick, 10 milliseconds later.

```python
from fractions import Fraction

from envelfo.patch import advance_patch, initial_patch

tick = Fraction(1, 100)
state = initial_patch(patch, Fraction(0))
result = advance_patch(patch, state, Fraction(0), next_delivery=tick)
print(result.values)  # {'pitch': 0.0, 'expression': 0.5}
state = result.state
```

Keep the returned state for the next tick. A quarter second into the
cycle, both outputs reach 1. Three quarters in, pitch reaches −1
and expression reaches 0.
