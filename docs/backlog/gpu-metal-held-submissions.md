# Metal held submissions: limits and what no Mac has measured

2027-01-02

`crcbl-mtl` holds a submission that waits for a host signal uncommitted (see
`crates/crcbl-mtl/src/held.rs`), because Metal gives up on a GPU-side wait after
about 5 s ([the measurements](../metal-local-baseline.md)).

- **Not measured on a real Apple GPU.** CI's paravirtual device is the only one
  the held-submission tests have a runner on. It has the timeout too: with the
  hold taken out, the gated work had run with its gate shut when the test looked
  after 7 s (run 53283319721).
- **The queue allows 64 unfinished command buffers** and creating one more
  blocks. Held work and everything behind it count, so a thread that records
  that much before signalling its own gate stops for ever. Raising the limit
  (`newCommandQueueWithMaxCommandBufferCount:`) only moves it.
- **A device dropped with held work leaks** those command buffers and the queue,
  as Apple does not say what deallocating an enqueued, uncommitted buffer does.
  Work committed behind them never completes either, so its command buffers and
  everything they retain leak too.
