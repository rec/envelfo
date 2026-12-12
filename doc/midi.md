# Send MIDI expression

Install the Python MIDI extra with `uv sync --no-editable --extra midi`
from the project root. Use one mapper per output connection.

Map the [Patch output](patches.md) to controller 11 on channel 1.
The midpoint becomes MIDI value 64.

```pycon
>>> from fractions import Fraction
>>> from envelfo.midi import CCTarget, Mapper, Mapping
>>> cc = CCTarget(channel=1, controller=11)
>>> level = Mapping(output="expression", target=cc, input_minimum=0, input_maximum=1)
>>> mapper = Mapper(mappings=[level], byte_rate=1000, burst_bytes=64)
>>> batch = mapper.prepare(at=Fraction(0), values={"expression": 0.5})
>>> batch.messages[0].value
64

```

Send the messages in order through your MIDI connection. After a successful
send, call `mapper.confirm(batch)`, even for an empty batch. If delivery is
uncertain, call `mapper.report_loss()`. Call `mapper.restart()` once the
connection is ready. The next batch refreshes every destination.

Supply all mapped values each time, in increasing time order. Make the
burst large enough for the first batch. Give each controller one writer.
A 14-bit CC reserves both its number and that number plus 32.
