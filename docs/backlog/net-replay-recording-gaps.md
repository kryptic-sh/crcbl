# Replay recording: what it misses and cannot reproduce

2026-10-03

`--record` streams inputs and hashes only; the output a viewer plays is not
recorded (the host has no encoded tick output to hand over, and the delta chain
is unbuilt), and a recording started mid-session needs a host rebuilt at that
tick.

- **Durability:** nothing is synced per tick; a live spool can be recovered; a
  torn flush leaves bytes a recovery reads as a record (a CRC catches it but for
  one in 2^32), which truncating on a failed write would close.
- **Edges:** a catch-up update hashes its last tick only; `shutdown`'s `Ended`
  changes land in no tick; `Recorder::start` drops an existing peer record.
- A module cannot tell a lost peer from a quiet one (`PeerInputs` could say).
- **Re-simulation** does not replay what a game does on `Host::events`, and
  `crcbl replay` and `crcbl sim` cannot re-simulate (no game host).
- Recording cost was measured on towers only, one machine; a large world's hash
  and a UDP session are unmeasured.
- The fuzz crate's `decoder` bin does not link under MSVC (`/include:main` links
  it); only CI fuzzes. Untested: the move over the path failing, a file
  appearing mid-recover, spool removal or output failing, the roster's expiry
  and shutdown ends.
