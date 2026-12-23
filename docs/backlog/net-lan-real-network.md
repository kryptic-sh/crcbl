# LAN discovery and lobbies: never run between two machines

2026-10-03

`crcbl_net::udp::discovery`, `crcbl::lan` and its `lobby` are built; every test
is one process on loopback.

- **Not run:** two processes, two machines, a real broadcast query or a Windows
  firewall prompt; the sandbox's lobby windowed. Manual check: `towers --host`
  or a `sandbox` picking HOST on one machine, a second machine (and the same
  one) browsing; both join, and F3's "lan" section shows the session.
- **One announcer per machine** on `DISCOVERY_PORT`, since `std` cannot share
  the port ([dependency calls](dependency-calls.md)). Link-local multicast has
  the same limit and is not sent; one interface only; no IPv6.
- The announce carries no game, mode or password flag (add with the lobby that
  shows them, as a `DISCOVERY_VERSION` bump). A host name passes bidi overrides
  and look-alike characters, so UI must treat it as untrusted.
- The sandbox's lobby has no join timeout of its own (a host that accepts the
  link and never finishes the handshake is untested).
- The sandbox's client cannot show the host's player count: its "players" system
  replicates no rows.
- With the lobby up, `Sandbox::key_event` returns before `SteamLink`'s; only a
  `--features steam` run by hand would notice that going.
