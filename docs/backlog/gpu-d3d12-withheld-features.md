# D3D12 records draws it was not granted

2026-12-26

`Dx12CommandEncoder` records two kinds of draw without looking at the granted
features, where `crcbl-vk` refuses each as `HalError::Unsupported`:

- `draw_indirect_count` and `draw_indexed_indirect_count` (`indirect_count`),
  without `Features::DRAW_INDIRECT_COUNT`, which `supports` gates;
- `draw_mesh_tasks` and its indirect twin, without `Features::MESH_SHADER`. No
  mesh pipeline can be built there, but the call is not refused by name.

Read, not run. The seam suite's withheld pass also withholds
`MULTI_DRAW_INDIRECT`, so it leaves `DrawIndirectCount` unexercised and does not
see the first.

To do: a check per verb in `crcbl-dx12`'s `grant` module over the encoder's
`device.caps.features`, recorded so that `finish` returns it, with unit tests.
