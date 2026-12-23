# Networking and storage copies: unpriced candidates

2026-09-17

[Parked](perf-review-parked.md). Keep bytes, tick identity, replay and MAC
checks and error precedence.

- `Client::send_input` clones `pending_input`, and prepares it even with no
  session to send it.
- Server and client copy the opened payload with `to_vec` before decoding.
- `decode_client_to_server` copies the field before rejecting trailing bytes
  (679 ns against 7.5 ns for a rejected 60 KiB command, malformed input only:
  nothing a frame would show).
- Snapshot building (`collect_systems` in `crcbl-server`'s `peer.rs`) collects
  inspector statistics with owned names to use only the counts; a count-only
  prepass probed at about 4 to 5 times less at 128 systems. Keep the callback
  order (an earlier `replicate` may change a later count).
- `Client::interpolate` builds and sorts an owned vector (breakout's one
  caller).
- `ConditionSimulator::drain_pending` removes messages one by one; its clone on
  forward is needed for a refused send.
- `opfs.rs`'s `frame` and its verifier concatenate header and payload before
  hashing; a streaming SHA-256 would remove the copy.
- Replay encoding leaves `MIN_ENTRY_SIZE` per entry unreserved, and save
  encoding the checksum.
- `FileTransport` copies each entry's payload on open and again in `recv`.
- Hash and authentication stack high-water bounds, worker-side persistence and
  real packet mixes are unverified; do not shrink worker stacks on the current
  evidence.
