# Player identity: trust tiers, moderation and what keys on `PlayerId`

2026-10-05

`PlayerId` is built self-asserted, with a server-local denylist
(`crcbl_server::Denylist`). The design is the [auth](../plan/auth.md) plan.

- **No trust tier exists:** nothing above the transport is authenticated, so a
  ban holds only a player who keeps their id, the hello's key exchange can be
  intercepted by an active man in the middle, and no ranked claim can be made.
- **Ban commands** are only on towers' `--serve` console: not on
  `crcbl edit --serve`, the sandbox or a listen host. No `crcbl admin`.
- A kicked banned player is told `KICKED` and reads the reason only on the next
  join; a `BANNED` end reason needs a new `SessionEndReason` code.
- Not built: voice mute by player (the [voice](../plan/voip.md) plan) and a
  spectator POV by player ([replay playback](net-replay-playback.md); a
  recording migrated from before version 4 names nobody).
- No shipped game module reads `ClientInputs::player`, so no re-simulation pin
  exercises it.
- **Signed results have no consumer:** `apps/breach` is single player, shard
  runs over `InMemoryTransport`, and bracket resolves matches with a stub.
