# MIDI expression

A keyboard’s expression pedal lets you swell or fade a note while
you play. On a synthesizer that responds to MIDI controller 11, you
can do the same thing with an envelope or LFO.

The [Patch example](patches.md) produces an expression level from 0 to 1.
A MIDI controller takes whole numbers from 0 to 127. The mapper scales
the level to that range and rounds to the nearest step.

Install the MIDI extra with `uv sync --no-editable --extra midi` from
the project root.

```python
from fractions import Fraction

from envelfo.midi import CCTarget, Mapper, Mapping

pedal = CCTarget(channel=1, controller=11)
level = Mapping(output="expression", target=pedal, input_minimum=0, input_maximum=1)
mapper = Mapper(mappings=[level], byte_rate=1000, burst_bytes=64)

batch = mapper.prepare(at=Fraction(0), values={"expression": 0.5})
print(batch.messages[0].value)  # 64
```

## Sending changes

Use one mapper per MIDI connection. At each tick, pass the current
time in seconds and the Patch’s `result.values` to `prepare`. Your
program sends the messages in `batch.messages` in order.

Once the send succeeds, call `mapper.confirm(batch)`. Now the mapper
knows the instrument is at 64. If the next level also rounds to 64,
there’s nothing to send. Confirm empty batches too.

If you lose the connection mid-batch, call `mapper.report_loss()`.
After reconnecting, call `mapper.restart()` so the next batch sends
every mapped value again.
