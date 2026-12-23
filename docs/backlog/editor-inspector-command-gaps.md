# Editor: inspector fields, variants and the undo test

2026-10-01

- **A variant switch** starts fields at `Default` (a `#[reflect(default)]`
  attribute waits on a component that needs one); variants have no label
  (`#[reflect(name)]` on one is silently ignored).
- **Field copy** takes one leaf, not a whole `position` (it would need the
  codec's own text); an `f32` leaf copies at `f64` precision; an override must
  call `FieldRow::locate` to be copyable.
- Scene load and save have no markers in the undo log; the author of an entry is
  not recorded.
- **The undo property test** does not drive the inspector's widgets, play mode
  or a save into the scene's own directory. A drag pressed the frame after a
  release was seen to end where it began, not investigated.
