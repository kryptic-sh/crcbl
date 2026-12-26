# CI runs that still owe a verdict

2026-12-26

The session that landed `d3d12e27` to `8b0740d5` ended before CI did. Read each
run's jobs, fix what is red before other work, then delete this item.

- [Full run on `8b0740d5`](https://github.com/kryptic-sh/crcbl/actions/runs/51951382267),
  started by hand, so later pushes don't cancel it. It is the full gate for that
  whole batch: the null, D3D12 and Vulkan device splits, the Metal and D3D12
  feature grants, the timestamp tests and the plan names in comments. Locally
  only Linux and lints for Windows and macOS ran, with CI's WARP job on the
  D3D12 slices.
- [The Mac jobs on `7802ca62`](https://github.com/kryptic-sh/crcbl/actions/runs/51946286233),
  the merge of pull request 102. `mtl-hardware-e2e` in the full run above is the
  first run of the reworded Metal refusals and of
  `the_query_slice_refuses_for_the_device_or_builds_the_object`.
- [Full run on `e50dbc5f`](https://github.com/kryptic-sh/crcbl/actions/runs/51941397773),
  the same splits earlier; the first run replaces it.
- Pages on the newest commit of `main`.

A Mac job that ends as cancelled with no steps was never given a runner: rerun
it once its run has finished. Also unchecked: that a complete Linux job saves
the full sample shelf cache (`viewer-shelf-…`) and a later one restores it.
