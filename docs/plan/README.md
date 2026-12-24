# Plans

A number names a topic, cited as "topic N" or "stage N", not a place in the
build order: 53 comes before ray tracing, and 62 orders the splits. Samples have
[their own list](sample/README.md).

## Core and tooling

- 01 Foundations: done; record in [backends](../notes/backends.md)
- 06 Assets and scenes: done; record in [tooling](../notes/tooling.md)
- 07 UI and debug tools: done; record in [tooling](../notes/tooling.md)
- [08 Editor](08-editor.md): slices, play, protocol and CLI built; gaps in the
  backlog
- 11 CLI and headless: done; record in [tooling](../notes/tooling.md)
- 12 Testing: done; record in [process](../notes/process.md)
- [16 Wasm game modules](16-wasm-modules.md): static `GameModule` built; wasm
  host deferred by the owner
- [21 Jobs and threading](21-jobs.md): pool, wasm workers, ring, mailbox built;
  pipeline threads, tick ring unbuilt
- [22 Replay](22-replay.md): recording and re-simulation built; viewers and
  scrubbing unbuilt
- 40 Profiling: done; record in [tooling](../notes/tooling.md)
- 52 Debug console: done; record in [tooling](../notes/tooling.md)
- [60 Profiler](60-profiler.md): P1, capture, report and trace export built;
  rest open
- [61 crcbl-image without crates](61-image-without-crates.md): unbuilt; `png` is
  still an external crate

## Rendering

- 03 GPU-driven rendering: done; record in [rendering](../notes/rendering.md)
- [18 Render features index](18-render-features.md): raster path built; ray
  tracing, TAA and MSAA open
- 25 LOD: done; record in [rendering](../notes/rendering.md)
- [29 First-person rendering](29-fp-rendering.md): only the secondary camera
  view built
- [33 Decals and carving](33-decals.md): unbuilt
- [37 Material authoring](37-materials.md): unbuilt; only `GpuMaterial` table
  and `SurfaceMaterial` exist
- 43 Render standards: done; record in [rendering](../notes/rendering.md)
- 44 Lighting: done; record in [rendering](../notes/rendering.md)
- 45 Shadows: done; record in [rendering](../notes/rendering.md)
- 46 Ambient occlusion: done; record in [rendering](../notes/rendering.md)
- 47 Reflections: done; record in [rendering](../notes/rendering.md)
- 48 Post-processing: done; record in [rendering](../notes/rendering.md)
- 49 Antialiasing: done; record in [rendering](../notes/rendering.md)
- 50 Irradiance probes: done; record in [rendering](../notes/rendering.md)
- 51 Volumetrics: done; record in [rendering](../notes/rendering.md)
- [53 Transparency](53-transparency.md): alpha mask built; blended pass unbuilt
- [55 Water](55-water.md): rung 1, the still pool, built; rest unbuilt
- [56 Wind](56-wind.md): W1 built, grass reads it; W2 to W6 unbuilt
- [57 Grass and vegetation](57-grass.md): G1 to G3 built; G4 to G6 and trees
  unbuilt
- [58 Hair and fur](58-hair.md): unbuilt
- [59 Tessellation](59-tessellation.md): unbuilt

## GPU backends and platforms

- 02 Vulkan backend: done; record in [backends](../notes/backends.md)
- [09 Metal and DX12](09-backends-metal-dx12.md): built with gaps; new work
  deferred, D3D12 defect fixes resumed
- 10 Wasm and WebGPU: done; record in [browser](../notes/browser.md)
- 15 Windowing: done; record in [backends](../notes/backends.md)
- 39 Capabilities: done; record in [backends](../notes/backends.md)
- 41 WebGPU command stream: done; record in [browser](../notes/browser.md)
- 42 Steam: done; record in [backends](../notes/backends.md)
- [54 Android](54-android.md): unbuilt: no Android shell backend or surface

## Simulation, physics and animation

- 04 ECS, server, client: done; record in [simulation](../notes/simulation.md)
- 05 Physics: done; record in [simulation](../notes/simulation.md)
- 13 Audio: done; record in [simulation](../notes/simulation.md)
- 14 Persistence: done; record in [simulation](../notes/simulation.md)
- 17 Animation: done; record in [simulation](../notes/simulation.md)
- 19 Input: done; record in [simulation](../notes/simulation.md)
- [20 Particles](20-particles.md): CPU staging built; GPU-resident system
  unbuilt
- [24 Navigation](24-navigation.md): grid and multi-floor routing built; navmesh
  unbuilt
- [28 Ballistics](28-ballistics.md): contact events, free flight, dispersion
  built; penetration, armour unbuilt
- [30 Player kit](30-player-kit.md): unbuilt; `CharacterController` is the seam
  under it
- [34 Inventory and drag-drop](34-inventory.md): grid kit, grid drag, move
  protocol built; rest open
- [35 Ragdolls](35-ragdolls.md): runtime, editor preview built; hitbox handoff,
  get-up open
- 36 Contact solver: done; record in [simulation](../notes/simulation.md)
- [38 Weapon kit](38-weapons.md): unbuilt

## Networking

- 23 Netcode: done; record in [simulation](../notes/simulation.md)
- [26 Prediction and lag compensation](26-prediction.md): tick alignment built;
  prediction, rewind unbuilt
- [27 Auth](27-auth.md): transport encryption and `PlayerId` built; no trust
  tiers
- [31 Visibility culling](31-vis-culling.md): unbuilt
- [32 Voice](32-voip.md): Steam voice and mixer bus built; engine capture, codec
  unbuilt

## File splits

- [62 Files into modules: frame](62-file-splits.md): not started; waits for the
  owner
- [63 Splits: WebGPU](63-file-splits-webgpu.md): not started; waits for the
  owner
- [64 Splits: render](64-file-splits-render.md): not started; waits for the
  owner
- [65 Splits: engine](65-file-splits-engine.md): not started; waits for the
  owner
- [66 Splits: native GPU](66-file-splits-native-gpu.md): not started; waits for
  the owner
- [67 Splits: shell](67-file-splits-shell.md): not started; waits for the owner
- [68 Splits: libraries](68-file-splits-libraries.md): not started; waits for
  the owner
- [69 Splits: apps](69-file-splits-apps.md): not started; waits for the owner
- [70 Splits: web and CI](70-file-splits-web-and-ci.md): not started; waits for
  the owner
