# Structured logging: the engine's own macros

2026-08-27

The engine logs through `log` and its own `crcbl_core::log`; `tracing` is only
transitive. The boundary is decided (2026-08-15): trace is the per-frame
profiler, `tracing` is logs. Moving means answering first: the
`crcbl_core::log::capture` consumers must be shown to fail, the dependency reach
(`tracing-subscriber`, `EnvFilter`), and the wasm path (`Instant` panics). The
`log` compatibility layer makes it two steps. Adding the direct dependencies is
the owner's call.
