# MIDI output from named observations

Enable Python support with `uv sync --no-editable --extra midi`. Rust includes
`engelfo::midi` by default. Set `default-features = false` to omit middy.

Map each output name to a CC, 14-bit CC, RPN or NRPN target. Give each mapping a
finite, increasing input range and optional integer output bounds. Supply all
mapped values on each observation. Values outside their ranges are rejected.
The mapper rounds to the nearest integer with ties to even, then suppresses
values that match the last confirmed MIDI value.

Give each destination one owner per channel. A 14-bit CC on controller
`n` reserves both `n` and `n + 32`. The mapper rejects either overlap.
Avoid writing those bytes elsewhere, since the mapper suppresses repeats
based on the last confirmed value.

## Send and confirm

Use one serialized mapper per output connection. The host supplies monotonic
admission time in seconds, sends the messages in order and confirms the original
batch. Confirm empty batches too. This advances admission time without spending
bytes.

```python
from fractions import Fraction

from envelfo.midi import CCTarget, Mapper, Mapping

mapper = Mapper(
    mappings=[
        Mapping(
            output="expression",
            target=CCTarget(channel=1, controller=11),
            input_minimum=0.0,
            input_maximum=1.0,
        )
    ],
    byte_rate=1000,
    burst_bytes=64,
)

batch = mapper.prepare(at=Fraction(1, 4), values={"expression": 0.5})
completed = False
try:
    for message in batch.messages:
        connection.send(message)  # Host-owned middy output
    mapper.confirm(batch)
    completed = True
finally:
    if not completed:
        mapper.report_loss()
```

Rust follows the same flow with `Mapper::prepare`, `batch.messages()` and
`Mapper::confirm`. Send compound messages intact. Use `MidiMessage::expand()`
when you need to inspect their primitive order.

The byte budget starts full and must fit the complete initial batch. It counts
expanded MIDI bytes, including status bytes and parameter selection and release.
Over-budget observations are rejected immediately. The host controls when bytes
reach the transport.

Call `report_loss()` after a partial or uncertain send. Once the connection is
usable again, call `restart()`. The next observation sends every target with a
fresh budget. Neither call sends bytes.

For arpeg integration, use the bridge's existing named observations. Deliver
entry controls before the fresh note-on and keep each MIDI destination under one
owner.

The [CoreMIDI qualification test](../test/qualification/midi_output.py) uses
test-owned virtual ports on macOS.
