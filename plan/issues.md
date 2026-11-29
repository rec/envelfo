# enveLFO code review resolutions

All eight findings from the review of `8011ad4` have been addressed.

| Finding | Resolution and verification |
| --- | --- |
| 1. Event export fan-out | Python and the Rust allocating API count each exported event against a separate budget of 4,096 per call. Python shares the budget across scheduler phases and threshold observation. Regression tests check the boundary, overflow and retry from the original state. Prepared Rust calls use the caller's output capacity. |
| 2. Rust state used with the wrong Patch | State retains its initialization definition, shared across clones. Public methods check the supplied definition before indexing state. Prepared calls also check the state lineage. Tests cover an added child and reordered children. Definition comparison costs up to one traversal per call. |
| 3. Unequal or empty input blocks | Block observation checks every channel length before evaluating frames. An empty input mapping and zero-frame channels both return an empty list for each declared output. Tests cover both insertion orders for unequal channels. |
| 4. Invalid host observations | Scalar observations accept finite values for declared host-owned generator inputs. Block observations accept finite samples for generator leaves. Missing signals required by an output raise a named error. Unused branches can still omit inputs. Tests cover operator injection, a nonfinite sample and a missing signal. |
| 5. MIDI refill timestamp overflow | Rust compares elapsed time and the full-refill threshold using widened exact fractions. Tests cover a silence starting at the minimum integer timestamp and a fractional refill boundary. |
| 6. Same-time delivery cost | Both schedulers collect and order each due batch, compact the pending queue once, then deliver the batch. Commands scheduled by a delivery enter the next pass. The release benchmark checks that a full 4,096-delivery burst drains. One local run took 251 microseconds for the settle call. |
| 7. Stale Python signal order and connection identities | Prepared graphs derive a fresh topological order per observation or block. Mutating a returned order cannot alter subsequent execution. Missing dependencies raise a named error. Initialization checks explicit connection identity counts. Tests cover graph edits and an incorrect identity count. |
| 8. Snapshot save clones the graph and state | Rust serializes a borrowed snapshot inside the version 1 envelope. Loading reconnects runtime state to its definition. Snapshot tests exercise serialization, validation and continuation after restoration. |

## Additional work beyond the prompt

None.
