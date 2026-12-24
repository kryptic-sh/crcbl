# Editor: ragdoll rig editing and the drop preview

2026-10-13

None of this is requested.

- A body's axis has no viewport handle; it is an inspector row only. A joint is
  drawn and clicked at `JOINT_RADIUS` whatever the rig's size.
- The listed-pairs drop-down holds every pair of bodies, long for a humanoid.
- Nothing refuses a rig edit or Shift+G in play mode, where every scene edit is
  refused (read off `apps/editor/src/app.rs`, not run).
- Rig undo lasts as long as the editor, steps over edits made outside it, and
  its buttons appear a frame late.
- The preview's solids stand still and are read when G is pressed. The selected
  mesh's bodies still draw at rest beside the falling ones.
- A skinned asset deforms only its first skin, and plays no clip.
- Nothing reads the drawn frame back (rig lines, drop preview, local and world
  gizmos, the asset drag preview), and nobody has looked at one on a device.
- Pane dragging is deferred: nothing asked for it.

The editor profile and the missing rows are in
[joint limits](ragdoll-joint-limit-leftovers.md).
