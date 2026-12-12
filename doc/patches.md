# Patch

A `Patch` gives a group of generators and processors a shared clock
and a set of named outputs. There are two ways to connect its children.
A **signal** supplies a value when you read the Patch. An **event**
sends a command at a particular time.

## Naming signals and events

In this Patch, `wave` feeds both a continuous output and a threshold
detector. The host sees the signal as `vibrato` and the detector’s
rising edge as `accent`.

```python
from ufor.envelfo import LFO, Patch, Threshold

patch = Patch(
    envelfos={
        "wave": LFO(rate=1),
        "gate": Threshold(input="wave", lower=0, upper=0.5),
    },
    outputs={"vibrato": "wave"},
    event_outputs={"accent": "gate.rising"},
)
```

Within the Patch, refer to children by their names in `envelfos`.
For a generator, the signal is its value multiplied by its activation
weight. Use `events` to route a port such as `gate.rising` to another
child’s command. Use `event_outputs` to expose it to the host.

## When does an event arrive?

`advance_patch` processes pending events through the requested time,
then samples the signals once. Times are in host seconds. Supply
`next_delivery` as the earliest later time your host can act on an
edge detected by this sample.

```python
from fractions import Fraction

from envelfo.patch import advance_patch, initial_patch

tick = Fraction(1, 4)
state = initial_patch(patch, Fraction(0))
first = advance_patch(patch, state, Fraction(0), next_delivery=tick)
second = advance_patch(patch, first.state, tick, next_delivery=2 * tick)

print(second.values)          # {'vibrato': 1.0}
print(second.events[0].port)  # accent
print(second.events[0].at)    # 1/2
```

The first reading initializes the detector silently. At ¼ second the
wave is above the upper threshold. The result already contains the
event, dated ½ second. A pulse entirely between readings can go
undetected, so your sampling interval matters.

Keep `second.state` for the next call. To send a command such as
`note_on` to a child between readings, use `patch_event`. Initializing
the Patch sends no note-on.
