# Material Authoring

[GPU-driven rendering](../rendering.md#what-the-deleted-gpu-driven-rendering-plan-left-behind-2026-09-24)
gave materials a runtime shape (a table row plus a texture reference — see the
correction under "Templates and instances" for what that reference turned out to
be) and
[assets and scenes](../tooling.md#what-the-deleted-assets-scenes-plan-left-behind-2026-09-25)
fills it from glTF. What's missing is the **authoring layer**: how a material is
defined, tuned, validated, and hot-reloaded as an asset — and how a _render_
material would relate to the _surface_ properties the rest of the engine is
planned to read, of which the tree carries only friction and restitution so far.

## Two materials, one link (the mess this prevents)

The engine will grow two independent notions with the same name. **One of them
exists today and the other only in its first sliver**: the render material is
`crcbl_shaders::mesh::GpuMaterial` and `crcbl_render::material_table`, while the
surface material is `crcbl_phys::material::SurfaceMaterial` — friction,
restitution and how each combines, set per body or collider through
`PhysicsSystem::set_material`, and read by the
[contact solver](../simulation.md#what-the-deleted-contact-solver-plan-left-behind-2026-09-24)
alone. It is a code value, not an asset, and nothing links it to a render
material. So the row below is still mostly a forward reference, exactly as the
[audio](../simulation.md#what-the-deleted-audio-plan-left-behind-2026-09-24),
[navigation](navigation.md), [ballistics](ballistics.md) and [decals](decals.md)
plans treat it, and none of those consumers reads one yet.

| Kind                 | Lives on | Consumers                                                                                                                                                                                                                                                                                                                                        |
| -------------------- | -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| **Render material**  | mesh     | shading, textures, transparency, decal receipt ([decals](decals.md))                                                                                                                                                                                                                                                                             |
| **Surface material** | collider | audio occlusion + footsteps ([audio](../simulation.md#what-the-deleted-audio-plan-left-behind-2026-09-24)), nav flags ([navigation](navigation.md)), [ballistics](ballistics.md), friction/restitution ([contact solver](../simulation.md#what-the-deleted-contact-solver-plan-left-behind-2026-09-24)), decal/impact sets ([decals](decals.md)) |

They would be genuinely different (visual vs physical) but almost always
correspond — a concrete wall should _look_ like concrete and _sound, stop
bullets, and skid_ like concrete. So:

- **Linked, not merged**: a render material asset declares an optional
  `surface: "concrete_rough"` reference; the surface material remains its own
  asset on colliders (many colliders share one, invisible geometry has one with
  no render side).
- **Validation is the payoff**: `crcbl mat check` reports render materials with
  no surface link, surface/render pairs that disagree (a "metal" render material
  pointing at the `wood` surface), and unused surfaces. The classic content bug
  — a wall that looks like brick and sounds like tin — becomes a lint error
  instead of a playtest report.

## Templates and instances (not a node graph)

The Unreal material/material-instance split, minus the graph:

- **Material template** = a Slang shader program
  ([Vulkan backend](../backends.md#what-the-deleted-vulkan-backend-plan-left-behind-2026-09-24)) +
  a declared parameter block (scalars, colors, texture slots, feature flags).
  Authored by programmers, versioned in the repo, compiled through the existing
  shader pipeline. Examples: `standard_pbr`, `foliage_alpha`, `glass`,
  `emissive`, `terrain_blend`, `decal`.
- **Material instance** = a **RON asset**: pick a template, set parameter values
  and texture references, optionally inherit from another instance (one level of
  parenting — child overrides a subset). This is what artists and designers
  author, and it **hot-reloads** through the
  [assets and scenes](../tooling.md#what-the-deleted-assets-scenes-plan-left-behind-2026-09-25)
  watcher.
- Runtime: an instance resolves to one **material table row** (parameters
  packed) plus its texture references. Authoring changes; the GPU path does not.

  **That reference is not a bindless index, and the difference matters here.**
  `crates/crcbl-render/src/material_table.rs` says so directly:
  `GpuMaterial::base_color_texture` is a **layer of a `Texture2DArray`
  `mesh.slang` binds** — an `ArrayPages` page, one array per map, four of them
  (`base_color_textures`, `normal_textures`, `mro_textures`,
  `emissive_textures`) — and deliberately not a `BindingModel::Bindless`
  descriptor slot. A layer index needs nothing of a device, whereas a descriptor
  array needs `DESCRIPTOR_INDEXING`, which not every device reports; so one
  column serves every backend and the table never has to know which binding
  model the device it is bound on selected. An authoring layer therefore
  resolves a texture reference to a **page**, and what bounds it is the page's
  layer count — checked by `ForwardRenderer::with_scene`, because the table
  itself stores an index and cannot tell a valid layer from an out-of-range one.

- `standard_pbr`'s first three parameters already exist in that row and are
  already shaded: `crcbl_shaders::mesh::GpuMaterial` carries `base_color`,
  `metallic` and `roughness`, and `mesh.slang` runs one GGX lobe on them — see
  the BRDF decision in the [rendering notes](../rendering.md) (_What the deleted
  lighting plan left behind_). This topic owns how a parameter block is
  _declared and authored_, not which parameters the row holds; a template that
  adds one is what makes the row grow.
- glTF import
  ([assets and scenes](../tooling.md#what-the-deleted-assets-scenes-plan-left-behind-2026-09-25))
  emits instances of `standard_pbr` — imported content and hand-authored content
  are the same kind of asset from that moment on.

**No node graph.** It's the biggest single feature in a material system and the
one most easily deferred: templates cover the shader variety a game actually
ships, and a graph can compile _into_ a template later without invalidating a
single instance asset. Gated on demonstrated demand, like every other
someday-feature here.

## Permutations, honestly

Feature flags (alpha-test, two-sided, skinned —
[animation](../simulation.md#what-the-deleted-animation-plan-left-behind-2026-09-24),
carveable — [decals](decals.md), vertex-color, detail-layer) multiply into
shader permutations, and combinatorial explosion is the classic way material
systems become unbuildable:

- Permutations are **declared, not inferred**: a template lists which flags it
  supports; the build enumerates only reachable combinations from what instances
  actually use (asset-driven, computed at bake).
- Permutation count is a reported build statistic with a budget — growth is
  visible in CI, not discovered when a build takes an hour.
- Runtime pipeline lookup by (template, permutation) hits the pipeline cache
  from the
  [Vulkan backend](../backends.md#what-the-deleted-vulkan-backend-plan-left-behind-2026-09-24)
  stage.

## Blending and layering (small, deliberate)

- **Detail layer**: a second tiled texture set blended by mask/distance — the
  cheap trick that makes surfaces hold up close, standard on shooter maps.
- **Vertex-color blend**: 2–4 way blending for terrain-ish and modular
  architecture, driven by mesh vertex colors.
- Anything beyond that (full layered-material stacks, procedural noise chains)
  waits for the node graph question to be answered by need.

## Tooling

- **Editor material panel**
  ([editor](../editor.md#what-the-deleted-editor-plan-left-behind-2026-12-24)
  growth): template picker, parameter widgets generated from the declared block
  (sliders/colors/texture pickers — the same reflection the entity inspector
  uses), live preview sphere/plane, surface-material link picker, instance
  parenting UI.
- **Hot reload**: edit a `.mat.ron`, see it in the running app — the same loop
  the CSS stylesheets have
  ([UI and debug tools](../tooling.md#what-the-deleted-ui-debug-plan-left-behind-2026-09-24)),
  which is the standard this engine holds itself to.
- **[CLI](../tooling.md#what-the-deleted-cli-headless-plan-left-behind-2026-09-25)**:
  `crcbl mat list|check|preview` — preview renders an instance offscreen on
  standard test geometry at fixed lighting (the golden-frame source and the
  "what does this actually look like" answer for agents).

## [Testing](../process.md#what-the-deleted-testing-plan-left-behind-2026-09-24)

- Golden frames per template × representative instances × lighting presets.
- Parameter roundtrip: instance → packed table row → shader read, values intact
  (catches packing/alignment bugs, the silent-corruption class).
- Inheritance property: child overrides exactly the declared subset.
- Permutation build test: every reachable permutation compiles; count stays
  under budget.
- `mat check` lint has its own fixture set (missing textures, broken surface
  links, mismatched pairs).

## Delivery

| Slice                                                      | Phase                                                              |
| ---------------------------------------------------------- | ------------------------------------------------------------------ |
| Template declaration + instance RON assets + table packing | P9 (with assets/scenes — imported glTF materials become instances) |
| Surface-material link + `crcbl mat check` lint             | P9                                                                 |
| Hot reload + permutation manager/budget reporting          | P9–P10                                                             |
| Editor material panel + preview + CLI `mat preview`        | P12                                                                |
| Detail layer + vertex-color blend                          | wave 1 (map-quality era: towers/breach)                            |
| Node graph                                                 | on demonstrated demand only                                        |

## Risks

- **Node-graph pull**: the single most requested material feature and the single
  largest. The template/instance split is the hedge — a graph becomes a template
  _generator_ later, not a rewrite.
- **Permutation explosion**: declared flags + asset-driven enumeration + a
  CI-reported budget; the failure mode is caught by a number, not by a slow
  build.
- **Two-materials confusion**: mitigated by the link + lint; docs state plainly
  that render and surface are separate assets on purpose.
