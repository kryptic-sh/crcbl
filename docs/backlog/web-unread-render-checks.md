# WebGPU: render behaviour no gate reads

2026-08-31

`forward_e2e` and `mesh_e2e` never run on WebGPU. The browser gates there are
the demos (`web/tools/browser-e2e.mjs`) and the render harness's golden scenes,
so these are checked on Vulkan, D3D12 and Metal only:

- motion vector values;
- the ambient-occlusion thresholds, and the pixels of the occlusion view (the
  demo gate reads the view's name off the heartbeat);
- the atlas the shadow tile clear leaves (breach records the draw there);
- a probe clipmap scroll;
- the probe updater's bounce: lantern and shard run it there, and no probe value
  is checked.

The render harness draws at one extent, 256x192: the odd-extent goldens
(`EXTENT_ODD`) run natively only.
