# Snapshot budget: sectors, relevance, prediction and untuned rates

2026-10-01

`crcbl_net::budget`, `crcbl_ecs::quantize` and `crcbl_server::cadence` are
built; their module docs hold the decisions.

- **Positions are quantized about the world origin**, since every snapshot is
  `SectorId::ZERO`. With populated sectors either the range stays a sub-region
  (an origin on the wire) or the bit count grows. Not decided.
- **Relevance** is `DEFAULT_RELEVANCE` for every update; a game has no way to
  supply an interest model.
- **With prediction:** a predicted entity must pack first (relevance alone can
  be outranked), and reconciliation compares in the encoded space.
- A recovery keyframe drops what it cannot fit until a later delta adds it.
- **An entity whose one update exceeds a datagram stays stale** on every client.
  Splitting it needs a design for how the ack baseline tracks a partly delivered
  component.
- An empty system still costs its header; a failed send loses packed updates
  their priority; `fit` must never see a decoded delta (`unchanged_count` reads
  zero there).
- `Codec::Half` has no user, and the fuzz corpus has no named seed for
  `decode_wire` or a schema. Per-field masks wait until towers needs them.
- **The rate drop's thresholds are unmeasured on a real link**, and RTT, loss
  and bandwidth are not inputs.
- `SteamTransport` is budgeted at `MAX_IN_MEMORY_MESSAGE_BYTES` and Steam
  fragments past its MTU. Whether to report one packet from
  `max_unreliable_message_bytes` instead is a measurement on a real relay
  ([real client runs](steam-real-client-runs.md)): take it if fragmented
  snapshots arrive worse.
- No recorded bytes per second per client: the four-player towers test measures
  snapshot size only.
