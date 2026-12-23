# Driver bugs to report upstream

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
- **AMD Windows Vulkan** (25.10.36, RX 7900 XTX): `vkCmdCopyQueryPoolResults` is
  not visible through `COPY`/`TRANSFER_WRITE`, so `resolve_query_set` adds an
  all-commands barrier; and a runtime subscript into `cascade_tint`'s static
  table was mistranslated (fixed by constant subscripts, `2ac4b17e`). A
  statistics query pool reset in the same command buffer as its passes loses
  counts (25.10.36 and 25.10.42 on the iGPU); `crcbl_frame::timing` resets a
  frame ahead. None is reported, and no later driver was tried.
- **AMD D3D12** (25.10.36 RX 7900 XTX, 25.10.42 Raphael): every statistics query
  begun after a draw through an amplification stage reads zeros for the rest of
  the list (`a_pass_counted_after_a_mesh_draw_in_the_same_list`); `crcbl-dx12`
  marks them void. WARP counts them. Not reported.
