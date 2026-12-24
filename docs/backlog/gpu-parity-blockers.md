# Backend parity: the rows `REVIEWED_BLOCKERS` still lists

2026-09-06

The goal is every render feature on vk, dx12, Metal and WebGPU, with a
divergence impossible to introduce silently. The mechanism is built
(`Capability`, `DIVERGENCES`, the seam suite in both directions);
`REVIEWED_BLOCKERS` in `crates/crcbl-hal/src/capability.rs` is the list of what
is left, and only it holds the count.

- **`OcclusionQuery`, every backend:** the seam has no begin and end verb, so
  every backend refuses the kind (decided 2026-09-06, until occlusion culling
  wants counts). The settled design is in
  [the backends notes](../notes/backends.md).
- **Metal's statistics and clock rows** need code run or written on a Mac that
  has the counters; CI's device advertises no counter set. Decided 2026-09-25: a
  row may be marked "implemented but unproven here", accepted per row with the
  probe's output as evidence. That state is not built. A hardware macOS runner
  is money and the owner's to spend.
- A row leaves the list when a device has run the path, not when it compiles.
