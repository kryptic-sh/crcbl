# Steam: nothing has run against a real client

2026-09-23

Every slice but 13 is built. The procedure, exit bar per slice and risks R1–R10
are in [the backends notes](../backends.md)
([Steam](../backends.md#what-the-deleted-steam-plan-left-behind-2026-09-24)).
App 480 permanently; what it cannot carry is recorded as untestable.

- **The drift gate has read only the Steamworks.NET mirror** (`ba71581f`, 1.65),
  never Valve's SDK zip.
- **`smoke.rs` never passed.** Windows with an older game's DLL stops at
  `SteamApps_v009`; on the Linux laptop the client's own `libsteam_api.so`
  resolved everything and answered `NoSteamClient` (2026-10-24). macOS not run;
  the missing-`steam_appid.txt` message unseen.
- **Manual steps unrun for every slice**: overlay pause, the four join paths,
  friends and avatars, `net_smoke` across two machines and NAT, `cloud_smoke`,
  voice, `stats_smoke`, pads on the Deck and each OS (and whether 480 honours
  the action manifest), keyboards and glyphs, screenshots and timeline,
  ownership and Remote Play, both ticket verdicts, Workshop, inventory.
- The `pack(4)` layouts came from MinGW, not a Linux or macOS compiler;
  `linuxarm64` has no machine.
- Whether Steam's virtual pad reports Valve's vendor through ordinal 108 is
  SDL's experience only (kept as decided 2026-09-23; fallback
  `GetGamepadIndexForController`).
