# D3D12 on hardware: what is unsettled

2026-11-02

The suites passed on an RX 7900 XTX (driver 32.0.21036.18) on 2026-11-02, all
but `crcbl-dx12`'s two debug-layer self-tests
([no layer here](windows-graphics-tools.md)).

On an RX 9060 XT (driver 32.0.32031.5009), 2026-12-26, the draw-gen (20), mesh
(123), forward (55) and render (105) suites passed every test at `e50dbc5f`, and
`crcbl-dx12`'s device tests failed only through timestamp faults in the tests
and through failed device opens ([CI notes](../ci.md)). With the timestamp and
capability tests since fixed, the HAL seam suite passed 32 of 32, with 22
capabilities driven and 3 unexercised (`MeshShading`, `TaskShaderStage`,
`BinarySemaphore`), its capability test passed 50 times over, and `crcbl-dx12`'s
three timestamp tests passed 200 times each. `swapchain::tests` passed there too
(7 of 7, the four window tests included, with desktop tests allowed). The two
debug-layer self-tests failed, since the layer was not installed yet
([validated runs](windows-graphics-tools.md)).

- On the RX 9060 XT, the HAL seam suite, and its capability test 50 times over,
  are owed a run with the empty compute and clear-only timestamp pairs, which
  have not run on that card.
- `plan_barriers` records nothing between two copies into the same bytes, and
  the documentation does not settle whether D3D12 orders them.
  `a_second_copy_into_the_same_bytes_lands_after_the_first` has not failed on
  the 7900 XTX, the 9060 XT or WARP; if another GPU fails it, add a barrier.
- No CI job runs D3D12 on hardware (`windows-latest` has no GPU).
- The backend plan's frame-time bar, within about 15% of Vulkan's on comparable
  hardware, was never run on the scene it named (the
  [GPU-driven rendering](../rendering.md#what-the-deleted-gpu-driven-rendering-plan-left-behind-2026-09-24)
  exit criteria). A sample's whole GPU frames on the 7900 XTX are inside it
  ([rendering notes](../rendering.md), _The mesh path against IndirectCount_).
  Metal has no Vulkan to be held against on a Mac.
- The register check at pipeline creation refuses a container with no `PSV0`
  part, and its hint lists every same-class binding, long for the mesh layout.
- `renderer_registers` does not build `wind.slang`'s compute pipeline: only the
  wind test defines its layout, so a device alone compares it. It waits for a
  renderer-side wind pass.
