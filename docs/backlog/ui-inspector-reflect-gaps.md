# Inspector and `crcbl-reflect`: what they cannot do

2026-09-25

- **Shapes:** no `Vec<T>`, `Option<T>` or map support, so no list resize,
  reorder, reset-to-default, multi-select or field copy and paste.
- **Types:** no `Vec4`, `Quat` or `Vec3A` (one SIMD register, no `&mut f32`; a
  by-value accessor and an Euler override would close it), no `Handle<T>` or
  `Entity` (the arrow would put `crcbl-reflect` under `crcbl-core`), no `i128`,
  `u128` or `char`.
- **Ranges:** only a `Kind::List` inherits its parent's range and step, so a
  range on a nested struct (a `DVec3`) is dropped; `Reflect::set` does not
  enforce `range` or `step`; attribute values must be literals.
- `Overrides` is a linear scan and not `Send + Sync`; a generic type gets no
  named-field assertion.
- **The console and reflect value types stay apart** (decided 2026-09-25):
  `crcbl_console::Value::Float` is `f32`, reflect's is `f64`. Merge when an
  editor wants console bindings over reflected fields.
- The inspector golden's component is a hand copy of `apps/puppet`'s `Surface`;
  nothing checks they agree.
- Untested: an inspector inside a scroll container, `Ui::enabled` over
  non-boolean leaves or overrides, nesting past three levels, a parsed font, a
  long list, an override that builds nothing.
