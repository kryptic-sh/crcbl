# Bracket: transport, signed results, persistence and the client

2026-08-27

The queue, Glicko-2, the match stub, `bracket sim` and the web demo are built;
rules and figures are in [the samples notes](../samples.md).

- **Transport:** the demo runs `bracket::sim::Sim` directly. The milestone (a
  native client queues, matches and sees the ladder against a server found by
  address or LAN discovery) needs a module to
  [receive a command](net-game-command-path.md); `crcbl_server::Host` already
  seats more than one session. With it come sample rule 2 and the netgraph's
  "service traffic" criterion. Routing the demo through `Loopback` without the
  command path was declined: it would put the matchmaker behind a tick-shaped
  input channel and look like the claim while not being it.
- **Signed results (milestone 3) are unstarted.** A forged or unsigned result
  has to be refused by a test that fails without the check. It is the
  [auth](../plan/auth.md) plan's tier 3, which breach handed over: if bracket
  does not build it, nothing does.
- **The ladder is not persisted** (no `crcbl::store` use): a `SaveWriter`
  payload of ratings plus the result log's sequence number, so a replayed result
  is refused after a restart.
- **The client takes no input** and is drawn from draw-list primitives, not
  `crcbl-ui` widgets; no party formation; no nightly soak of thousands of
  clients. `a_population_finds_its_true_skills` allows 90 points where the plan
  recorded under 40; tightening it is a call about flake margin.
- **The ladder still stretches**, slower than under Elo and not scheduled.
  Routes: rating periods of 10 to 15 games (restructures `Sim::step`), or a
  share of deliberately wide matches ([measured](../simulation.md) on Elo). Look
  at `rating::START_VOLATILITY` first; no test pins `rating::TAU`.
- **A visitor cannot see uncertainty:** `page.rs` draws no deviation whisker and
  nothing calls `is_provisional`.
