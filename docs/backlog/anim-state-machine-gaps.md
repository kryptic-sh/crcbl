# Animation state machine and debug tools: what is deferred

2026-10-06

`crcbl_anim::machine` is built; its decisions are in the module docs, and
`apps/puppet` consumes it.

- **Hot reload** of the RON asset, remapping a live state by name (needs an
  asset reload path; puppet compiles the asset in).
- **No transition interruption**: a trigger set mid-fade waits.
- **Replication and save:** `MachineState` has no `serde` and is not a
  component, and clients do not interpolate between replicated states.
- **The server strip:** the server holds full `Clip`s, though `Machine::new`'s
  lookup is the seam ([the cook](anim-cook-and-golden-poses.md)).
- **Determinism** is proven in `tests/machine.rs` and puppet, not on the
  `crcbl sim` harness.
- Below the walk stop the walk keeps its own cadence, so feet skate.
- **Blend layers:** per-bone masks, additive layers, a 2D directional blend
  space. **Post ops:** sockets and attachments, look-at. Full-body IK is not
  planned.
- **Debug tools:** beyond viewer's skeleton overlay there is no clip scrubber,
  blend-weight inspector, state-machine live view, editor panel or
  `crcbl anim dump` (needs the cook).
