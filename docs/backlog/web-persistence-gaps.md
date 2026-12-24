# Browser storage: no IndexedDB fallback, quota or durable write

2026-08-27

- **No IndexedDB fallback**, so a browser without OPFS gets no persistence. The
  wasm side queues `(name, bytes)` records a shim could satisfy; no shim does,
  and `OpfsEnvironment` cannot express the choice. `localStorage` is refused.
- **No quota reading**: `navigator.storage.estimate()` is not surfaced, so a
  full disk is learned from a failed write.
- **A write that returned `Ok` may not survive the tab closing** (OPFS has no
  rename). Never carry a native atomicity test to the browser.
- The browser gate reads shard's save back after a reload, not towers', nor
  towers' save on a page's close (`pagehide` draining the write
  `HostedGame::exiting` queued).
- **No page has run with no store** (`SaveState::Nowhere`, the screen's only way
  to say settings will not persist): every demo installs one. A query parameter
  the options shim reads, skipping `restoreOpfs`, would reach it.
