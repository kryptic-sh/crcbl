# Playout delay and input lead: untuned constants and untested links

2026-10-01

`crcbl_client::playout` and `input_lead` with `crcbl-server`'s `input_buffer`
are built; decisions are in [the simulation notes](../notes/simulation.md) and
the module docs.

- **No constant is measured on a real link**, the NetEq defaults were tuned for
  audio, and every test drives in-memory or simulated links.
- **Not tested:** clock drift, a latency drop with the delay at its cap, loss
  against the delay histogram or the timing samples, and the jitter buffer's
  memory against a real scene. Breakout's replication drift warning has not been
  watched in a running game.
- **Waiting on prediction** ([plan 26](../plan/26-prediction.md)): extrapolating
  a dry buffer, a per-entity delay, a simulation on the input clock (and then
  the slew bound revisited).
- A host does not show a peer's input lead.
- The samples' `COMPATIBILITY` does not fold in the engine's protocol version,
  so a mismatch fails at the first snapshot, not the handshake. Not decided.
- A `ConditionSimulator` whose far end has gone never reports the drop while it
  holds messages for it, so a host behind one raises no `Lost`. Not fixed.
