# D3D12 is held against a golden only, never a live render

2026-08-27

The cross-backend gate runs `web/run-cross-backend-e2e.sh --reference vk` and
`--reference mtl` (`pages.yml`); D3D12 has no arm, only committed goldens, which
cannot see a divergence blessed into them. The `SV_InstanceID` class of bug rule
5 exists for would ship.

**A `--reference dx12` arm on Windows is deliberately not done.** There the
browser is on SwiftShader and WARP would be the reference, two different
software rasterisers, so the comparison would be weak and would need its own
excuse list; the goldens cover the platform. Revisit only if a Windows runner
with a GPU appears. Also parked under the D3D12 deferral
([backends notes](../notes/backends.md), _What the deleted
09-backends-metal-dx12 plan left behind_).

The same gap holds the DXIL: `libdxil` signs it, and no gate compares what it
means with the other targets.
