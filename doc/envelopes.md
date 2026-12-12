# Fade in and release a note

An envelope with a release waits for note-on. This one takes a second to
reach full level. Release it halfway through and it fades from 0.5 to zero
over the next second.

```pycon
>>> from fractions import Fraction
>>> from ufor.envelfo import Envelope, EnvelfoEvent
>>> from ufor.segments import Segment
>>> from envelfo.runtime import initial_envelfo, envelfo_event, envelfo_at
>>> env = Envelope(segments=[Segment(duration=1, to=1)],
...                release=[Segment(duration=1, to=0)])
>>> state = initial_envelfo(env, Fraction(0))
>>> on = EnvelfoEvent(at=0, ordinal=0, action="note_on")
>>> off = EnvelfoEvent(at=Fraction(1, 2), ordinal=0, action="note_off")
>>> state = envelfo_event(env, state, on)
>>> state = envelfo_event(env, state, off)
>>> envelfo_at(env, state, Fraction(1)).value
0.25

```

Keep the state returned by each event. For events at the same time,
increase the ordinal to specify their order.
