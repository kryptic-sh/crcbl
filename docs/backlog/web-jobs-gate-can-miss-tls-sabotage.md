# The jobs gate's `no-init-tls` red check can still pass

2026-08-28

`web/run-jobs-e2e.sh`'s second red check sabotages `__wasm_init_tls`, which only
a second worker running a chunk can observe. The drive loop waits for two
workers or the observation; if one worker takes every chunk until the deadline,
the sabotaged arm comes back green. `gate_threads` cannot say how many ran,
because the sabotage collapses the thread-local it counts in.

Fix: count distinct stack bases (`web_worker_gate.rs` already tells threads
apart by frame address) in a small static table, export it, and both drive the
loop on it and assert it. It changes the wasm artifact, and the
`no-stack-pointer` arm's trap moves with the layout. Argued from a CI log
(`afd76a4`), not reproduced locally.
