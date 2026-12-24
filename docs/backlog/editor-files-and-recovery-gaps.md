# Editor: paths, save-as and recovery gaps

2026-10-03

- The path line is a bare field: no completion, listing or recent files, and a
  toolbar click commits it. The in-UI browser over `AssetSource::list` decided
  for file dialogs ([editor notes](../notes/editor.md)) is unbuilt; a browser
  build could list its OPFS storage, and served assets only from a manifest.
- **No Revert command:** `Document::revert` is reached only through the bar a
  save over files changed on disk puts up.
- Save-as leaves the old directory as an unowned scene; a moved asset root can
  leave placeholders. A recovered scene's offered old directory is refused while
  it holds the scene's files.
- A run ending on its frame budget writes no recovery copy (by decision).
- A recovered copy that would not be removed is only logged; the recovery bar's
  keys answer for the newest copy; the autosave runs on the frame clock, so a
  hung frame stops it.
- Untested: two processes in a committed test, the default
  `<temp>/crcbl-editor-recovery/`, and each backend's close hold.
