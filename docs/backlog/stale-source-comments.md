# Stale comments and one rename that waits for a shader edit

2026-12-23

Comments that no longer hold:

- `web/engine/gpu-probe.js`'s header says the engine has no WebGPU backend and
  names `browser-e2e.mjs`; `probe-e2e.mjs` drives it.
- `Probe::channel` in `crates/crcbl-webgpu/src/probe.rs` says the module goes
  when a real backend arrives; it has.
- The root `Cargo.toml` comment over the crypto crates says `deny.toml` skips
  `rand_core` by version; it does not.
- `crates/crcbl-cli/Cargo.toml` says the binary links ALSA; the 0.22.0 `.deb`
  needs `libasound2` on arm64 only (cause unverified). `install-packages` does
  not prove ALSA on amd64, and the AUR package's metadata still lists
  `alsa-lib`.
- `crcbl-jobs`' `mailbox.rs` and `ring.rs` call their halves not `Sync`; they
  are, and only the mutable borrows protect the payload.
- `crcbl-core`'s `log/console.rs` says the ring holds records a per-target
  directive silenced; the macros drop those first. Narrow the docs, or keep the
  records and price it.
- `mesh.slang`'s `FragmentOutput` comment names `TransientImageDesc::motion`,
  now `targets::motion`. Shader sources are pinned by hash, so fix it with the
  next artifact rebuild.
- `upscale.slang`'s header says `GpuInstance` carries no previous transform; it
  has `previous_transform`. Fix with the next artifact rebuild.
- `grass.slang` points at `docs/backlog.md` for its missing specular lobe, which
  is in [grass gaps](grass-gaps.md) now. Fix with the next artifact rebuild.
- `mesh.slang` points at `docs/backlog.md` five times for text that moved: the
  grazing diffuse weight (`dielectric_diffuse_weight`), now in
  [the rendering notes](../rendering.md); `f90` having no channel in the
  reflectivity attachment, now in [glTF import gaps](scene-gltf-import-gaps.md);
  the area-light half of specular antialiasing, now in
  [area lights](rendering-area-light-gaps.md); the `punctual_visibility` trial,
  now under _Forward-pass trials not taken_ in the rendering notes; and
  `occlusionTexture.strength`, now in
  [glTF import gaps](scene-gltf-import-gaps.md). Fix with the next artifact
  rebuild.
- Other shader comments point at `docs/backlog.md` too: `cmaa2_edges.slang` and
  `cmaa2_shapes.slang` ([antialiasing](rendering-antialiasing-gaps.md),
  [pass fusion](rendering-pass-fusion-and-exposure.md)), `probe_gather.slang`
  (constraint C2, [rendering notes](../rendering.md)), `ssao.slang` (a depth
  pyramid, [GPU candidates](perf-candidates-gpu.md)), `ssr.slang`
  ([rendering notes](../rendering.md)), `ssr_blur.slang`
  ([cone tracing](rendering-reflection-rungs.md)) and `volumetric.slang`
  ([area lights](rendering-area-light-gaps.md)). Fix with the next artifact
  rebuild.
- Not a comment: lantern's `unbuilt` panel row `bounce wall` (`gpu.rs`) says
  "the sun's first bounce, no GI solve", and the volume gathers the shadowed
  lamp's and downlight's too.
- `crcbl save restore`'s refusal (`crcbl-cli/src/save_args.rs`) names
  `docs/backlog.md`; the reason is in [saves](save-format-and-verbs-gaps.md)
  now.
- `ssao_upsample_bentless.slang` carries header comments copied from its parent,
  counts included.
- `CharacterController`'s slide (`crcbl-phys/src/character.rs`) says an upright
  capsule's sweep meets a box's edge square; `swept_capsule_vs_aabb` rounds it
  since 0d3af780.

- `sprite.slang` and `tonemap.slang` point at the old `ROADMAP.md`, which is
  gone. The first's reason (a sprite path beside a forward renderer that drew
  one instance) is in `sprite_pass.rs`' module docs; the second's (an
  `Rgba16Float` target from the first lit mesh) is the order contract in
  [the rendering notes](../rendering.md). Fix with the next artifact rebuild,
  and drop their lines from `tools/check-doc-citations.sh`.
- Shader comments still cite topic docs under the old notes directory after the
  move into `docs/`: `task_write_probe.slang`, `upscale.slang` and
  `zero_dispatch_probe.slang` (`docs/notes/backends.md`);
  `bloom_composite.slang`, `bloom_down.slang`, `bloom_up.slang`,
  `cmaa2_edges.slang`, `fxaa.slang`, `grass.slang` (wrapped across lines),
  `hiz.slang`, `light_cluster.slang`, `mesh.slang`, `mesh_cluster.slang`,
  `ssao.slang`, `ssr.slang`, `volumetric.slang` and `volumetric_composite.slang`
  (`docs/notes/rendering.md`); `skinning.slang` (`docs/notes/simulation.md`);
  and `debug_draw.slang` (`docs/notes/tooling.md`). Update to `docs/` with the
  next artifact rebuild, and drop their `docs/notes/*.md` entries from
  `tools/check-doc-citations.sh`.

With that rebuild, also rename `FRAME_UNIFORMS_SIZE` to `FRAME_UNIFORMS_BYTES`:
comments in `mesh.slang` and `grass.slang` name it.

- `crcbl-shell` calls its backends "five" in `lib.rs`, `clipboard.rs` and
  `appkit/monitors.rs`, while `ShellBackend` has more variants. Check which is
  meant.
- The sweep for counted claims covered `apps/` and the CLI, not counts of
  crates, trait impls and enum variants.
- `null_pixel.slang` cites a D3D12 mesh-shading entry of `docs/backlog.md`; the
  record is in [the backends notes](../backends.md).
- `crates/crcbl-dx12/src/device/tests/refusals.rs` still speaks of
  `the_commands_this_backend_refuses_still_refuse_and_name_themselves`, which
  eaeaf9a0 deleted with the buffer fill's value. "The test above asserts…"
  refers to it, and the doc of
  `a_query_set_and_a_semaphore_handle_refuse_as_unresolvable_not_as_unimplemented`
  links it and says that the encoder still refuses a non-zero fill, though that
  parameter is gone.
- Not comments: two `#[ignore]` reasons in
  `crates/crcbl-dx12/src/device/tests/`, one in `mesh.rs` and one in
  `cluster.rs`, name `docs/backlog.md` for the same record.
- `crcbl-hal/src/query.rs` says a backend without `TIMESTAMP_QUERY` returns
  zeros from `query_results`, which no caller can reach: `create_query_set`
  refuses, so there is no set to ask with.
- `crcbl-mtl/Cargo.toml` says the `macos-latest` runner cannot execute a shader
  program; CI runs those tests on `macos-26`, and the comment still names
  `crcbl-wgpu`.
- `crcbl-mtl/src/binding.rs` says a later write to a bindless table lands on the
  next bind, and also that it reaches a pending command buffer.
- `web/tools/probe-groups.mjs` says the timestamp quantisation on CI's runners
  is unmeasured; [the backends notes](../backends.md) record the Windows
  runner's.
- `crates/crcbl-phys/src/wind.rs`'s header says rigid-body rotation does not
  exist; bodies rotate. Per-body medium properties are still missing.
- Comments, `expect` strings and test names still say Tier A and Tier B
  (`crcbl-vk`, `crcbl-frame`, `crcbl-render`, `crcbl-app`, `crcbl-hal`,
  `crcbl-mtl`); that type is gone. `crcbl-dx12`'s `ResourceBindingTier` is real.
- Not comments: `appkit_session.rs`'s skip message and
  `tools/run-samples-windowed.ps1`'s dx12 warning name `docs/backlog.md`; the
  records are [AppKit's unverified paths](shell-appkit-unverified.md) and
  [the debug layer](windows-graphics-tools.md). Assertion messages in
  `crcbl-vk`'s `vk_e2e` `mesh.rs` and `mesh_shader.rs` send a driver without
  mesh shaders there too; it belongs in [the backlog](README.md).
- Two doc comments in `crcbl-vk`'s `device.rs` sit on the wrong method:
  `set_object_name`'s is on `wait_idle_raw`, and `query_set_raw`'s is on
  `query_set_pools`, each joined to that method's own.
- `GpuMaterial` has a column for each page kind, and comments still describe one
  texture: `crcbl-render`'s `material_table.rs` (the "one texture" heading, the
  "a texture index" sentence under it, and "Still absent" naming normal,
  metallic-roughness and emissive) and `lib.rs` ("one base-colour texture
  layer").
- `crcbl-render`'s `forward/bindings.rs` and `scene.rs` say `crcbl-mtl`
  withdraws `DESCRIPTOR_INDEXING`; it reports it again on macOS 13 and later.
- `crcbl-render`'s `draw_gen.rs` names `CommandEncoder::fill_buffer` and says
  `crcbl-dx12` refuses one. The method is `clear_buffer`, and `crcbl-dx12`
  implements it. The old name is also in `crcbl-hal` (`capability.rs`, and the
  doc links in `resource.rs` and `null/record/command.rs`), in `crcbl`'s tests
  `draw_gen_e2e/cull.rs` (a doc link), `draw_gen_e2e/draw_gen.rs` and
  `hal_seam_e2e.rs` (a doc link), in `crcbl-vk`'s `conv.rs` and in
  `clear_counters.slang`.
- `crcbl-scene`'s `lod_resolve.rs` ("This is resolution and nothing else") says
  there is no `crcbl lod stats` and nothing calls it. `crcbl-cli`'s `lod_cmd.rs`
  calls `resolve_lod`.
- `crcbl-scene`'s `cluster_dag.rs` says of the chain builder that nothing has
  been moved onto the DAG yet. `resolve_lod` builds its generated levels from
  the DAG.
- `crcbl-shaders`' `mesh/instance.rs` heads a section "One of the five fields is
  reserved"; `GpuInstance` has more fields.
- Not a comment: `crcbl build --help` (`BUILD_USAGE` in `crcbl-cli`'s
  `args/project.rs`) says `wasm` is planned; the target shipped, and the verb
  refuses it and points at `web/build.sh`.
- `apps/shard`'s `lib.rs` says no engine line changed for the inventory kit,
  "which is that plan's own exit criterion", after naming
  `docs/plan/inventory.md`. The criterion is shard's, which that plan calls
  `sample/shard.md`'s own.
- `crcbl-dx12`'s `instance.rs` (`report_with`'s doc) says the selected paths sit
  at the floor on every adapter because flags of the bundle wait on calls the
  crate does not make. `adapter.rs` reports `COMPUTE`, `TIMELINE_SEMAPHORE` and
  the indirect features unconditionally now.
- `apps/viewer`'s `listing.rs` (`Listing`'s doc) says a listing is built once
  because nothing can change the document: there is no hot reload and no way to
  open a second file. Both exist, and `Viewer::record` builds a new listing for
  each.
- `crcbl-mtl` says `DESCRIPTOR_INDEXING` takes Tier 2 argument buffers, and in
  places a Metal 3 device. `adapter::features_of` asks only
  `gpu_address_is_available`, a macOS version check. The claim is in the comment
  on the `BindlessDescriptorArray` arm of `supports` (`device.rs`), the doc of
  `create_bind_group_layout_impl` (`binding.rs`), the `DESCRIPTOR_INDEXING`
  bullet in `lib.rs` and the doc of
  `the_default_device_desc_opens_and_the_rest_degrades` (`instance.rs`).
- Not a comment: `crcbl-dx12`'s `BindlessDescriptorArray` reason
  (`device/support.rs`) says "so its resource binding tier is below 3", which is
  false of a device not granted the feature.
- The comment on the `PushConstants` arm in the same file says the gate never
  fires; it fires on a device not granted `PUSH_CONSTANTS`.
