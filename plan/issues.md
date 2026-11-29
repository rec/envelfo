# enveLFO code review

Reviewed `8011ad4` on 2026-11-29. Findings below come from tracing source paths. The examples describe regression cases to add when fixing them.

## High priority

### 1. Event fan-out can exceed the advertised per-advance bound

Python [routing](../envelfo/patch.py#L378) creates one output object per matching export. The [scheduler](../envelfo/patch.py#L472) charges one unit per source event or delivery. For example, 100 marker crossings with 100 differently named exports of that marker produce 10,000 returned events while consuming only 100 units of the 4,096 processing budget. Threshold exports run after that scheduler returns. Rust's [owning event sink](../src/patch.rs#L1586) also grows its vector on each export. The Rust prepared-storage API already lets callers bound the output buffer separately.

Define and enforce an emitted-event budget for the allocating APIs, or explicitly document and expose a separate limit. Exercise fan-out and threshold exports, including rollback at the first output over the limit.

### 2. Public Rust Patch methods can panic when passed another Patch's state

[`set_input`, `child_value`, and `next_ordinal`](../src/patch.rs#L803) resolve a name against the definition and directly index a vector from the independently supplied state. A valid two-child Patch with an input at index 1 and a state initialized from a one-child Patch is enough for `set_input` to panic. Equal-sized but differently ordered definitions can instead write the wrong slot. This is reachable with ordinary safe Rust values, including when a host replaces a definition.

Reject incompatible state at the public boundary. Test a shorter state and a same-sized reordered definition. Document which operations require the original definition, as the prepared-storage API already does.

## Other correctness issues

### 3. Block observation silently truncates channels or raises an indexing error

[`observe_block`](../envelfo/patch.py#L285) takes the frame count from the first supplied list. For inputs of lengths one and two, the second frame disappears when the shorter input comes first. Reversing their insertion order raises `IndexError`. An empty mapping returns an empty dictionary, while a supplied zero-frame channel returns the declared outputs with empty lists.

Check channel lengths before evaluating frames. Specify the zero-frame result and test both insertion orders.

### 4. Python accepts undeclared host inputs and nonfinite observations

[`advance_patch`](../envelfo/patch.py#L184) copies the entire caller dictionary into state with an unvalidated `model_copy` update and uses it to seed signal evaluation. Nonfinite samples can enter the evaluator before result validation. A missing required input can reach the output dictionary lookup and raise `KeyError`. A caller-supplied operator name can even supply its output if the operator's actual input is missing and evaluation skips it. Rust [checks the child kind and finiteness](../src/patch.rs#L803) on input assignment.

Admit values only for declared host inputs and reject nonfinite samples. Give a missing reachable output dependency a named error. Preserve the existing ability to omit pruned inputs.

### 5. A valid pair of Rust MIDI timestamps can overflow a full refill

[`Mapper::prepare`](../src/midi.rs#L191) computes the exact elapsed interval before comparing it with the refill time. Confirm a batch at integer time `i64::MIN`, then prepare at zero. Both timestamps are representable and the bucket has had ample time to refill, but subtraction needs (2^63) and returns overflow. The Python mapper accepts the same interval.

Compare against the saturation threshold without first requiring the entire elapsed interval to fit in `Time`. Keep a separate regression for fractional timestamps near the refill boundary.

## Performance and maintenance

### 6. Same-time delivery repeatedly searches and shifts the pending queue

Both [Python](../envelfo/patch.py#L507) and [Rust](../src/patch.rs#L1269) first collect the due events, then search the original queue and remove each event separately. A burst of 4,096 same-time deliveries can shift roughly eight million entries even when every match is at the front. Preallocating the Rust buffers avoids growth but leaves this work on the host callback.

Collect due events and compact the pending queue once per delivery phase. Preserve declaration order and keep newly generated zero-delay deliveries for the following pass. Benchmark a full same-time burst, not just average throughput.

### 7. A cached Python execution order can outlive its graph

[`PreparedPatch.signal_order`](../envelfo/patch.py#L24) caches a mutable list derived from a mutable child dictionary. Freezing the Pydantic model prevents field reassignment but allows edits to both collections. Adding an operator after the first observation leaves it out of subsequent evaluation. Removing a scheduled node causes a lookup error. Even calling `signal_order.clear()` changes future execution.

Establish a stable graph for the lifetime of the prepared execution order, or recompute the order from live definitions. Add a regression covering the chosen mutation contract. Also validate nonempty `connection_identities` against the connection count during preparation. Today a short list can fail with `IndexError` only when a later connection first fires.

### 8. Snapshot serialization duplicates the full Rust definition and state

[`Snapshot::to_json`](../src/snapshot.rs#L63) validates the snapshot and clones it into an owning document solely to serialize it. For a large Patch, the original graph and state, their clone, and the output string coexist. Serialization is explicitly outside the audio callback, but this still increases peak memory and copying on every save.

Serialize a borrowed snapshot under the same versioned envelope. Verify that the JSON representation and restored continuation stay identical.

## Concurrency and liveness

The mapper explicitly requires one serialized caller per output connection. Core playback is caller-driven. This review found no concrete lock-order deadlock in those paths. The identified liveness risks are synchronous work and memory growth during event bursts. Device callbacks and transport workers belong to middy and were outside this repository review.
