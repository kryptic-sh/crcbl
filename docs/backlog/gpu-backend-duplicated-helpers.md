# Duplicated helpers across the GPU backends

2026-12-23

Left out of the [native GPU splits](../plan/file-splits-native-gpu.md) plan: a
move adds no public item. Sharing them is a refactor of its own, after that
plan's moves, and adds public items to `crcbl-hal`.

- `resolve_count`: `crcbl-dx12` and `crcbl-mtl` each carry a clamping form of
  the private one in `crcbl-hal`'s `resource.rs` (and see
  [the clamp](gpu-seam-coverage-gaps.md)).
- `next_owner_id`: one each in the Vulkan, D3D12, Metal and null backends.
- The handle tag, stamp and lookup functions: `crcbl-dx12`'s `handle.rs`, and
  their twins in `crcbl-vk`'s and `crcbl-mtl`'s `device.rs`.
