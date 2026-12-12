# Envelope

An `Envelope` defines two sequences of segments. Playback follows
`segments` until a note-off switches it to `release`. Each `Segment`
specifies an absolute target (`to`) and the time to get there from
the preceding level. The defaults are linear interpolation, an initial
level of zero and a clock in seconds.

## What starts playback?

Adding a release changes when the envelope starts.

- With only `segments`, playback starts at the time you pass to
  `initial_envelfo`.
- With a nonempty `release`, the envelope waits at `initial` for
  `note_on`. After the last main segment it holds that level until
  `note_off`.
- Set `start="event"` to wait for an explicit `start` command.
  A `note_on` then has no effect.

## Releasing partway through a segment

`note_off` takes the level at the event time, even if you never sampled
the envelope there. The first release segment starts at that level
and runs for its full duration.

```python
from fractions import Fraction

from envelfo.runtime import envelfo_at, envelfo_event, initial_envelfo
from ufor.envelfo import Envelope, EnvelfoEvent
from ufor.segments import Segment

env = Envelope(
    segments=[Segment(duration=1, to=1)],
    release=[Segment(duration=1, to=0)],
)
state = initial_envelfo(env, Fraction(0))
on = EnvelfoEvent(at=0, ordinal=0, action="note_on")
off = EnvelfoEvent(at=Fraction(1, 2), ordinal=0, action="note_off")

state = envelfo_event(env, state, on)
state = envelfo_event(env, state, off)
print(envelfo_at(env, state, Fraction(1)).value)  # 0.25
```

The note ends its attack at 0.5. At one second the release is halfway
from 0.5 to zero. It finishes at 1.5 seconds.

## Reusing a voice

`envelfo_at` reads the level without changing state. Keep the state
returned by each `envelfo_event` call. For commands at the same time,
use increasing ordinals.

A new note-on during release restarts the main sequence from the current
level by default. Choose `retrigger="reset"` to restart from `initial`
or `retrigger="ignore"` to leave a running or held envelope alone.
