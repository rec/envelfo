# Envelopes

Pluck a string and the sound starts loud and dies away. Bow the same
string and you can swell into a note, hold it, then let it fade.
The shape of that change over time is an **envelope**.

Here the envelope controls volume. A level of 0 means silence and 1
means full volume. You could use the same shape to open and close a filter.

```text
level
  1            /\
              /  \
             /     \
0.5         /        \______
           /                 \
          /                    \
  0      /                       \____
         0     1     2     3     4   seconds
      key down          key up
```

This shape has four parts, often called **ADSR**. The **attack** rises
to full volume. The **decay** falls to half volume. **Sustain** is the
level you hear while you hold the key. The **release** fades to silence
when you let go.

## Drawing the shape

Each segment says where to go (`to`) and how long to take (`duration`,
in seconds). The envelope starts at zero and moves in straight lines
by default.

```python
from ufor.envelfo import Envelope
from ufor.segments import Segment

volume = Envelope(
    segments=[Segment(duration=1, to=1), Segment(duration=1, to=0.5)],
    release=[Segment(duration=1, to=0)],
)
```

There’s no sustain segment. The envelope holds the last level until
you release the key. If you let go during the attack, the release starts
immediately from the level you’ve reached.

## Playing a note

Each note has its own state. Keep the new state each time the key goes
down or up. Between those events you can read the level at any time.

```python
from fractions import Fraction

from envelfo.runtime import envelfo_at, envelfo_event, initial_envelfo
from ufor.envelfo import EnvelfoEvent

state = initial_envelfo(volume, Fraction(0))
down = EnvelfoEvent(at=0, ordinal=0, action="note_on")
up = EnvelfoEvent(at=3, ordinal=0, action="note_off")

state = envelfo_event(volume, state, down)
print(envelfo_at(volume, state, Fraction(2)).value)     # 0.5
state = envelfo_event(volume, state, up)
print(envelfo_at(volume, state, Fraction(7, 2)).value)  # 0.25
```

At 3½ seconds we’re halfway through the release, so the level has
fallen from half volume to a quarter.
