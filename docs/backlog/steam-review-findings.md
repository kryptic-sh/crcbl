# Steam: review findings not fixed

2026-09-23

- **`SyncedFile` fast-forwards one generation only**, so two later writes
  elsewhere read as a `Conflict` whose `KeepLocal` discards them; more ancestry
  in the header.
- **Double input is possible:** launched without the overlay a physical pad may
  reach XInput beside Steam's (needs the Windows run); evdev and GameController
  cannot skip Steam's virtual pad (a vendor filter each), so `steam_input`
  replaces them and a pad Steam Input ignores is unheard.
- **A listen socket closing with its last connection** may cut that connection's
  linger, risking the sealed session end. Unverified.
- Low: the session end is told from a snapshot by an unauthenticated channel
  label (dispatch on the payload's tag); `Host` reports a lost link a tick late.
- Nits: an XInput slot keeps its verdict if pads swap between polls;
  `SteamOSHandheld` maps to `Generic`; `SteamCloudStorage` does not count lossy
  names; `SteamTransport`'s private reads rely on the caller's thread check.
