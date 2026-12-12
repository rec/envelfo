# MIDI Mapper

`Mapper` turns named signals into a batch of MIDI messages.
You can pass `result.values` from a [Patch](patches.md) directly.
Your program owns the connection and sends the batch. Keep one mapper
per connection so it can track what the receiver has heard.

Install the MIDI extra with `uv sync --no-editable --extra midi` from
the project root.

## Mapping a signal

Each `Mapping` names an input, its range and a destination. Here the
input is bipolar and the destination is CC 1. Zero maps to the middle
of the controller range. Values outside the declared input range raise
an error.

```python
from fractions import Fraction

from envelfo.midi import CCTarget, Mapper, Mapping

wheel = CCTarget(channel=1, controller=1)
route = Mapping(output="vibrato", target=wheel, input_minimum=-1, input_maximum=1)
mapper = Mapper(mappings=[route], byte_rate=1000, burst_bytes=64)

batch = mapper.prepare(at=Fraction(0), values={"vibrato": 0.0})
print(batch.messages[0].value)  # 64
```

The example budgets 1,000 MIDI bytes per second with bursts of up to
64 bytes. Allow enough room for every destination in the first batch.
If a batch exceeds the available budget, `prepare` raises `OverflowError`
and returns no partial batch.

## Confirming delivery

Pass all mapped signals to `prepare` at each observation, in host
seconds. Send `batch.messages` in order. Call `mapper.confirm(batch)`
once delivery succeeds, before preparing another batch.

The mapper skips values that round to the last confirmed MIDI value.
Confirm even an empty batch. If delivery is uncertain, call
`mapper.report_loss()`. Once the connection is ready, call
`mapper.restart()` to resend all destinations at the next observation.
