# Backlog

Open work only, one line per item: its title, linked to its file in this
directory, and its issue number if it has one. The commit that closes an item
deletes its file and its line.

## Waiting on the owner

- [Publish secrets: the `release` environment or the organisation](ci-publish-secrets-environment.md)
- [CI speed: two calls that trade coverage or process](ci-speed-calls.md)
- [New dependencies asked for, one answer each](dependency-calls.md)
- [Start the file splits, or hold them](file-splits-go-ahead.md)
- [crcbl-image: what `Limits` counts, and JPEG block smoothing](image-limits-and-smoothing-calls.md)
- [crcbl-image without external crates: plan 61's decisions](image-plan-61-decisions.md)
- [Local gate runs fill the disk](local-gate-fills-the-disk.md)
- [Platform scope: iOS, web Caps Lock, AppKit seams, the emoji golden](platform-scope-calls.md)
- [A held weapon reads as glass under reflections: how a game keeps it out](rendering-held-instances-in-reflections.md)
- [The shadow-filter rewrite costs RDNA3 Vulkan about 8% with many lights](rendering-rdna3-fill-light-cost.md)
- [Skinning: a retained skin-binding API](skinning-retained-bindings.md)
- [Published crates' tests read files outside their package](tests-reading-outside-their-package.md)
- [The Windows machine has no D3D12 debug layer](windows-graphics-tools.md)
- [Shadow cadence on the low tier: decided, not built](rendering-shadow-cadence-low-tier.md)
- [Temporal passes: may a frame depend on the frames before it?](rendering-temporal-goldens.md)

## Next

- [Speed up CI: Pages sets the push cycle](ci-speed.md)
- [lyr and pikr: standing requests and what is left](lyr-pikr-open-needs.md)

## Rendering

- [Engine features no game can build on yet](engine-missing-genre-features.md)
- [A failed `ForwardRenderer::build` leaks the probe gather](forward-build-leaks-probe-gather.md)
- [`TransientPool`'s imported-resource ledger grows on every reload](frame-transient-pool-ledger-growth.md)
- [Grass: what the built rungs left](grass-gaps.md)
- [GPU passes: unpriced candidates](perf-candidates-gpu.md)
- [Renderer preparation: unpriced candidates](perf-candidates-renderer.md)
- [Performance work: unmeasured and unexplained](perf-port-unmeasured.md)
- [Performance work is parked: when to reopen it](perf-review-parked.md)
- [The base-colour page fetch skip is still owed](rendering-base-colour-fetch-skip.md)
- [Deformed geometry's clusters are never culled](rendering-deformed-cluster-culling.md)
- [`ViewLighting::Fixed`: what it depends on and lacks](rendering-fixed-view-lighting-gaps.md)
- [The forward shader still spills on ANV](rendering-forward-shader-anv.md)
- [Ranged and flat-dispatch draws: left unverified](rendering-indirect-draw-leftovers.md)
- [Occlusion culling: what is unbuilt or unpriced](rendering-occlusion-cull-gaps.md)
- [Secondary views and the overlay seam: what is missing](rendering-secondary-view-gaps.md)
- [Shadow cache: what is unmeasured or unguarded](rendering-shadow-cache-gaps.md)
- [The sky light has no occlusion](rendering-sky-occlusion.md)
- [Start-up pipelines: what the parallel build left](rendering-startup-pipelines.md)
- [Start-up uploads that still submit and wait on their own](rendering-startup-uploads.md)
- [The engine's own upscale pass is incomplete](rendering-upscale-pass.md)
- [VRAM: candidates, none measured](rendering-vram-candidates.md)
- [Transparent windows and opacity groups: rendering gaps](transparency-and-opacity-rendering-gaps.md)
- [Upscale and SSAO upsample on an iGPU's low tier](upscale-ssao-igpu-cost.md)
- [Water rung 1: artefacts and what no frame has drawn](water-still-pool-gaps.md)
- [Wind: only grass reads the field](wind-field-gaps.md)
- [TAA, temporal SSR and the motion target's consumers are unbuilt](rendering-temporal-passes.md)
- [Planar and cone-traced reflections are unbuilt](rendering-reflection-rungs.md)
- [Reflections: air, fog, the off switch and checks that are missing](rendering-reflections-gaps.md)
- [MSAA rungs are unbuilt; what CMAA2 left](rendering-antialiasing-gaps.md)
- [Colour grading, depth of field and lens artefacts are unbuilt](rendering-colour-grading-and-lens.md)
- [Pass fusion is unbuilt; auto-exposure's gaps](rendering-pass-fusion-and-exposure.md)
- [Bent normals: the channel change and GTSO are decided and unbuilt](rendering-ao-bent-normals.md)
- [Ambient occlusion: unswept bounds and unheld views](rendering-ao-test-gaps.md)
- [Volumetric fog: gaps, and froxel rungs 3 and 4](rendering-volumetric-gaps.md)
- [Area lights: shapes, shadows and antialiasing](rendering-area-light-gaps.md)
- [Atmosphere: the sun disc, the sweep and what no test reads](rendering-atmosphere-gaps.md)
- [Probe volume: the scroll, recapture and visibility gaps](rendering-probe-scroll-and-capture.md)
- [Probe volume: the traced updater and relocation are unbuilt](rendering-probe-traced-updater.md)
- [Contact shadows are built and parked outside the default stack](rendering-contact-shadows.md)
- [Shadow atlas: tile size, demotion and filter gaps](rendering-shadow-atlas-gaps.md)
- [Alpha-mask and double-sided materials: what is not built or drawn](rendering-material-mode-gaps.md)
- [Mip chains are built with each host's `powf`](rendering-mip-chain-powf.md)
- [Quality settings: unread keys and tier rows without a knob](rendering-quality-preset-rows.md)

## GPU backends

- [Adapter choice: what is unbuilt or unverified](adapter-choice-gaps.md)
- [Driver bugs to report upstream](driver-bugs-to-report.md)
- [D3D12 on hardware: what is unsettled](gpu-d3d12-hardware-gaps.md)
- [Lost devices: what is unchecked](gpu-lost-device-gaps.md)
- [Timestamp reads: what the dx12 and vk fixes left open](gpu-query-readback-gaps.md)
- [Metal frames are CPU-bound on the bind path](metal-bind-path-allocations.md)
- [Metal presentation pacing cannot be measured offscreen](metal-presentation-pacing.md)
- [Backend recording and browser glue: unpriced candidates](perf-candidates-backends-browser.md)
- [Committed DXIL cannot be verified on Windows](shader-dxil-windows-verification.md)

## Physics and animation

- [Navigation grids: what EW's ports left](nav-span-grid-gaps.md)
- [Palette and IK cost after the incremental compute](palette-and-ik-compute-cost.md)
- [Contact solver and rigid bodies: left from rungs 0 and 1](phys-contact-solver-leftovers.md)
- [A move ending past a rounded edge's reach falls from the top](phys-departure-drop-long-move.md)
- [Lying capsule: going prone on a slope, and known limits](phys-lying-capsule-gaps.md)
- [The query world does not see all the solver sees](phys-query-world-gaps.md)
- [Candidate sweeps and slide contacts: what they do not answer](phys-sweep-and-slide-gaps.md)
- [Physics against its plan: substeps and `crcbl sim`](phys-world-plan-gaps.md)
- [EW's engaged raid tick p95 rose about 6% in 0.16](physics-engaged-tick-p95-rise.md)
- [Ragdoll joint limits: what the three layers left](ragdoll-joint-limit-leftovers.md)
- [Ragdoll runtime: what `crcbl-ragdoll` left](ragdoll-runtime-leftovers.md)

## UI and text

- [System fonts: lookup and mapping gaps](font-lookup-and-mapping.md)
- [No localisation layer](localisation-layer.md)
- [UI emission and panels: unpriced candidates](perf-candidates-ui.md)
- [Accessibility: AppKit and what the tree does not say](ui-accessibility-gaps.md)
- [Debug overlay: what entity selection does not do](ui-debug-tools-gaps.md)
- [Inspector and `crcbl-reflect`: what they cannot do](ui-inspector-reflect-gaps.md)
- [UI layout, styles and drawing: what is not built](ui-layout-style-draw-gaps.md)
- [Menus and the debug panels on the UI tree: what is left](ui-menu-panel-gaps.md)
- [Pop-ups, drop-downs, tooltips and context menus: what is left](ui-popup-menu-gaps.md)
- [UI scale: what is left](ui-scale-gaps.md)
- [Text shaping, line breaking and bidi: what is not done](ui-text-breaking-and-bidi-gaps.md)
- [Text input and drag-value: what is not built](ui-text-input-gaps.md)
- [Paragraphs, colour emoji and scrollbars: what is not built](ui-text-paragraph-emoji-gaps.md)
- [UI text frame cost: what kept layouts left](ui-text-shaping-cost.md)
- [Valgrind reports uninitialised values in `Ui`, undiagnosed](ui-valgrind-uninitialised-report.md)
- [Tree widgets and focus: what is not built](ui-widget-gaps.md)

## Shell and platforms

- [Windows sees only XInput gamepads](input-gamepads-beyond-xinput.md)
- [Notifications: creating them, and every platform but Windows](notify-create-and-other-platforms.md)
- [Frame pacing when idle or in the background](perf-candidates-loop-pacing.md)
- [Idle inhibit, URL opening, window icon and tearing](shell-desktop-integration.md)
- [Frame pacing, input region and transparency: gaps](shell-frame-pacing-region-transparency.md)
- [Input methods: bugs, X11 client and unverified paths](shell-input-method-gaps.md)
- [A lost window-system connection returns no error to the program](shell-lost-connection-error.md)
- [Panels and popups: what is missing or unverified](shell-panels-popups-gaps.md)
- [Platform paths no test or machine has run](shell-platform-coverage.md)
- [X11: what the RandR `Connection` left](x11-randr-connection-leftovers.md)
- [`WindowState::visible` is true before an X11 window is mapped](shell-window-visible-before-map.md)

## Assets and images

- [`DirSource` blocks, though `AssetSource` promises it never does](assets-dir-source-blocks.md)
- [crcbl-image: decoder and lookup leftovers](image-decoder-leftovers.md)
- [infr's image generation needs from crcbl-image](image-infr-generation.md)
- [crcbl-image JPEG differs from libjpeg-turbo on some files](image-jpeg-libjpeg-differences.md)
- [SVG rendering: what is refused or unverified](image-svg-gaps.md)
- [Item catalogues past `u16` are accepted and corrupted](inventory-catalog-limits.md)
- [Loading, import and cooking: unpriced candidates](perf-candidates-loading.md)
- [glTF import: extensions and attributes not read](scene-gltf-import-gaps.md)
- [No entity hierarchy, attachments or prefabs](scene-hierarchy-and-prefabs.md)

## Audio

- [A lost or switched output device is never recovered](audio-output-device-loss.md)
- [crcbl-mixer: macOS backend and unverified paths](mixer-macos-and-unverified.md)
- [Audio: unpriced candidates](perf-candidates-audio.md)
- [`AudioEvent` carries no bus](audio-event-has-no-bus.md)

## Networking

- [Networking and storage copies: unpriced candidates](perf-candidates-net-storage.md)

## Web

- [The JavaScript syntax check checks almost nothing](web-js-syntax-check.md)
- [A browser cannot copy or paste](web-clipboard.md)
- [The jobs gate's `no-init-tls` red check can still pass](web-jobs-gate-can-miss-tls-sabotage.md)
- [quarry stops drawing after a blur on a Mac, and `probe-macos` is off](web-quarry-stops-drawing-on-mac.md)
- [WebGPU: render behaviour no gate reads](web-unread-render-checks.md)

## CI and release

- [Intermittent CI failures not yet explained](ci-flaky-tests.md)
- [Four CI gaps found by reading](ci-gaps-cron-apt-scripts.md)
- [Scope PR CI runs to the jobs a change needs](ci-scope-pr-runs.md)
- [Shared release actions: what is left to switch](ci-shared-release-actions.md)
- [The shelf fetch can fail the `linux` job by itself](ci-shelf-fetch-network-failure.md)
- [CI's Vulkan layer no longer sees hazards between submissions](ci-vulkan-cross-submission-reach.md)
- [Published crates: `crcbl new`'s dependency and missing READMEs](crates-io-follow-ups.md)
- [Dependencies held back](dependencies-held-back.md)

## Samples and apps

- [Editor: ragdoll rig editing and the drop preview](editor-rig-and-drop-preview-gaps.md)
- [Simulation and sample draws: unpriced candidates](perf-candidates-sim-samples.md)
- [Blessing Quarry's goldens writes one over another](quarry-bless-overwrites-golden.md)
- [Tumble: the rooms and checks not built](tumble-unbuilt-scope.md)
- [Sundial: shadow claims no arm reads](sundial-shadow-test-gaps.md)

## Tooling and docs

- [`crcbl-error`: compile gaps against `thiserror`](crcbl-error-gaps-against-thiserror.md)
- [What the whole-codebase reviews did not read](review-coverage-gaps.md)
- [Stale comments and one rename that waits for a shader edit](stale-source-comments.md)
- [Debug console and autoexec: gaps](tooling-console-gaps.md)
