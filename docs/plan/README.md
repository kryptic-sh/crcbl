# Plans

A number names a topic, cited as "topic N" or "stage N", not a place in the
build order: 53 comes before ray tracing, and 62 orders the splits. Samples have
[their own list](sample/README.md).

## Core and tooling

- 01 Foundations: done; record in [backends](../backends.md)
- 06 Assets and scenes: done; record in [tooling](../tooling.md)
- 07 UI and debug tools: done; record in [tooling](../tooling.md)
- 08 Editor: done; record in [editor](../editor.md)
- 11 CLI and headless: done; record in [tooling](../tooling.md)
- 12 Testing: done; record in [process](../process.md)
- [16 Wasm game modules](wasm-modules.md): static `GameModule` built; wasm host
  deferred by the owner
- [21 Jobs and threading](jobs.md): pool, wasm workers, ring, mailbox built;
  pipeline threads, tick ring unbuilt
- [22 Replay](replay.md): recording and re-simulation built; viewers and
  scrubbing unbuilt
- 40 Profiling: done; record in [tooling](../tooling.md)
- 52 Debug console: done; record in [tooling](../tooling.md)
- [60 Profiler](profiler.md): P1, capture, report and trace export built; rest
  open
- [61 crcbl-image without crates](image-without-crates.md): unbuilt; `png` is
  still an external crate

## Rendering

- 03 GPU-driven rendering: done; record in [rendering](../rendering.md)
- 18 Render features: done; record in [rendering](../rendering.md)
- 25 LOD: done; record in [rendering](../rendering.md)
- [29 First-person rendering](first-person-rendering.md): only the secondary
  camera view built
- [33 Decals and carving](decals.md): unbuilt
- [37 Material authoring](material-authoring.md): unbuilt; only `GpuMaterial`
  table and `SurfaceMaterial` exist
- 43 Render standards: done; record in [rendering](../rendering.md)
- 44 Lighting: done; record in [rendering](../rendering.md)
- 45 Shadows: done; record in [rendering](../rendering.md)
- 46 Ambient occlusion: done; record in [rendering](../rendering.md)
- 47 Reflections: done; record in [rendering](../rendering.md)
- 48 Post-processing: done; record in [rendering](../rendering.md)
- 49 Antialiasing: done; record in [rendering](../rendering.md)
- 50 Irradiance probes: done; record in [rendering](../rendering.md)
- 51 Volumetrics: done; record in [rendering](../rendering.md)
- [53 Transparency](transparency.md): alpha mask built; blended pass unbuilt
- [55 Water](water.md): rung 1, the still pool, built; rest unbuilt
- [56 Wind](wind.md): W1 built, grass reads it; W2 to W6 unbuilt
- [57 Grass and vegetation](grass.md): G1 to G3 built; G4 to G6 and trees
  unbuilt
- [58 Hair and fur](hair.md): unbuilt
- [59 Tessellation](tessellation.md): unbuilt

## GPU backends and platforms

- 02 Vulkan backend: done; record in [backends](../backends.md)
- 09 Metal and DX12: done; record in [backends](../backends.md)
- 10 Wasm and WebGPU: done; record in [browser](../browser.md)
- 15 Windowing: done; record in [backends](../backends.md)
- 39 Capabilities: done; record in [backends](../backends.md)
- 41 WebGPU command stream: done; record in [browser](../browser.md)
- 42 Steam: done; record in [backends](../backends.md)
- [54 Android](android.md): unbuilt: no Android shell backend or surface
- [71 Metal](metal.md): the backend is built; verification on a Mac, hardening,
  presentation, performance and counters open

## Simulation, physics and animation

- 04 ECS, server, client: done; record in [simulation](../simulation.md)
- 05 Physics: done; record in [simulation](../simulation.md)
- 13 Audio: done; record in [simulation](../simulation.md)
- 14 Persistence: done; record in [simulation](../simulation.md)
- 17 Animation: done; record in [simulation](../simulation.md)
- 19 Input: done; record in [simulation](../simulation.md)
- [20 Particles](particles.md): CPU staging built; GPU-resident system unbuilt
- [24 Navigation](navigation.md): grid and multi-floor routing built; navmesh
  unbuilt
- [28 Ballistics](ballistics.md): contact events, free flight, dispersion built;
  penetration, armour unbuilt
- [30 Player kit](player-kit.md): unbuilt; `CharacterController` is the seam
  under it
- [34 Inventory and drag-drop](inventory.md): grid kit, grid drag, move protocol
  built; rest open
- [35 Ragdolls](ragdolls.md): runtime, editor preview built; hitbox handoff,
  get-up open
- 36 Contact solver: done; record in [simulation](../simulation.md)
- [38 Weapon kit](weapon-kit.md): unbuilt

## Networking

- 23 Netcode: done; record in [simulation](../simulation.md)
- [26 Prediction and lag compensation](prediction.md): tick alignment built;
  prediction, rewind unbuilt
- [27 Auth](auth.md): transport encryption and `PlayerId` built; no trust tiers
- [31 Visibility culling](visibility-culling.md): unbuilt
- [32 Voice](voip.md): Steam voice and mixer bus built; engine capture, codec
  unbuilt

## File splits

- [62 Files into modules: frame](file-splits.md): in progress; areas 63 to 65
  done
- 63 Splits: WebGPU: done
- 64 Splits: render: done
- 65 Splits: engine: done
- [66 Splits: native GPU](file-splits-native-gpu.md): in progress; N1 to N3 done
- [67 Splits: shell](file-splits-shell.md): not started; next in plan 62's
  order; owner decisions open in the plan
- [68 Splits: libraries](file-splits-libraries.md): not started; queued in plan
  62's order; owner decisions open in the plan
- [69 Splits: apps](file-splits-apps.md): not started; queued in plan 62's
  order; owner decisions open in the plan
- [70 Splits: web and CI](file-splits-web-and-ci.md): not started; queued in
  plan 62's order; owner decisions open in the plan
