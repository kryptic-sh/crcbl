# Served scenes: what the edit server and a joined editor lack

2026-10-05

Decisions are in `crcbl::scene_edit`'s `serve`, `route` and `follow` module
docs.

- **The editor's own documents are not served**: that needs an `EditServer` over
  its document and a decision on what the window shows.
- The author of an entry is only on the notice, not in the undo log or the
  editor; there is no presence (others' selections and cursors).
- Play, stop and save are not protocol operations, and an edit through
  `EditServer::document_mut` reaches no follower.
- One scene per server; a host holds each fetch stream's scene whole.
- A joined editor does not know the served asset root (use `--assets`), and a
  server that never answers leaves "Joining" up.
- A panel field drag and a paste while joined, and the browser build's refusal,
  are untested; the joined-editor tests serve in process (`EditServer`), never
  from the `crcbl` binary.
