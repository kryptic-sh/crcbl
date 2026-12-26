# UDP transport: peer limits, channels, buffers and backend tokens

2026-10-01

`crcbl_net::udp` with `reliable` and `seal` is built for a LAN; the design rules
are in [the simulation notes](../simulation.md)
([netcode](../simulation.md#what-the-deleted-netcode-plan-left-behind-2026-09-24)).

- **A peer cap filling between a hello and its confirmation strands the
  client**, which believes it is connected until `PEER_TIMEOUT`. Reserve a slot
  per pending handshake (a spoofed flood can then hold slots), or send a sealed
  refusal.
- **A full server, or another protocol id or version, answers nothing**, so the
  client reads `ConnectTimedOut`. A same-size refusal echoing the nonce is safe.
- A client reconnecting from the same port lands in its old peer's inbox.
- No socket buffer sizing (a large reliable burst costs resends), and one mutex
  serialises every peer's read of the shared socket.
- **Channels:** no unreliable-event channel for tick-stamped cues, so they ride
  reliable-ordered; no separate bulk channel, so a command behind a large
  message waits for it. Whoever adds sequencing keeps the delta tick check.
- Not built, deliberately: congestion control, pacing and path-MTU discovery.
- **Tokens:** backend-minted ones need a wall-clock expiry kind, a serial unique
  across minters and, to authenticate the hello's X25519, key material in the
  token. No key rotation. A dual-stack listener would have to normalise the
  address before minting.
- **Tests owed:** the reliability soak over a lossy socket (loopback loses
  nothing); a reconnect after a scripted drop that checks state-hash continuity.
