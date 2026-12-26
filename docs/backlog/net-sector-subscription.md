# Sector subscription and entity migration are design only

2026-09-24

Sector-scoped envelopes and (client, sector) baselines are built; the rules are
in [the simulation notes](../simulation.md)
([netcode](../simulation.md#what-the-deleted-netcode-plan-left-behind-2026-09-24)).

- **No subscription:** a client subscribed to its bubble plus a margin,
  server-controlled; subscribe sends full sector state through the join
  machinery, unsubscribe destroys in bulk; events and scene chunks are scoped
  the same way, and spectators and recordings subscribe like anyone.
- **No sector ownership table** or entity migration on a boundary crossing (an
  index move and a `WorldPos` rebase), which is the server-meshing seam.

Everything is one sector today. It activates with physics bubbles and streaming
([physics against its plan](phys-world-plan-gaps.md)).
