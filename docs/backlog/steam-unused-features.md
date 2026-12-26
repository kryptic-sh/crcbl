# Steam: built features nothing drives

2026-09-23

- **Voice:** no sample captures, sends or plays it (a push-to-talk key in the
  sandbox's panel would).
- **Keyboards and glyphs:** `TextInputDismissed` reaches no field on its own.
- **Screenshots and timeline:** the engine cannot read back a running frame for
  `Screenshots::write`, and nothing marks the timeline.
- **Workshop and inventory:** no consumer; a sandbox panel listing subscribed
  items would be one.
- **Stats:** breakout's stat and achievement need an app id of their own.
- **Slice 2's exit run** has nothing to drive it: neither `net_smoke.rs` nor the
  sandbox drives a `Host` over Steam.
- **The controller manifest has no default layouts** (`crcbl_pad.vdf`), so a
  player binds everything first: export one per pad EW targets.
- **`AuthGate` is not in the handshake** (an `auth_ticket` in `Hello`, a wire
  change to design with the [auth](../plan/auth.md) plan), and encrypted app
  tickets have no backend. EW needs neither.
