# The editor in a browser was never examined

2026-08-27

Stage 10 listed an editor-in-browser smoke test as a stretch that should mostly
work by construction. `apps/editor` is native only (no `web.rs`, no demo under
`web/demos`). Four things are native-shaped: the asset browser's directory walk,
OS drag and drop, `crcbl import`, and the polled file watch. A browser editor
needs a picker or OPFS, `DataTransfer` drops, an import step that runs
somewhere, and polling or no reload, then a `web/demos` entry and a gate run.
