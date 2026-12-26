# Profiler: statistics and capture gaps

2026-10-28

The [profiler](../plan/profiler.md) plan; driver quirks are in
[driver bugs](driver-bugs-to-report.md).

- AMD's Windows Vulkan driver cannot count task and mesh stages
  (`meshShaderQueries = false`); radv, ANV, lavapipe and NVIDIA unchecked. On
  AMD D3D12 a frame with two views counts only the first; recording each view in
  its own command list would count them.
- Metal (statistics and the clock pair) waits for the owner's Mac work; the null
  backend's statistics are untested.
- **Capture:** the clock pair is read once (drift unmeasured), the cost of spans
  and GPU queries is unmeasured, the loop's recording and write have no test,
  and D3D12 ran with no debug layer.
- **The budget trigger cannot catch a late spike**: start-up frames exceed any
  budget, so the capture ends there. Ignore the first frames, or arm it from a
  console line; neither is designed. `--exec "profile_capture <n> <path>"`
  works.
- Declined: exact vertex and clipper counts for a pass mixing vertex and mesh
  draws (`None` until a profile needs them).
