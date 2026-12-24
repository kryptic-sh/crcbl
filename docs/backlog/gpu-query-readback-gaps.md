# Timestamp reads: what the dx12 and vk fixes left open

2026-09-22

- dx12 resolves each list's timestamps at `finish`, one `ResolveQueryData` per
  contiguous run, not priced alone; no test has two encoders write disjoint
  queries of one set in one submission.
- On an offscreen ring `PassTimers` reads wait for the frame on vk and dx12
  (correct), so the timers' "latency is the synchronisation" argument holds only
  on a presented ring.
- The vk barrier after `vkCmdCopyQueryPoolResults` rests on one AMD driver; see
  [driver bugs](driver-bugs-to-report.md).
- **`crcbl-vk`'s `resolve_query_set` waits over its whole range**, so resolving
  a query that was reset and never written blocks for ever. The settled fix
  (written-slot tracking, zero fill) and the hang test's shape are in
  [the backends notes](../notes/backends.md).
