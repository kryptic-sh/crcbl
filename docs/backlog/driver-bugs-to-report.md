# Two driver bugs to report upstream

2026-10-22

- **The mesh-shader path hangs RADV on RDNA2** (reported by EW, reproduced:
  `quarry --headless --backend vk --force-geometry mesh-shader` on the
  integrated Raphael GPU loses the device after two frames, Mesa 26.2.6).
  `crcbl-vk`'s `quirks::radv_rdna2_family` withholds mesh shading there;
  `CRCBL_VK_MESH_ON_RDNA2=1` turns that off. Usage is inside every reported
  limit, and withholding only the task stage still hung (not re-run). Left: find
  the trigger (`RADV_DEBUG=hang`, a minimal repro), report it to Mesa, and
  recheck after each Mesa upgrade. NAVI21–24, VANGOGH (Steam Deck) and REMBRANDT
  are matched but never run; `vk_e2e`'s mesh tests fail by design on such a
  device without the override, and `vk_e2e` ignores `CRCBL_ADAPTER` (use
  `MESA_VK_DEVICE_SELECT`).
- **NVIDIA's Wayland WSI crashes with a device per window** (615.78, MX550): the
  second presenter's `vkDestroySwapchainKHR` calls a null pointer once the first
  device and instance are gone. `crcbl_app::present::SharedGpu` is the way round
  it. Not reported to NVIDIA. Windows on displays of different GPUs cannot
  share.
