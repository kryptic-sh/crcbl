# Files into modules: the libraries

**Status:** planned 2026-12-23, on the owner's request. Nothing is done; it is
queued in the frame's order. The frame is [file splits](file-splits.md). The
rules are in `AGENTS.md`.

The area is every crate under `crates/` that no other area holds: anim, assets,
audio, console, core, ecs, error, font, golden, greybox, image, input,
inventory, jobs, mixer, nav, net, notify, phys, profile, ragdoll, rand, reflect,
scene, spawn, sprite, steam, store, ui, vfx, water and wind.

## What was read

- **In full, comments removed:** the nine files the frame lists past a limit,
  and `crates/crcbl-steam/src/testing.rs`, which is test code: it and the files
  under it are declared under a `cfg(all(test, …))` that spans several lines.
- **In full:** the body of every function over 100 lines in the production code
  of these crates.
- **By item list, with sizes:** the other files over 1,000 production lines, and
  those from 800 to 999.
- **Not read:** files under 800 production lines, so none of them has been
  checked for a second responsibility; and test code, apart from the tests named
  under "What proves it".
- Nothing was built or run.

## The files past 1,500 lines

Every new name below is a child module of the file it comes from, so `style`
under `menu.rs` is `menu/style.rs`. What a table does not name stays. Line
figures are each item's span with its docs, rounded.

Unless a row says otherwise, the type (`Menu`, `PhysicsWorld`, `Ui` and so on)
stays in the parent, so its private fields are seen by every child. What moves
needs more: each private field, method or free function that the parent or a
sibling still uses becomes `pub(super)`. That takes in `ResolvedFilter::mask`,
the menu's `Setup`, `ListView` and `BuiltMenu`, and jpeg's `Component`, `Frame`
and `Tables`. An item that is already `pub(super)` loses reach one level down
and needs `pub(in …)`: `Joints::prepare` and svg's `Viewport`. The parent
re-exports every public item it gave up, so no path outside the crate changes.

### `crates/crcbl-ui/src/menu.rs` (2,661 / 2,483): split

| New module | Holds                                                                                                                | About lines |
| ---------- | -------------------------------------------------------------------------------------------------------------------- | ----------: |
| `style`    | `MenuSkin`, `MenuStyle`, the insets, `scaled`                                                                        |         250 |
| `item`     | `Slider`, `Cycler`, the chevrons, `MenuItemKind`, `MenuItem`, `CaptionTone`, `Caption`                               |         310 |
| `layout`   | the layout and fitting methods, `MenuLayout`, `MenuItemLayout`, `MenuFitError`, the fit constants and their helpers  |         610 |
| `build`    | `laid_out`, `build`, `build_row`, `Setup`, `ListView`, `MenuTree`, the two thread locals, the image names, row types |         380 |
| `set`      | `MenuSet`                                                                                                            |         280 |

`Menu` keeps selection, input, sliders, cyclers, `render` and `render_art`.
`layout` then calls into `build` and nothing calls back: `Setup` and `ListView`
are the build's inputs, and `render`, which reads a `MenuLayout`, stays out of
`build`. `MenuLayout` moves to a child, and `Menu::point`, `Menu::scroll_wheel`
and `render` read its private fields from the parent: those fields become
`pub(super)`.

### `crates/crcbl-phys/src/world.rs` (2,472 / 1,484): split

| New module    | Holds                                                                                                       | About lines |
| ------------- | ----------------------------------------------------------------------------------------------------------- | ----------: |
| `filter`      | `QueryFilter`, `LayerMatch`, `ResolvedFilter`                                                               |         210 |
| `queries`     | `impl OverlapQueries`                                                                                       |         380 |
| `kernels`     | the free `*_core` and `*_hits` functions, `SweptHit`, `SweptContact`, `swept_bounds`                        |         550 |
| `own_queries` | `PhysicsWorld`'s query methods, which lend its own scratch                                                  |         430 |
| `upkeep`      | `rebuild`, `ensure_bvh`, `invalidate_bvh`, `broadphase_stats`, `BroadphaseStats`, the counters and measures |         180 |

The colliders (add, set, remove, layers, triggers) stay, as do `QueryScratch`,
the `OverlapQueries` struct (the sweep kernels take it), `slot_of_in` and
`id_for_slot_in`: taken out, they would make `filter`, `kernels` and `queries`
import each other. The `mod` lines with a `#[path]` stay. `arc_sweep`,
`candidate_sweeps` and `capsule_sweep` take their helpers through `super::`, so
the parent imports back `ResolvedFilter`, `SweptContact`, `SweptHit`,
`keep_closest`, `sweep_order` and each `*_hits` and `*_core` function they name.

### `crates/crcbl-ui/src/draw_list.rs` (2,124 / 0): split

| New module  | Holds                                                                                                            | About lines |
| ----------- | ---------------------------------------------------------------------------------------------------------------- | ----------: |
| `vertex`    | `Vertex2d` with its two `unsafe impl`s, `Primitive`, `ClipRect`                                                  |         180 |
| `command`   | `DrawCommand`, `OpacityGroup`, `CornerRadii`, `Border`                                                           |         340 |
| `triangles` | the `to_triangles` methods, `resolve_color_glyphs`, `expand`, `bounds`, `ColorGlyphs`, `Triangles` and run types |         570 |
| `shapes`    | the `push_*` functions, `quad_corners`                                                                           |         100 |

`DrawList`, its recording methods and the two underflow errors stay.

### `crates/crcbl-scene/src/gltf_import.rs` (1,944 / 0): split

| New module  | Holds                                                                                              | About lines |
| ----------- | -------------------------------------------------------------------------------------------------- | ----------: |
| `model`     | `GltfScene` and the types it hands out, with their accessors                                       |         750 |
| `source`    | `parse`, `parse_without_animations`, `uri_parent`, `uri_sibling`, `resolve_buffers`, `read_images` |         230 |
| `report`    | the two `warn_*` functions, `REPORTED`, `first_report`, `IMPLEMENTED_EXTENSIONS`                   |         180 |
| `materials` | `emissive_radiance`, `slot`, `texture_has_an_image`, and what the cut of `build` takes             |          50 |
| `geometry`  | `read_primitive`, `read_skins`, `read_nodes`, `local_transform`, `read_msft_lod`, `flatten`        |         270 |

`import_gltf`, `build` and the test-only `break_triangle_list` stay. `model`'s
types are built by `build` and the readers, so their fields become `pub(super)`.
The `tests` module stays `pub(crate)`: `gltf_render`'s tests use its fixtures.

### `crates/crcbl-phys/src/system.rs` (1,834 / 1,353): split

| New module     | Holds                                                                                      | About lines |
| -------------- | ------------------------------------------------------------------------------------------ | ----------: |
| `sets`         | `BodyId`, `BodySet`, `BodyRecord`, `StaticSet`, `AwakeSet`                                 |          90 |
| `queries`      | `EntityOverlapQueries`, `entity_for_in`, the system's ray, sweep and overlap methods       |         420 |
| `step`         | `step`, `step_timed`, `step_with_clock`, `step_contacts`, `apply_forces`, `sync_colliders` |         220 |
| `system_trait` | the whole `impl SystemTrait`, with `hash_state` and `replicate`                            |         170 |

Bodies and colliders stay, as does `canonical_bits`, which `contact` also uses.
`sets` types are `pub(crate)` today and stay reachable at `crate::system::`. The
order of bytes in `hash_state` and `replicate` is a contract.

### `crates/crcbl-input/src/lib.rs` (1,811 / 1,541): split

| New module | Holds                                                                                                                    | About lines |
| ---------- | ------------------------------------------------------------------------------------------------------------------------ | ----------: |
| `action`   | `ButtonState`, `ButtonAction`, `Axis1Action`, `Axis2Action`, `ActionValue`, `ActionKind`, `ActionDecl`, `InputTickState` |         140 |
| `binding`  | `PointerAxis`, `Modifier`, `Binding`                                                                                     |         390 |
| `error`    | `ActionMapError`                                                                                                         |          50 |
| `events`   | the device event methods of `ActionMap`: key, mouse, scroll, pointer and virtual                                         |         190 |
| `resolve`  | `resolve_matching`, `resolve_one`, `resolve_slot`                                                                        |         280 |

`ActionMap` and `ActionSlot` stay in `lib.rs`, so `context`, `trace` and
`binding_asset` keep reading their private fields. Moving them would widen those
fields to the whole crate by hand.

### `crates/crcbl-image/src/svg/render.rs` (1,715 / 0): split

| New module | Holds                                                                                                      | About lines |
| ---------- | ---------------------------------------------------------------------------------------------------------- | ----------: |
| `viewport` | `Viewport`, `view_box_transform`, `transform_box`, `union`, `units`, `fraction`, `map_rect`, box units     |         200 |
| `shapes`   | `geometry`, `shape`, `check_shape_children`                                                                |         130 |
| `painting` | `paint_geometry`, `stroke`, `apply_paint`, `paint`, `gradient`                                             |         340 |
| `coverage` | `fill_coverage`, `coverage`, `device`, `Edge`                                                              |         110 |
| `clipping` | `object_box`, `object_box_inner`, `clip`, `clip_inner`, `check_clip_child`, `effect_region`, the two masks |         330 |

The walk of the document stays. `filter`, `image`, `text` and the new modules
are siblings that call each other, so moved methods are `pub(super)`. The name
is `painting` because `paint` is already the sibling module `svg/paint`.

### `crates/crcbl-ui/src/tree/mod.rs` (1,655 / 0): split

It becomes `tree.rs` in slice L0.

| New module | Holds                                                                                                                  | About lines |
| ---------- | ---------------------------------------------------------------------------------------------------------------------- | ----------: |
| `build`    | `Span`, `KeySource`, `hash_of`, the `block*` and `span` builders, keys, `push`, `unique`, `close`, `response`, pressed |         420 |
| `frame`    | `begin_frame`, `begin_frame_with`, `resolve_pointer`                                                                   |         130 |
| `place`    | `Available`, `AvailableSpace`, `padding_box`, `layout`, `text`, `clamp_scroll`, `flatten_children`, `place*`           |         250 |
| `fonts`    | `set_image`, `register_font`, the fallback fonts, `font_for`, `face_for`                                               |         130 |

`Ui`, `FrameNode`, `Response`, scrolling and the read accessors stay. The name
is `place` because `tree/layout` exists.

### `crates/crcbl-steam/src/ffi/structs.rs` (1,564 / 584): leave

About 1,020 lines are struct declarations, a declarative list. The rest is the
`DECLS` table with `Pack` and `StructDecl`, compiled only for tests.

## The files from 1,000 to 1,500 lines

| File                                         | Sizes         | Verdict and new modules (about lines)                                                                                                                                         |
| -------------------------------------------- | ------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/crcbl-image/src/jpeg.rs`             | 1,442 / 1,144 | split: `header` (markers and segments, 220), `entropy` (`Huffman`, `Bits`, 260), `scan` (`read_scan` and block decoding, 310)                                                 |
| `crates/crcbl-scene/src/gltf_render.rs`      | 1,339 / 1,431 | split: `pages` (texture pages and image decoding, 440), `meshes` (meshes, instances, material rows, capacities, 470)                                                          |
| `crates/crcbl-phys/src/character.rs`         | 1,421 / 841   | split: `ground` (probing, settling, edges, 320), `slide` (`slide`, `try_step_up`, `sweep`, `clip_to_planes`, 350); the `#[path]` lines stay                                   |
| `crates/crcbl-phys/src/contact/mod.rs`       | 1,365 / 0     | split: `settings` (`ContactSettings`, 90), `report` (counters, times and the report types, 180), `pairs` (proxies and pair updates, 300), `collide` (130); `hash_state` stays |
| `crates/crcbl-scene/src/scn.rs`              | 1,324 / 0     | split: `ids` (`SceneEntityId`, `IdMap`, 170), `chunk` (`SystemChunk` and its codec, 390), `error` (`ScnError`, 170)                                                           |
| `crates/crcbl-ui/src/style/property.rs`      | 1,299 / 718   | split: `parsers` (single values, 210), `shorthand` (flex, font family, border, outline, border image, 280), `color` (50)                                                      |
| `crates/crcbl-audio/src/mixer.rs`            | 1,184 / 1,288 | split: `voice` (440), `bus` (80), `bank` (`SoundBank`, 80); `Mixer` stays                                                                                                     |
| `crates/crcbl-net/src/delta.rs`              | 1,066 / 1,250 | split: `baseline` (`Baseline`, `BaselineStore`, limits, 230), `wire` (encode and decode of a delta, 320)                                                                      |
| `crates/crcbl-core/src/log.rs`               | 1,208 / 503   | split: `directives` (`Filter`, `BadDirective`, parsing, 210), `captured` (test capture, 180); `PROBE_TARGET` keeps its string                                                 |
| `crates/crcbl-ui/src/tree/focus/mod.rs`      | 1,144 / 0     | split: `input` (`NavInput` and its enums, 170), `moves` (focus moves and scrolling to them, 250), `snapshot` (70)                                                             |
| `crates/crcbl-steam/src/callbacks.rs`        | 1,131 / 277   | leave: one table of callbacks, its event types and the `Pod` impls it needs                                                                                                   |
| `crates/crcbl-phys/src/broadphase.rs`        | 1,119 / 685   | leave: one BVH; `Ray`, `Segment` and `BvhHit` are what its traversals take and give                                                                                           |
| `crates/crcbl-store/src/web/opfs.rs`         | 1,114 / 571   | split: `shim` (the inline `extern "C"` module, 280), `framing` (the on-disk record frame and file names, 70)                                                                  |
| `crates/crcbl-ui/src/grid_drag/mod.rs`       | 1,080 / 0     | split: `cells` (`CellGrid`, `GridWindow`, `GridCell`, 150), `frame` (`DragFrame`, ghost and responses, 420)                                                                   |
| `crates/crcbl-ui/src/console/panel.rs`       | 1,065 / 0     | split: `build` (the tree and its probes, 310), `layout` (`ConsoleLayout`, 120)                                                                                                |
| `crates/crcbl-ui/src/font/mod.rs`            | 1,041 / 143   | split: `family` (90), `data` (`FontData`, 70), `source` (lazy loading and parsing, 180)                                                                                       |
| `crates/crcbl-phys/src/contact/joint/mod.rs` | 1,030 / 125   | split: `store` (`Joints`, its records, hash and `settings`, 460); the solver types stay                                                                                       |
| `crates/crcbl-steam/src/ffi/manifest.rs`     | 1,016 / 59    | leave: a declarative list of bound functions                                                                                                                                  |
| `crates/crcbl-phys/src/contact/solver.rs`    | 1,004 / 70    | leave: one solver                                                                                                                                                             |

## Smaller files with a second responsibility

From the item lists of the files between 800 and 999 lines.

| File                                     | Second responsibility                  | New module (about lines) |
| ---------------------------------------- | -------------------------------------- | ------------------------ |
| `crates/crcbl-sprite/src/load.rs`        | a JSON reader of its own               | `json` (300)             |
| `crates/crcbl-ui/src/font/atlas.rs`      | rasterising outlines                   | `raster` (160)           |
| `crates/crcbl-image/src/theme.rs`        | the GTK icon cache format              | `gtk_cache` (190)        |
| `crates/crcbl-store/src/save.rs`         | autosave rotation                      | `autosave` (190)         |
| `crates/crcbl-anim/src/machine/asset.rs` | the RON file forms and their resolving | `resolve` (350)          |
| `crates/crcbl-scene/src/edit.rs`         | the undo log                           | `undo` (400)             |
| `crates/crcbl-ui/src/tree/style.rs`      | the adapter to `taffy`                 | `adapter` (170)          |

The adapter is not named `taffy`: that would collide with the crate's name in
the file's own imports.

## Long functions

"Cut" names the steps that become functions. "Leave" gives the reason.

| Function (lines)                                   | Verdict and steps                                                                                                                         |
| -------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------- |
| ui `text.rs` `glyph_rows` (288)                    | leave: a lookup table, the bitmap font                                                                                                    |
| `svg/style.rs` `apply` (241)                       | leave: one arm per property                                                                                                               |
| input `resolve_slot` (229)                         | cut: `resolve_button`, `resolve_axis1`, `resolve_axis2`; repeat, patterns and emits stay after                                            |
| `property.rs` `parse` (228)                        | leave: one arm per property, long values already in helpers                                                                               |
| anim `machine/asset.rs` `resolve` (217)            | cut: parameters, states with clips and events, transitions                                                                                |
| console `panel.rs` `build` (188)                   | cut: the four style arrays, the panel tree, the completion list                                                                           |
| `svg/render.rs` `gradient` (183)                   | cut: the `href` chain, attribute lookup, stops, the geometry                                                                              |
| `text_input.rs` `line_block` (181)                 | cut: apply edits and clipboard answers, choose what is shown, build the block                                                             |
| `draw_list.rs` `expand` (172)                      | cut: the outline, text and glyph arms                                                                                                     |
| `focus` `resolve_navigation` (158)                 | cut: drop stale state, requested and clicked focus, engaged keys, navigation keys, write back                                             |
| `manifold.rs` `collide_cached` (157)               | leave: one arm per pair of shapes                                                                                                         |
| `jpeg.rs` `read_scan` (148)                        | cut: the scan header from the walk of its units                                                                                           |
| mixer `pulse` `handle` (146)                       | cut: the reply arm                                                                                                                        |
| `svg/path.rs` `parse_data` (145)                   | leave: one arm per path command                                                                                                           |
| `manifold.rs` `capsule_box` (143)                  | cut: choose the face, clip to the face, the centre inside, clip to an edge                                                                |
| net `budget.rs` `fit` (143)                        | cut: packing removals, packing candidates                                                                                                 |
| `render/filter.rs` `primitives` (138)              | cut: the match on the primitive's kind                                                                                                    |
| `gltf_import.rs` `build` (137)                     | cut: texture slots, materials, meshes                                                                                                     |
| `spherical.rs` `solve` (136)                       | cut: springs, motors, limits, angular and linear, in today's order                                                                        |
| ragdoll `generate.rs` `generate` (135)             | cut: fit bodies, make joints, share mass                                                                                                  |
| `system.rs` `step_contacts` (133)                  | cut: each timed stage; the clock reads stay, as does the second borrow of `self.contacts` after `take_out_joint`, which takes `&mut self` |
| `menu.rs` `build` (132)                            | cut: the styles from the tree                                                                                                             |
| `gap.rs` `ordered` (132)                           | leave: one arm per pair of shapes                                                                                                         |
| `revolute.rs` `solve` (130)                        | cut as the spherical one                                                                                                                  |
| `svg/xml.rs` `start_tag` (129)                     | cut: the attribute loop                                                                                                                   |
| `carets.rs` `line_stops` (127)                     | cut: shape the pieces, place them in visual order, edges per cluster                                                                      |
| `draw_list.rs` `scaled` (127)                      | leave: one arm per command                                                                                                                |
| `gltf_render.rs` `pack_page` (127)                 | cut: decode and size, the packed metallic-roughness-occlusion layers                                                                      |
| phys `joint.rs` `invalid` (127)                    | leave: one arm per joint kind                                                                                                             |
| mixer `pulse` `apply` (127)                        | cut: the card profile arm, the volume and mute arms                                                                                       |
| `resolve.rs` `resolve_style` (126)                 | cut: the style key                                                                                                                        |
| `prismatic.rs` `solve` (121)                       | cut as the spherical one                                                                                                                  |
| `joint` `settings` (118)                           | leave: one arm per joint kind; it feeds the hash                                                                                          |
| `character.rs` `slide` (118)                       | cut: travel up to the contact, the step-up branch                                                                                         |
| `delta.rs` `decode_delta` (118)                    | cut: decoding one system                                                                                                                  |
| `accessibility.rs` `push_accessible` (116)         | cut: the node's role, state and actions from the walk of its children                                                                     |
| input `context.rs` `build` (116)                   | cut: one context's claims, its chords                                                                                                     |
| `focus` `move_spatially` (114)                     | cut: the named target, the walk out through regions                                                                                       |
| inventory `inventory.rs` `run` (114)               | leave: one arm per command                                                                                                                |
| `solver.rs` `prepare` (111)                        | cut: the constraint of one contact                                                                                                        |
| `triangle.rs` `capsule_triangle` (111)             | leave: the face case and the edge case can each return early, and share nearly every value above them                                     |
| jpeg `stb/entropy.rs` `decode_block_prog_ac` (109) | cut: the first pass of a band, the refinement                                                                                             |
| ragdoll `anatomy.rs` `spec` (108)                  | leave: a table of roles                                                                                                                   |
| `contact` `collide` (108)                          | cut: the update of one contact                                                                                                            |
| `edit/wire.rs` `put_command` (107)                 | leave: one arm per command                                                                                                                |
| input `trace.rs` `reads` (106)                     | leave: one arm per pair of input and binding                                                                                              |
| `svg/render.rs` `clip_inner` (105)                 | cut: resolving one child of the clip path                                                                                                 |
| ragdoll `instance.rs` `spawn` (104)                | cut: add the bodies, add the joints                                                                                                       |
| mixer `pipewire/pod.rs` `body_of` (104)            | leave: one arm per type                                                                                                                   |
| `solver.rs` `run_pass` (102)                       | cut: integrating velocities, integrating positions                                                                                        |
| `webp/vp8/predict.rs` `subblock` (102)             | leave: one arm per mode, as the format lists them                                                                                         |
| ragdoll `desc.rs` `resolve` (101)                  | cut: bodies, joints, folded bones                                                                                                         |
| `sweep.rs` `sweep` (101)                           | cut: the sweep of one body                                                                                                                |

## Names

| Old                           | New                  | Kind     | Who sees it                         |
| ----------------------------- | -------------------- | -------- | ----------------------------------- |
| `ConVar::get_bool`            | `ConVar::bool_value` | method   | games and samples: rename each call |
| `ConVar::get_i64`             | `ConVar::i64_value`  | method   | the same                            |
| `ConVar::get_f32`             | `ConVar::f32_value`  | method   | the same                            |
| `ConVar::get_enum`            | `ConVar::enum_value` | method   | the same                            |
| `get_dotted` in `settings.rs` | `dotted_value`       | function | private                             |

`git grep -E '\.get_(bool|i64|f32|enum)\(\)' -- crates apps` finds 143 calls in
23 files. No old name keeps an alias, so a caller fails to compile; each public
rename is a `Breaking` changelog entry. The other `get_` names are fixed from
outside (`taffy`'s trait methods, the `stb_image` and XInput names) or are the
standard library's (`get_mut`, `get_or_try_insert`). A comment in `forward.rs`
names `get_i64`; change it with the calls. The calls are in `crcbl-render`
(among them `forward.rs`, `shadow.rs` and `ssao.rs`), `crcbl` (`engine.rs`), the
console and the apps `alcove` and `sundial`.

`SettingsStack::get_section` is not renamed but deleted: it is `get` under
another name, and only its own test calls it. With it go its doc comment, the
test `get_section_returns_the_table_the_layer_stored_under_that_key`, and the
half of the module doc sentence in `settings.rs` that links to it. A `Breaking`
entry.

## Rust idiom

- **`#[allow]` with no reason:** 29 of the 34 in these crates' production code,
  by a read of each attribute. Each takes a reason, and becomes `#[expect]`
  where the lint fires in every build. `crcbl-audio`'s `web.rs` has the most;
  the `too_many_arguments` ones are in `contact/manifold*`.
- **One expression five times:** `gltf_import.rs` `build` collects each of the
  five texture slots the same way. One helper takes the accessor.
- **Several `bool` parameters:** `Cycler::step(forward, wrap)` is public and its
  calls read as `step(true, true)`. A `CycleStep` enum and a `CycleEnd` enum;
  `Direction` and `Wrap` are already types in `crcbl-ui`. `Cycler::can_step`,
  `nudge_slider` and `nudge_cycler` (on `Menu` and on `MenuSet`) take the same
  `forward`: they take `CycleStep` in the same slice, so the API has one way to
  say it. `UiState::interact` takes `hovered`, `pointer_down` and
  `pointer_released`, and every production caller passes the last two from one
  `PointerInput`: take the `PointerInput`. Three assertions in `widget.rs`'s
  tests pass bare bools and change with L44. All `Breaking`.
- **`.unwrap()`:** 29 in production code, each read. Every one is on a slice
  whose length was just checked, on an invariant of `crcbl-ecs`'s `system.rs`,
  or in the `gltf_fixture` test support. Nothing to change.
- **Hand-written `impl Error`:** the frame converts them all in one change after
  the last area's moves. A move takes each impl along with its type.
- **Sentinels** (`NIL` in `broadphase`, `NONE` in the solver, `NO_ELEMENT` in
  `world`) index packed arrays. Left.

## What proves it

Each split is a move, proven by the line comparison and the test names. The cuts
need more. None of these proofs was run for this plan: before a cut leans on
one, the slice plants a change and sees the test go red. In L32 to L34 that is
one change in each extracted step, not one per slice: `capsule_box` and the
solvers have arms a scene may never enter. Where a planted change stays green,
that step gets a test or a pinned scene before its cut, or stays uncut.

| Crates        | Proof of equal behaviour                                                                                                                                                                                                      | Where it is weak                                                                                                                                                                                                                                                                             |
| ------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| phys, ragdoll | pinned digests: `query_digest_tests`, `tests/rotation.rs`, `tests/joints.rs` (revolute and spherical), ragdoll `anatomy.rs` and `creep.rs`, `apps/tumble`'s `PINNED_HASH` (contacts; distance, revolute and spherical joints) | only the ragdoll digests reach the motor step of the revolute and spherical `solve`. `stacking`, `settling` and `tipping` assert bounds, and only hash tests compare runs (`settling` has no two-run one). No digest reaches mesh contacts, prismatic or weld joints or the character's path |
| scene         | `scn_roundtrip` (load and save give the same bytes), `edit/wire` tests of spelled bytes, importer and render tests over built fixtures                                                                                        | importer tests check values, not the whole scene                                                                                                                                                                                                                                             |
| ui            | layout and tree tests on rectangles, `taffy_fixtures`, `draw_list` vertex tests                                                                                                                                               | pictures are checked by the golden suites of `crcbl`, which need a GPU: CI only                                                                                                                                                                                                              |
| image         | JPEG against libjpeg's output, the stb port against stb_image's pixels, WebP against reference pixels, CI's `svg-corpus` job (icon themes against resvg)                                                                      | the SVG unit tests check chosen pixels, and `svg-corpus` a matching fraction: before an SVG cut, render every test document and compare the bytes                                                                                                                                            |
| net           | round trips in `delta.rs` against the untouched `encode_delta`; the committed seeds replayed by `crates/crcbl-net/fuzz/tests/corpus.rs` (CI's `decoder-fuzz` job)                                                             | no test pins `encode_delta`'s bytes, which no cut touches; of the delta seeds only `delta-hostile-entity-count` reaches inside a system                                                                                                                                                      |
| store         | `save-v2.crb` through the migration, the replay streamer against the writer, the frame's round trip                                                                                                                           | no test pins the OPFS frame's bytes; the browser gate reads them with its own copy of the format                                                                                                                                                                                             |
| steam         | the fake library's tests; the drift scanner's tests over a synthetic SDK built from the tables                                                                                                                                | the real drift gate needs the SDK and is ignored by default                                                                                                                                                                                                                                  |
| input         | resolution, context, trace and binding-asset tests                                                                                                                                                                            |                                                                                                                                                                                                                                                                                              |
| audio, mixer  | mixer and codec tests                                                                                                                                                                                                         | the PulseAudio and PipeWire cuts are proven live only by their ignored tests                                                                                                                                                                                                                 |

No move changes a format on disk or on the wire.

## Slices, in build order

One coder and one review each. A move slice takes one source file; where it has
an inline test module, moving the tests to `tests.rs` is its own first commit.

| Slice   | Does                                                                                                                                                                                  | Proof, and what it must not break                                                                                                                       |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------- |
| L0      | the 22 `mod.rs` files under these crates' `src/` become `name.rs`; fix the relative includes of `webp` (four), `font` (two) and `style` (one), and the prose that names the old files | `git mv` plus path lines only; `tools/check-doc-citations.sh`. `tests/common` and `tests/support` keep `mod.rs`                                         |
| L1      | move `menu.rs`                                                                                                                                                                        | UI tests; public paths                                                                                                                                  |
| L2      | move `world.rs`                                                                                                                                                                       | both query digests                                                                                                                                      |
| L3      | move `system.rs`                                                                                                                                                                      | every pinned physics digest; byte order of `hash_state` and `replicate`                                                                                 |
| L4      | move `draw_list.rs`                                                                                                                                                                   | vertex tests; the `draw_list::` miri filter still selects the same tests                                                                                |
| L5      | move `gltf_import.rs`                                                                                                                                                                 | importer and render tests                                                                                                                               |
| L6      | move input `lib.rs`                                                                                                                                                                   | input tests                                                                                                                                             |
| L7      | move `svg/render.rs`                                                                                                                                                                  | SVG tests; the `svg-corpus` job                                                                                                                         |
| L8      | move `tree.rs`                                                                                                                                                                        | tree tests; node keys                                                                                                                                   |
| L9      | delete `SettingsStack::get_section`                                                                                                                                                   | the compiler; the doc build; changelog entry                                                                                                            |
| L10–L24 | the "split" rows of the 1,000 to 1,500 table, one file each, in its order                                                                                                             | that crate's row under "What proves it"                                                                                                                 |
| L25–L31 | the smaller files' table, one file each                                                                                                                                               | that crate's row                                                                                                                                        |
| L32     | cut `capsule_box`, `collide`, `sweep`, `prepare`, `run_pass`                                                                                                                          | ragdoll and `tumble` digests, shown to move on a planted change first                                                                                   |
| L33     | cut `step_contacts`, the spherical and revolute `solve`                                                                                                                               | joint and `tumble` digests; for the motor step, the ragdoll digests                                                                                     |
| L34     | pin two digests, then cut `solve` (prismatic) and `slide`: a slider with a spring, a motor and a limit; a character walk with a wall, a step up, a ceiling and a lying body           | the new pins, committed green before the cut                                                                                                            |
| L35     | cut `resolve_slot`, `context.rs` `build`                                                                                                                                              | input tests; the order of emits                                                                                                                         |
| L36     | cut the menu and console `build`, `line_block`                                                                                                                                        | UI tests; the `#[expect(clippy::too_many_arguments)]` on the console `build` may become unfulfilled, which fails clippy                                 |
| L37     | cut `resolve_navigation`, `move_spatially`, `push_accessible`, `resolve_style`, `line_stops`, `expand`                                                                                | UI tests                                                                                                                                                |
| L38     | cut `gradient`, `clip_inner`, `primitives`, `start_tag`, `read_scan`, `decode_block_prog_ac`                                                                                          | rendered bytes before and after, the `svg-corpus` job; JPEG fixtures, the progressive stb ones                                                          |
| L39     | cut the importer's `build`, with one helper for its five texture slots, and `pack_page`                                                                                               | importer and render tests                                                                                                                               |
| L40     | cut `decode_delta`, `fit`                                                                                                                                                             | `encode_decode_delta_roundtrip`, `encode_decode_delta_preserves_semantics`, the two `decode_delta_rejects_*` tests, the corpus seeds; `budget.rs` tests |
| L41     | cut anim `resolve`, ragdoll `generate`, `desc.rs` `resolve`, `spawn`                                                                                                                  | anim tests, ragdoll digests                                                                                                                             |
| L42     | cut `pulse` `handle` and `apply`                                                                                                                                                      | mixer tests; the live tests where a PulseAudio server is at hand                                                                                        |
| L43     | the renames under "Names", one commit each                                                                                                                                            | the compiler; changelog entries                                                                                                                         |
| L44     | `CycleStep` and `CycleEnd` for the cycler and menu methods; `UiState::interact` takes `PointerInput`                                                                                  | UI tests; changelog entries                                                                                                                             |
| L45     | the reasons on `#[allow]`                                                                                                                                                             | clippy on every target CI lints                                                                                                                         |

## What breaks silently here

Beyond the frame's list:

- **Node keys in `crcbl-ui`.** A node's key comes from the builder's call site.
  A cut that moves a builder call into a helper called twice gives both nodes
  one key; `Ui::duplicate_keys` records it, and only a test that reads it sees
  it. L36 cuts the menu's and the console's builds. L8 moves the builders, which
  keep `#[track_caller]`.
- **The weekly miri job** runs `crcbl-ui`'s unsafe by the filter `draw_list::`.
  A test moved out from under `draw_list` leaves that run and nothing reports
  it.
- **Prose that names a file.** The parent files keep their paths, so the
  citation check passes while a sentence points at the wrong one:
  `web/tools/browser-e2e.mjs` and `web/README.md` cite `opfs.rs` for the record
  frame, and `gltf_check.rs` names `gltf_import::build` and its warning
  functions. Each move slice greps `docs/`, `web/`, `.github/` and the crates
  for its file's name.
- **`#[path]` test modules** of `world.rs`, `system.rs` and `character.rs`
  resolve from the declaring file: their `mod` lines stay where they are.

Loud, but worth knowing: tests moved into `name/tests.rs` need one more `..` in
their `include_bytes!` paths.

## Checks

The frame's, per slice. L4 also runs
`cargo miri test --lib -p crcbl-ui -- draw_list::`. The Windows code of
`crcbl-mixer`, renamed in L0, is compiled only by a cross-lint or CI. L42 has no
live proof in CI.

## Order against other work

Each crate is independent: its slices can go alone, after L0. Within a file the
order is move, then cuts, then names. L43 and L44 edit callers in other areas
(`forward.rs`, `shadow.rs`, `ssao.rs`, `engine.rs` and apps), so they go after
the Render, Engine and Apps moves. No plan in `docs/plan/` names a file split
here. [Image without crates](image-without-crates.md) changes `crcbl-image`'s
dependencies; do not run it beside L7 or L38. The `windows` 0.101 bump is
[held back](../backlog/dependencies-held-back.md) and may need code in
`crcbl-mixer` and `crcbl-notify`, which depend on that crate.

## Left alone, and decisions for the owner

Left: `callbacks.rs`, `broadphase.rs`, `manifest.rs`, `solver.rs` and
`structs.rs` as files, the long functions marked "leave",
`crcbl_reflect::get_path` with `set_path`, and
`crates/crcbl-ui/src/style/default.css`, a declarative stylesheet.

Judged from their item lists alone, and left: `callbacks.rs`, `broadphase.rs`,
`manifest.rs`, and every file from 800 to 999 lines that no table above splits
(`quantize`, svg `style`, `vp8`, `xpm`, `binding_asset`, input `context`,
`pool`, the `pipewire` and `pulse` modules, `spans`, `endpoint`, phys `joint`,
`anatomy`, `cluster_dag`, `gltf_check`, `gltf_fixture`, `simplify`, `crpix`,
`workshop`, store `settings`, `debug`, `colr`, `inline`, `inspector`,
`text_input`).

1. **The getter names.** Recommended: `bool_value` and its three siblings.
   Methods named `bool` or `i64` compile but read as types. Leaving `get_`
   breaks the Rust rule in `AGENTS.md`.
2. **`get_path`.** Recommended: keep. It is a lookup by path, paired with
   `set_path`, not a field getter.
3. **Cuts without a proof.** Recommended: add the two pins (prismatic joint,
   character walk) as L34 says. The other choice is to leave those two functions
   long.
4. **The seven smaller files.** Recommended: split them with their crate's other
   slices. The other choice is to wait until each is next changed.
