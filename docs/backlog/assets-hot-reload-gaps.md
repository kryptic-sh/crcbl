# Hot reload: shaders, headers and the pages' rough edges

2026-10-06

The watch, per-chunk scene reload and texture reload are built (decisions in
`crcbl_assets::watch`, `scene_edit`'s `reload` and `apps/editor`'s
`app/watch.rs` docs).

- **No shader reload:** Slang compiled at run time and pipelines keyed by shader
  hash.
- A texture reload uploads the whole page and waits for the device; one missing
  or broken at open is refused ("re-export"); only glTF images beside a document
  reload (not `.glb`, sprites, UI atlases or grass cards).
- **The header is not watched:** a manifest change needs a restart, `env.ron`
  and `names.ron` are not watched either.
- A chunk changed as the watch starts afresh is missed until it changes again; a
  reload too long for one notice reaches no copy until the next;
  `Ui::poll_stylesheets` keeps its own poll with no settle.

Untested: WebGPU (no browser caller), a writer pausing longer than `SETTLE`, the
watch in a window, a change held by another question or a gizmo drag,
`Document::revert`'s rollback and the viewer's partial-replace rollback.
