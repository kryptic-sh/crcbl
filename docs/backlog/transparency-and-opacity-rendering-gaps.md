# Transparent windows and opacity groups: rendering gaps

2026-10-17

- `ViewBackground::Transparent` writes straight colour beside coverage alpha,
  which is premultiplied only where alpha is zero or one, and an empty pixel
  holds no fog light: water's edge fade and partial-alpha materials composite
  too bright in a transparent window. A premultiplied forward output is what a
  transparent 3D window needs; nobody has asked.
- An opaque window is asked for `CompositeAlpha::Opaque` without checking the
  surface offers it, and `crcbl-vk` adds `Opaque` only to an empty list, so on a
  driver offering only `Inherit` the swapchain would be refused.
- WebGPU has never drawn an opacity group (`DrawList::push_opacity`): no browser
  gate draws one, so the `Rgba16Float` layer and premultiplied pipeline are
  unexercised there.
- Each group clears a layer the size of the target; a bounds-sized one needs an
  offset in `ui.slang`. Worth it only if a profile shows it.
- `Menu::render_art` copies image commands one at a time through
  `DrawList::push_command` and would lose a group a menu stylesheet set; no
  shipped menu sets `opacity`.
- Wayland windows that are not transparent declare no opaque region, which
  compositors use to skip blending.
