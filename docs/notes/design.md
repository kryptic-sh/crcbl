# Design — locked decisions and principles

What the whole engine is built to: a cross-platform GPU rendering and game
engine in Rust, written from scratch as a learning exercise. Rendering has
first-class pillars beside it: from-scratch physics and audio, CLI and headless
control of the engine and the editor, and test infrastructure. It is 3D-first;
2D is an orthographic projection with `z` as the z-index. The server is
authoritative from day one. Read this before changing the architecture.

## Locked decisions

| Area         | Decision, and why                                                                                                                                                                                                                   | Details                                                                                                     |
| ------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| Vulkan layer | Raw Vulkan through `ash`: GPU-driven rendering needs bindless, indirect draws and fine-grained synchronisation, which `wgpu` abstracts away                                                                                         | [backends](backends.md)                                                                                     |
| Windowing    | Our own `crcbl-shell`, _bindings, not frameworks_; two modes, windowed and borderless with a render scale, and no exclusive fullscreen                                                                                              | [backends](backends.md)                                                                                     |
| GUI          | Our own immediate-mode GUI with block and span nodes, a flexbox subset and `.css` stylesheets with hot reload; the editor, debug tools and HUDs share one draw path                                                                 | [tooling](tooling.md)                                                                                       |
| Math         | `glam`: SIMD, the ecosystem's standard, no reason to hand-roll                                                                                                                                                                      |                                                                                                             |
| Scene format | Open sources (glTF, WAV, PNG), our own cooked forms; a scene is a `.scn/` directory of RON chunks, one per system, written deterministically with stable ids, for clean diffs and merges. RON for entity data, TOML for flat config | [leftovers](../backlog/assets-scene-format-leftovers.md), [bake](../backlog/assets-bake-and-cooked-mesh.md) |
| ECS          | System-owned arrays: a system holds its data (SoA), not objects with components attached                                                                                                                                            | [simulation](simulation.md)                                                                                 |
| Networking   | Server-authoritative behind a transport seam: single player is an in-memory channel, a real network is the same interface                                                                                                           | [simulation](simulation.md)                                                                                 |
| Browser      | WebGPU through our own command stream (`crcbl-webgpu`), not a `wgpu` wrapper, so native has no portability fallback: `crcbl-vk`, `crcbl-mtl` and `crcbl-dx12` are the native set. Web builds have no networking                     | [browser](browser.md)                                                                                       |
| Physics      | Our own `crcbl-phys`, layered L0 to L3: sector-tiled `WorldPos` for galaxy scale, simulator-grade forces, CCD, `f64` positions, same-binary determinism                                                                             | [simulation](simulation.md)                                                                                 |
| Audio        | Our own `crcbl-audio`: a deterministic cue grammar players can learn, not realistic HRTF; `cpal` and AudioWorklet only at the device seam                                                                                           | [simulation](simulation.md)                                                                                 |
| CLI          | The `crcbl` binary drives everything: editor edits are commands, so the CLI is one more client                                                                                                                                      | [tooling](tooling.md), [editor](editor.md)                                                                  |
| Testing      | Unit, property and end-to-end tests per subsystem, with golden images, golden audio buffers and determinism hashes                                                                                                                  | [process](process.md)                                                                                       |
| Persistence  | `crcbl-store`: a save is a snapshot in a versioned container, settings are layered TOML, storage is asynchronous (platform directories or OPFS), writes are atomic                                                                  | [simulation](simulation.md)                                                                                 |
| Game modules | Game logic as wasm modules behind a flat FFI, any language; the engine owns all state. The wasm host is deferred, and the static `GameModule` binding is what stands                                                                | [plan 16](../plan/16-wasm-modules.md)                                                                       |

## Core principles

1. **GPU-bound by default.** Anything that can run on the GPU does, with few
   host-GPU round trips, and the CPU records a nearly constant-size command
   stream. Persistent mapping, bindless, multi-draw-indirect and compute culling
   carry it natively; WebGPU has only the last, so the browser runs the degraded
   path, chosen by capability rather than by platform ([backends](backends.md)).
2. **The backend seam is a trait boundary, not a compile flag.** `crcbl-hal` is
   the contract, and no code above it names a backend's type.
3. **The server is the game.** It owns the simulation; the client renders and
   sends inputs. Single player is both in one process over an in-memory channel.
4. **Debug tools are load-bearing.** Debug draw, GPU timers, the profiler and
   inspectors are built with each system, not bolted on.
5. **The editor is a client of the engine**, using the renderer, GUI, ECS and
   server loop a shipped game uses.
6. **Physics is simulation, and simulation is the server.** Physics systems are
   server-side ECS systems, replicated and hashed per tick. The world is
   sector-tiled from the core types up.
7. **Nothing is GUI-only.** Every engine and editor capability works headless
   through the `crcbl` CLI, over the GUI's own command protocol. One that only
   works with a window is a regression.
8. **Audio is information.** The spatializer is a cue grammar; sounds are meant
   to be server events rendered by the client, like graphics
   ([not yet sent](../backlog/audio-event-has-no-bus.md)).
9. **Untested is unfinished.** Each subsystem ships its tests with it, and the
   samples double as fixtures.
10. **Game logic is a guest.** The engine owns all state, so hot reload, saves,
    replication and sandboxed modding follow; one API, static for development
    and wasm for shipping and mods.
