# Playout delay and input lead: untuned constants and untested links

2026-10-01

`crcbl_client::playout` and `input_lead` with `crcbl-server`'s `input_buffer`
are built; decisions are in [the simulation notes](../simulation.md) and the
module docs.

- **No constant is measured on a real link**, the NetEq defaults were tuned for
  audio, and every test drives in-memory or simulated links.
- **Not tested:** clock drift, a latency drop with the delay at its cap, loss
  against the delay histogram or the timing samples, and the jitter buffer's
  memory against a real scene. Breakout's replication drift warning has not been
  watched in a running game.
- **Waiting on prediction** (the
  [prediction and lag compensation](../plan/prediction.md) plan): extrapolating
  a dry buffer, a per-entity delay, a simulation on the input clock (and then
  the slew bound revisited).
- A host does not show a peer's input lead.
- The samples' `COMPATIBILITY` does not fold in the engine's protocol version,
  so a mismatch fails at the first snapshot, not the handshake. Not decided.
- A `ConditionSimulator` whose far end has gone never reports the drop while it
  holds messages for it, so a host behind one raises no `Lost`. Not fixed.
- **A launch press lost on the wire is never resent** (breakout; pinned by
  `a_launch_edge_the_link_drops_is_never_resent`): resend until acknowledged, or
  latch the edge. The figures are in [the simulation notes](../simulation.md).
- `Server` and `Client` give no mutable transport, so a link cannot be degraded
  after the handshake. Duplication, one-way impairment and a game that reads
  snapshots were not measured.
