# Editor — records

Records kept so they are not re-derived: decisions and their reasons,
measurements, and ideas considered and declined. Open work lives in
[the backlog](../backlog/README.md).

## What the deleted 08-editor plan left behind (2026-12-24)

Topic 8 was `apps/editor`, a client of the engine that opens a scene, moves
things, edits properties, saves and plays. It is built. The document it edits is
`crcbl::scene_edit`, shared with `crcbl scene`, `crcbl edit` and the edit
server, and the commands and undo log are `crcbl_scene::edit`; those modules'
docs carry the detail. What is left open is in the backlog:

- [vocabulary, placement and multi-selection](../backlog/editor-scene-model-gaps.md)
- [viewport, gizmo and layout](../backlog/editor-viewport-and-gizmo-gaps.md)
- [paths, save-as and recovery](../backlog/editor-files-and-recovery-gaps.md)
- [inspector fields, variants and the undo test](../backlog/editor-inspector-command-gaps.md)
- [play mode and scene physics](../backlog/editor-play-and-physics-gaps.md)
- [asset browser and meshes](../backlog/editor-asset-browser-gaps.md)
- [served scenes](../backlog/editor-served-scene-gaps.md) and
  [the CLI](../backlog/editor-scene-cli-gaps.md)
- [ragdoll rigs and the drop preview](../backlog/editor-rig-and-drop-preview-gaps.md)

Code still cites the plan's first slice (`apps/editor/src/keys.rs`,
`apps/editor/tests/vocabularies.rs`): slice 1 was the first tool, which loaded
breakout's board, picked, nudged, undid and saved.

### Shape

- **Every scene edit is a command value** (the user, 2026-09-16), applied
  in-process or routed over the transport. The command set is the editor's API,
  which the GUI, `crcbl scene` and a joined editor all drive, and what a carrier
  adds is transport, not a second vocabulary
  ([the verbs the CLI lacks](../backlog/editor-scene-cli-gaps.md)). **Ragdoll
  rig editing is the exception to "nothing editor-side may be GUI-only"**: it
  rewrites the asset's `<asset>.ragdoll.ron` from the editor alone, outside the
  command set and the scene's history, and the CLI cannot do it
  ([tooling notes](tooling.md), _Editor rig editing: decided (2026-10-13)_).
- **The editor is a native target.** A browser editor was never examined
  ([why it is not a given](../backlog/editor-in-browser.md)).
- **It depends on the facade `crcbl` and on no backend crate**, which is the
  proof that the engine's API is enough to build a tool.
- **Every editor need is met by engine commands and systems a game could use**;
  an editor-only engine API is a design smell.
- **A component's editable fields come from `#[derive(Reflect)]`** (2026-09-16),
  checked at compile time; the proc-macro dependencies the derive needs were
  approved for it (the root `Cargo.toml` says which).
- **Component types are linked at build time**: `chunk_of::<T>` is typed, so a
  build opens the vocabularies compiled into it, through
  `crcbl::registry::Registry`.

### Commands, the undo log and the dirty marker

- **One global history, not one per client** (2026-07-27): an undo takes back
  the most recent scene edit whoever made it. A command that no longer fits the
  state, such as one naming a deleted entity, fails with a reason instead of
  resurrecting it, and conflicting property sets are last-writer-wins.
- **One gesture is one undo entry** (2026-10-03): a drag's writes merge whatever
  leaves they name, and a drag that ends where it began records nothing and
  **keeps the redo above it**, the truncated entries being held until the next
  push.
- **The saved state is an entry, not a position** (2026-10-03): each entry has
  an id no other has had, and the document is clean only while the log stands on
  the id the save was taken at. Comparing positions read "clean" after save,
  undo and a different edit.
- **A new entity starts at its component's `Default`**, which `register`
  requires, so a component a tool cannot make fails to compile. Copying another
  entity's row was declined: it ties a new component to whichever entity comes
  first.
- **A test of undo cannot compare `World::hash_state`** (2026-09-30): it folds
  in each `Entity`'s bits, which an undone delete changes. State is compared by
  `SceneEntityId`. `apps/editor/src/document/undo_property_tests.rs` is the
  property test and its module docs the specification.

### The scene model

- **One entity may sit in several systems**, keyed by the shared `SceneEntityId`
  across chunk files; an id twice in one chunk is refused. The first system in
  name order whose `Placement` answers places it: name order is the same in
  every scene and tool of one vocabulary, where manifest or registration order
  would not be.
- **Attach offers every registered system**, the manifest's first and then each
  game's, and attaching to an unlisted one lists it in the same undo entry.
  Detaching a system's last entity leaves it listed (unlisting is explicit), and
  detaching an entity's last component is refused, not turned into a delete: the
  inverse would then have two shapes.
- **Names live in an optional `names.ron`** that the header declares
  (`names: true`), so unnamed scenes stay byte-identical and a browser build
  that seeds files one by one cannot lose names silently. A duplicate is
  unnamed, and a paste keeps a name only while nothing bears it.
- **Rotation is an optional unit quaternion** on the placing components whose
  games honour it (the editor's `Block`, `scene_mesh::Mesh`), left out while
  exactly the identity. Quaternion rather than Euler angles, which spell one
  orientation several ways; **refused rather than normalised** on load beyond
  `ROTATION_TOLERANCE`, since normalising would save numbers nobody wrote. The
  inspector's angles are a view only.
- **`Placement` returns an oriented box**, and picking, drawing and outlines use
  it. It has no unturned default, so each impl states the turn it answers.
- **One validation rule per component** (`crcbl::registry::Validate`), held at
  every edit (the whole command is put back) and by the next load. A save
  reports what fails it, and what the whole-scene rules (`Registry::check`, such
  as towers' path) refuse, **and writes anyway**, because authoring passes
  through layouts a game would refuse (`scene_edit`'s `validation` module docs).
- **A body is a component**, `scene_physics::Body` (kind, mass, friction,
  restitution), in the umbrella so that `crcbl-phys` gains no dependency. Its
  shape is the entity's placement box; static and kinematic bodies collide and
  do not move.
- **A mesh is a component**, `scene_mesh::Mesh` (an asset key, a position and an
  optional rotation). The key is checked at load (relative, no `..`, a glTF
  extension); its box is measured from the asset and never saved; a missing or
  broken asset is a placeholder box and a named problem.
- **A save removes the chunks the scene stopped owning**, and only files its
  opened manifest or an earlier save owned. A save into any other directory is a
  copy that removes nothing and refuses to overwrite.

### Play mode

- **Play snapshots the scene's files to memory and Stop reloads them** through
  the load path `Document::open` uses, keeping the log, the selection and the id
  high-water mark. Per-system `World` snapshots were declined (2026-09-16): a
  system that forgets one loses state silently.
- **Every scene edit and save is refused while playing or paused**: saving a
  played state is a footgun.
- **A game registers a module factory beside its components**
  (`Registry::module`), keyed by a system, so that only the scene's own game
  ticks. The factory reads the snapshot and may refuse it. What it spawns is a
  **runtime component**: drawn, never listed or saved, which the missing codec
  guarantees. Drawing every entity that has a placement was declined, since it
  would make a game register its runtime things as scene components.
- **The editor takes part through the game's own commands** (2026-10-03): a
  vocabulary registers named actions and an encoder to the game's command bytes
  (`Registry::play_controls`), and the game validates them as any client's. A
  bespoke panel per game was declined. Status and refusals are functions of the
  world the module plays in; a `GameModule::status` method was declined, since
  the module trait is the engine's seam with every game, its server and its wasm
  binding.
- **A runtime system takes clicks only where a game's action picks from it**, or
  creeps and bolts would take clicks meant for the plots under them.
- **A command sent while paused waits for the tick after resume**, as a server's
  queue holds a frame, and a game's untaken refusals are bounded and counted
  rather than cleared.
- **A dynamic body turns only where its placing component has a `rotation`** to
  show it; the simulation writes position and rotation back into the component.

### The viewport, picking and gizmos

- **The pane is a rendered view that a UI rectangle samples** (2026-09-30), and
  it is the renderer's primary camera: a second view would leave the primary
  drawing a picture nobody sees. A full-window draw under a hole in the panels
  was declined, since it cannot show two views. Docking is splitters only until
  a second panel competes for a slot.
- **Gizmos are drawn in the pane's screen space** (2026-09-30), on top, a
  constant size, and hit tested in the pixels they are drawn in. The debug draw
  layer is lines only, depth tested and exposed with the scene, so it was not
  used ([rendering notes](rendering.md), _What the deleted 18-render-features
  plan left behind_).
- **Picking is by collider**: only entities with a box pick. Mesh-precise GPU
  picking waits until after the MVP; the box is enough until then.
- **Unchanged instances are not republished** (`apps/editor/src/app/instances`),
  so a still scene is quiet. Measured 2026-09-18, release, 550 frames at 960x720
  with 500 timed, p50 in ms, eager against filtered: 0.287 and 0.283 against
  0.252 and 0.249 on the default scene of 4 entities; 0.270 and 0.268 against
  0.229 and 0.228 on 1024. CPU-side frame times, not isolated GPU ones.

### Selection

The document holds an ordered set whose last entry is the **primary**; it is not
in the undo log. A translate acts on all of it, its handles at the **bounds
centre** of the selection (the primary's centre would put them at one end of a
wide selection, and the mean of centres drifts to a cluster). Delete, duplicate
and paste take the whole set as one undo entry each, and copy takes the whole
set; the inspector edits the primary and says so. **Scale and rotate stay
single-entity**: each about its own centre or the group about the pivot is a
choice not yet taken.

### Files, unsaved work and recovery

- **A chunk file changed on disk is reloaded by a polled watch**, or asked about
  over unsaved edits (`apps/editor/src/app/watch.rs`;
  [tooling notes](tooling.md), _Hot reload is dev-only_).
- **Unsaved changes are confirmed inside the editor**, by a bar, not an OS
  dialog, and the window's close is held while it asks.
- **Save-as makes the directory the document's origin**, refusing one that
  already holds a file it would write. A scene still called `untitled` takes the
  directory's name; one with a name keeps it.
- **File dialogs are to be an in-UI browser over `AssetSource::list`**, the same
  on every backend (2026-09-30), with no native dialog dependency. Not built:
  today a directory is typed.
- **Recovery is offered, never forced**: a bar lists the newest copies at start,
  and nothing under it is held. A recovered copy opens unowned and dirty, so it
  is never written back over itself, and it is removed once saved elsewhere. Its
  recorded origin and asset root are read **untrusted**.
- **Autosave writes the authored scene while dirty**, one slot per session, new
  copy before old removed, every `editor.autosave.interval`.
- **A live session's copy is marked by a lock, not a process id**: the standard
  library cannot ask whether a process runs, ids are reused, and the OS releases
  a lock however its process ends. A marker that cannot be checked counts as
  held. Every removal is of a computed, checked path, never a pattern.
- **A headless run without `--recovery` keeps no copies**, so that a test or a
  CI job never reaches into a person's.
- **One program writes a scene at a time**: `DIR/.crcbl-lock` under the same
  mechanism. A held scene is refused, not waited on, and a save over files
  changed without the lock asks: Overwrite, Reload or Cancel. Reload is one
  entry of the history, so Ctrl+Z brings the edits back.

### Served scenes and the CLI

- **Any admitted peer may edit**; undo and redo are operations on the one
  history; other clients follow by the edit notices, not by replication.
  `crcbl::scene_edit`'s `serve`, `follow` and `route` module docs hold the
  reasons.
- **A joined editor applies no scene edit itself**: it sends the operation and
  shows it when the notice returns, a round trip later. Applying first would
  need reconciling, and would undo local edits when another client's notice
  landed between them.
- **Edits faster than the round trip compose**: a nudge is sent as an offset,
  and a spawn under a stand-in id the server replaces. Per-client id ranges and
  a client-side overlay of unacknowledged edits were declined.
- **A drag's gesture travels in the request and the notice, not in the
  operation**, so the history file and the wire version did not change.
- **`crcbl edit --serve` listens on loopback unless `--lan`**.

### The dogfood pass

**A scripted, test-driven authoring counts as "authored in the editor"** (the
owner, 2026-10-04) when every edit goes through the editor's own entry points
and the files are written by its save; hand-written scene text does not count.
The test is the reproducible evidence, and it keeps the shipped field
byte-identical. `apps/editor/src/app/tests/towers_field.rs` authors towers'
whole field from an empty scene and matches `field.scn/` byte for byte.

### Exit criteria

All met, headlessly; nobody has looked at the editor on a device.

- Empty scene to mesh, gizmo, property, save, reopen, play and stop with no text
  editor: `apps/editor/src/app/tests/exit_criterion.rs`.
- Undo and redo correct across every command: the property test above
  ([what it does not drive](../backlog/editor-inspector-command-gaps.md)).
- A scene changed from the CLI opens in the editor with its history:
  `crates/crcbl-cli/tests/scene.rs` and `apps/editor/src/app/tests/history.rs`.

### Not in the MVP editor

Multi-scene and prefab editing, a material editor, animation tools, terrain, a
build or export wizard, and multi-entity scale or rotate.
