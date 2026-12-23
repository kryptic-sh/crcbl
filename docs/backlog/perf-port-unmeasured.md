# Performance work: unmeasured and unexplained

2026-10-24

Left by the port of the September campaign and the GPU upload heap.

- **Unexplained:** `forward` on `area-lights-fit` rose 3% on D3D12 with the GPU
  upload heap; the `combined` fixture's serial move+refit slows by about 0.26 ms
  once its queries are parallel (guess: cache traffic between the two CCDs).
  Profile that before parallelising the refit.
- **Unmeasured:** the empty-probe early return's branch on a populated volume
  (no sandbox stress fixture has probes), an adapter without the GPU upload
  heap, Intel or NVIDIA on D3D12, and whether Slang's extra threadgroup arrays
  in the exposure histogram's `clearMain` and `reduceMain` cost occupancy on
  Apple GPUs.
- **Feature costs never priced:** the specular antialiasing term, the area-light
  branch in a scene without one, and contact shadows and the aerial composite in
  a browser.
- **No test:** the `UPLOAD` heap fallback, the `combined` fixture's move+refit
  and query split, and `StartError::Pool`.
