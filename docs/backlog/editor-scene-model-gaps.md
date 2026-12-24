# Editor: vocabulary, placement and multi-selection gaps

2026-08-27

Design and decisions are in [the editor notes](../notes/editor.md).

- **A component type is linked at build time** (`apps/editor/src/scene.rs`'s
  `vocabulary`): a run-time vocabulary needs `linkme` or `inventory`, a new
  dependency the owner left alone (2026-09-25).
- **Two placing components on one entity** place it by the first in name order
  and nothing reports the other; refusing the second attach is open again, or a
  check reporting the disagreement.
- The add list groups other games' systems but cannot hide or collapse them.
- An emptied system cannot be unlisted from the UI (`UnlistSystem` has no
  button); a new entity sits at its component's `Default`, not in view, since
  `Placement` only reads.
- **Several selected:** scale and rotate are refused (each about its centre, or
  the group about the pivot, is undecided); the inspector edits the primary
  alone; no Shift click or marquee in the viewport.
- **Validation:** a failing component refuses every write until fixed, two bad
  fields need a batch; `Registry::problems` rereads every chunk, unmeasured.
- Untested: `EditError::Remove`, a linked `sys/` directory followed by a save's
  removal, a selection over collapsed systems.
