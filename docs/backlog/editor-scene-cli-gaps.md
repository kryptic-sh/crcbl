# `crcbl scene` and `crcbl edit`: what the CLI cannot do

2026-10-05

Decisions are in the module docs of `scene_args.rs`, `serve_cmd.rs`,
`scene_edit/history.rs` and `lock.rs`.

- **No CLI client** (`scene <verb> --remote <addr>`): it would follow a copy and
  send the command.
- **The served console** has no command to overwrite a `scene.ron` changed on
  disk ([hot reload](assets-hot-reload-gaps.md) does not watch it), and no JSON
  status stream; Ctrl+C ends it without telling clients.
- **No stdin commands** (`crcbl scene <DIR> -`) or `paste -`.
- **Verbs the document has and the CLI lacks:** rename, attach, detach, list and
  unlist, duplicate, variant switch, environment.
- **No ragdoll rig editing:** `<asset>.ragdoll.ron` is written by the editor
  alone (its inspector and Shift+G); `crates/crcbl-cli` names no `RagdollDesc`,
  against rule 7 of [the design notes](../notes/design.md).
- **Only the editor's vocabulary**: a `crcbl new` game's components are unknown;
  it takes the game's binary serving the verbs.
- **The scripted zero-GUI session** waits on `import --out`
  ([bake](assets-bake-and-cooked-mesh.md)) and on `screenshot` and `sim` taking
  a scene directory.

Untested: breakout's and puppet's scenes, `query` on a list field through the
binary, `--lan` and the loopback default's mutation, two servers, a link
dropping mid-fetch, a scene near `MAX_SCENE_BYTES` over UDP, a lossy link or a
drag between machines, two editor processes, and the changed-on-disk question
after a new scene. The fuzz seeds were replayed, not run under libFuzzer there;
CI's decoder fuzz job runs it.
