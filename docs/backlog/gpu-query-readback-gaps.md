# Timestamp reads: what the dx12, vk and mtl fixes left open

2026-09-22

- dx12 resolves each list's timestamps at `finish`, one `ResolveQueryData` per
  contiguous run, not priced alone; no test has two encoders write disjoint
  queries of one set in one submission.
- On an offscreen ring `PassTimers` reads wait for the frame on vk, dx12 and mtl
  (correct), so the timers' "latency is the synchronisation" argument holds only
  on a presented ring.
- **Metal's wait is exercised only where timestamp counters exist.** The
  regression skips without them, so CI's `Apple Paravirtual device` never
  exercises the wait. No test covers: a later command buffer in the same
  submission that does not name the set; the `DeviceLost` path of a failed
  naming command buffer; a set destroyed during the wait; or a set that was only
  recorded and not submitted. Measurements of the read before and after the fix
  are in [the Metal baseline](../metal-local-baseline.md).
- **Metal timeline waits are killed after about five seconds.** A query read
  behind an unsignalled gate returned `Ok` with ordered timestamps after 5.01 s
  instead of blocking forever; see
  [Metal timeline waits time out](gpu-metal-semaphore-waits-time-out.md). Do not
  trust Metal pass timings from an offscreen loop while other GPU work runs at
  the same time: other tests caused the grass price flake (see
  [the flaky tests](ci-flaky-tests.md) and
  [the baseline](../metal-local-baseline.md)).
- The vk barrier after `vkCmdCopyQueryPoolResults` rests on one AMD driver; see
  [known issues](../known-issues.md#amd-windows-vulkan-does-not-show-a-query-copy-to-a-transfer-barrier).
- **`crcbl-vk`'s `resolve_query_set` waits over its whole range**, so resolving
  a query that was reset and never written blocks for ever. The settled fix
  (written-slot tracking, zero fill) and the hang test's shape are in
  [the backends notes](../backends.md).
- **A Metal timestamp check could tie on a fast GPU.**
  `render_timestamps_include_fragments_and_refresh_after_a_clear_only_pass`
  asserts that the closing sample is above the opening one, and its clear-only
  encoder has only an empty vertex stage between them. No tie has been seen.
  `>=` there would still reject a stale closing sample, which belongs to the
  earlier encoder, and the draw case is held strict by its other assertion.
  Loosen it on evidence of a tie.
- Nobody has seen the HAL seam's empty compute timestamp pair fail on a real
  Apple GPU with `timestamp_noop` taken out of `crcbl-mtl`.
