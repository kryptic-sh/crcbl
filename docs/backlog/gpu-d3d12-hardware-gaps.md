# D3D12 on hardware: what is unsettled

2026-11-02

The suites passed on an RX 7900 XTX (driver 32.0.21036.18) on 2026-11-02, all
but `crcbl-dx12`'s two debug-layer self-tests
([no layer here](windows-graphics-tools.md)).

- `plan_barriers` records nothing between two copies into the same bytes, and
  the documentation does not settle whether D3D12 orders them.
  `a_second_copy_into_the_same_bytes_lands_after_the_first` has not failed on
  the 7900 XTX or WARP; if another GPU fails it, add a barrier.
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
