# Steam: the game-server API and shipping support

2026-09-23

- **Slice 13, deferred** until a dedicated server wants Steam (EW is a listen
  server; `towers --serve` uses no Steam). Then pick: a `game_server` module
  sharing the loader, or a `crcbl-steam-server` crate over a shared loader. It
  needs its own init and handshake, pipe and one-live guard, `ISteamGameServer`,
  stats, sockets and the server browser, tests over a two-pipe fake, and a
  headless Linux logon seen in a server query under 480.
- **Shipping support, not started** (a game's app id and depots are its own):
  the redistributable beside the executable (re-signed in a macOS `Frameworks`),
  a check that no build carries `steam_appid.txt`, Linux builds in the Steam
  Runtime or EW's way (`cargo zigbuild` for glibc 2.31 with an `objdump -T`
  gate), `relaunch_via_steam` in release, and the macOS overlay entitlement
  answered.
