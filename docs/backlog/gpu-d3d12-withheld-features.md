# D3D12 does not refuse features it was not granted, and CI cannot see it

2026-12-26

**The CI step runs nothing.** In `ci.yml`'s `dx12-e2e` job, "Check the refusal
half of the parity contract on WARP" is the one step without `shell: bash`, so
PowerShell is handed the `.sh` file and the step passes without a test. It was
found in the log of pull request 102's run, where it ended in under a second
with no test output.

**D3D12 would fail it**, read from `crates/crcbl-dx12/src/device.rs` and not
run:

- `PolygonMode::Line` and depth-clamp pipelines are built without looking at the
  granted features.
- `create_sampler` answers anisotropy it was not granted with
  `InvalidDescriptor`, where the seam suite accepts only `Unsupported`.
- `create_query_set` builds timestamp and pipeline-statistics sets without
  looking at `TIMESTAMP_QUERY` or `PIPELINE_STATISTICS_QUERY`, though `supports`
  gates both; the shared `QueryKind::check_supported` refuses only occlusion.
- `create_mesh_pipeline` does not look at `MESH_SHADER` or `TASK_SHADER`, which
  `Device::create_mesh_pipeline`'s contract requires. The shared `check_entries`
  refuses a bind-group layout that names those stages, so only layouts that
  don't name them get through. The step would not catch this one: the seam suite
  leaves both capabilities unexercised.

To do, in one change:

- Add `shell: bash` and the refusals, with a unit test that needs no device for
  each. Pattern: `crcbl-mtl`'s `quirk::check_depth_clamp`, a free function over
  the descriptor and the granted `Features`, and its test.
- Correct two texts that say the step works: "each job got the narrow step, so
  the fix is exercised rather than asserted" under _What the withheld-features
  pass still reports_ in `docs/backends.md`, and the comment in `crcbl-dx12`'s
  `create_semaphore` ("held to it by the same step on its own CI job").
- Add a guard so that the next step handing a script to PowerShell cannot pass
  silently. This is the only one in any workflow today.

Order: after N5 and N6 of the
[native GPU splits](../plan/file-splits-native-gpu.md) plan, which split that
file and go ahead of the Vulkan slices when a D3D12 fix is waiting.
