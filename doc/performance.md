# Rust Patch benchmarks

Run the benchmark on the machine that will host the Patch.

```sh
cargo bench --locked --bench patch
```

The harness reports elapsed time for a burst of 4,096 simultaneous deliveries,
the cost of seeking one hour into a controlled sustain, and the time per batch
for 1, 16 and 64 prepared voices. Preparation bytes count all allocation
requests, including temporary buffers. The table compares allocating workloads
and state cloning. The timing columns show
the median and range of per-run averages. Allocation calls and requested bytes
are measured separately.

For audio callbacks, use prepared Patch storage as described in the
[README](../README.md). Allocation regression tests cover prepared operations,
including captured envelopes. Callback deadlines depend on the graph, clock
mapping and host.
