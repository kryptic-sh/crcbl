# Plans

Plans are grouped by area. In each group but the file splits, the finished plans
come first and the open ones follow, an open plan after the open plans of its
group that the docs say it needs. The file splits list their frame first, then
follow the order [file-splits](file-splits.md) gives its areas. The docs give no
order between the groups or between plans that do not need each other, so the
listing is not a queue. Code comments still cite the plans by their old numbers.
Samples have [their own list](sample/README.md).

## Core and tooling

- Foundations: done; record in [backends](../backends.md)
- Assets and scenes: done; record in [tooling](../tooling.md)
- UI and debug tools: done; record in [tooling](../tooling.md)
- Editor: done; record in [editor](../editor.md)
- CLI and headless: done; record in [tooling](../tooling.md)
- Testing: done; record in [process](../process.md)
- Profiling: done; record in [tooling](../tooling.md)
- Debug console: done; record in [tooling](../tooling.md)
- [Wasm game modules](wasm-modules.md): static `GameModule` built; wasm host
  deferred by the owner
- [Jobs and threading](jobs.md): pool, wasm workers, ring, mailbox built;
  pipeline threads, tick ring unbuilt
- [Replay](replay.md): recording and re-simulation built; viewers and scrubbing
  unbuilt
- [Profiler](profiler.md): P1, capture, report and trace export built; rest open
- [crcbl-image without crates](image-without-crates.md): unbuilt; `png` is still
  an external crate

## Rendering

- GPU-driven rendering: done; record in [rendering](../rendering.md)
- Render features: done; record in [rendering](../rendering.md)
- LOD: done; record in [rendering](../rendering.md)
- Render standards: done; record in [rendering](../rendering.md)
- Lighting: done; record in [rendering](../rendering.md)
- Shadows: done; record in [rendering](../rendering.md)
- Ambient occlusion: done; record in [rendering](../rendering.md)
- Reflections: done; record in [rendering](../rendering.md)
- Post-processing: done; record in [rendering](../rendering.md)
- Antialiasing: done; record in [rendering](../rendering.md)
- Irradiance probes: done; record in [rendering](../rendering.md)
- Volumetrics: done; record in [rendering](../rendering.md)
- [First-person rendering](first-person-rendering.md): only the secondary camera
  view built
- [Material authoring](material-authoring.md): unbuilt; only `GpuMaterial` table
  and `SurfaceMaterial` exist
- [Decals and carving](decals.md): unbuilt
- [Transparency](transparency.md): alpha mask built; blended pass unbuilt
- [Wind](wind.md): W1 built, grass reads it; W2 to W6 unbuilt
- [Water](water.md): rung 1, the still pool, built; rest unbuilt
- [Grass and vegetation](grass.md): G1 to G3 built; G4 to G6 and trees unbuilt
- [Hair and fur](hair.md): unbuilt
- [Tessellation](tessellation.md): unbuilt

## GPU backends and platforms

- Vulkan backend: done; record in [backends](../backends.md)
- Metal and DX12: done; record in [backends](../backends.md)
- Wasm and WebGPU: done; record in [browser](../browser.md)
- Windowing: done; record in [backends](../backends.md)
- Capabilities: done; record in [backends](../backends.md)
- WebGPU command stream: done; record in [browser](../browser.md)
- Steam: done; record in [backends](../backends.md)
- [Android](android.md): unbuilt: no Android shell backend or surface
- [Metal](metal.md): the backend is built; verification on a Mac, hardening,
  presentation, performance and counters open

## Simulation, physics and animation

- ECS, server, client: done; record in [simulation](../simulation.md)
- Physics: done; record in [simulation](../simulation.md)
- Audio: done; record in [simulation](../simulation.md)
- Persistence: done; record in [simulation](../simulation.md)
- Animation: done; record in [simulation](../simulation.md)
- Input: done; record in [simulation](../simulation.md)
- Contact solver: done; record in [simulation](../simulation.md)
- [Particles](particles.md): CPU staging built; GPU-resident system unbuilt
- [Navigation](navigation.md): grid and multi-floor routing built; navmesh
  unbuilt
- [Ballistics](ballistics.md): contact events, free flight, dispersion built;
  penetration, armour unbuilt
- [Player kit](player-kit.md): unbuilt; `CharacterController` is the seam under
  it
- [Inventory and drag-drop](inventory.md): grid kit, grid drag, move protocol
  built; rest open
- [Ragdolls](ragdolls.md): runtime, editor preview built; hitbox handoff, get-up
  open
- [Weapon kit](weapon-kit.md): unbuilt

## Networking

- Netcode: done; record in [simulation](../simulation.md)
- [Prediction and lag compensation](prediction.md): tick alignment built;
  prediction, rewind unbuilt
- [Auth](auth.md): transport encryption and `PlayerId` built; no trust tiers
- [Visibility culling](visibility-culling.md): unbuilt
- [Voice](voip.md): Steam voice and mixer bus built; engine capture, codec
  unbuilt

## File splits

- [Files into modules: frame](file-splits.md): in progress; the WebGPU, render
  and engine splits done
- Splits: WebGPU: done
- Splits: render: done
- Splits: engine: done
- [Splits: native GPU](file-splits-native-gpu.md): in progress; all non-Metal
  slices (`N1`–`N14`, `N16`–`N22`, `N24`, `N25` non-Metal, `N26` non-Metal),
  Metal slices `N15`, `N25` mtl and `N26` mtl done; Metal slice `N23` remains
  open
- [Splits: shell](file-splits-shell.md): not started; next in the frame's order;
  owner decisions open in the plan
- [Splits: libraries](file-splits-libraries.md): not started; queued in the
  frame's order; owner decisions open in the plan
- [Splits: apps](file-splits-apps.md): not started; queued in the frame's order;
  owner decisions open in the plan
- [Splits: web and CI](file-splits-web-and-ci.md): not started; queued in the
  frame's order; owner decisions open in the plan
