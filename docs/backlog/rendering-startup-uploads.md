# Start-up uploads that still submit and wait on their own

2026-10-29

`ForwardRenderer` and `UiRenderer` batch their start-up uploads and no longer
wait for them. Left (pikr asked for the first-paint work):

- `upload_page` (build and `replace_page`), `ProbeTable::new`/`fill`,
  `set_grass` and the `MeshPool` uploads still submit on their own. Batching
  every page keeps every staging buffer alive until one submit, so measure peak
  host memory first; the probe clear must stay ordered before the fill.
- Every batched staging buffer lives until the submit, including each
  `DrawGen`'s zeroed LOD group state, which grows with instance capacity; not
  measured.
- `destroy_view` waits for every pending upload, not only its view's.
- ANV's first submission on a fresh device costs 1.8–3.3 ms on the CPU whatever
  it holds (2026-11-04). Only a submit from a second thread during the open
  could hide it; low value until a caller asks.
- `upload_cleared_texture` zeroes a buffer and copies it in; a render-pass clear
  would need no buffer but another `ImageUsage`. Unmeasured.
- Opening the instance before the window's first configure was not designed;
  pikr said it can wait.
