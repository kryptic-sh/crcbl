# Performance work is parked: when to reopen it

2026-09-30

The frame path's measured candidates are done. The 2026-09-30 decision: every
remaining priced one is under 0.1 ms a frame on the RX 7900 XTX, so work follows
the plans' order. Reopen on a slower GPU's frame budget, a browser profile, or a
new workload whose price exceeds 0.1 ms; then price a candidate on a real caller
before building it, comparing complete output bytes and refusal behaviour.

Candidates from the September review: [renderer](perf-candidates-renderer.md),
[UI](perf-candidates-ui.md),
[backends and browser](perf-candidates-backends-browser.md),
[loading](perf-candidates-loading.md),
[networking and storage](perf-candidates-net-storage.md),
[simulation and samples](perf-candidates-sim-samples.md). Ideas declined:
[rendering notes](../notes/rendering.md).

Never measured, so no speed claim rests on them: browser performance, native
presentation timing, the GPU execution gain from the retained preparation
storage, editor selection and panel latency, and complete sample frames.
