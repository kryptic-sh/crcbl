# Probe volume: the scroll, recapture and visibility gaps

2026-09-05

Decided 2026-09-06, not built:

- **Ring the visibility image and the gathered positions** per frame in flight,
  so `follow_probe_volume` stops draining the device (radv: 1.87 ms of drain for
  0.578 ms of recapture; lavapipe 107.6 for 3.21).
- **An `Authored` volume does not scroll:** `follow_probe_volume` refuses it
  with an `Err`. Today it steps, and the rows it brings in keep the old probes'
  irradiance.

Left:

- Nothing re-captures when static geometry changes, so a wall moved after load
  keeps its old visibility; `probe_capture::record` takes a row list, the caller
  that knows which rows is missing.
- `probe_capture` rebuilds pipelines, atlas and buffers per call (about half a
  small step).
- Nothing scrolls in anger. Decided 2026-09-25: no sample's lighting changes for
  coverage alone, only when its camera outgrows its volume.
- A probe captured in a chunk past the first is never read back (recorded on
  null only); it needs a scene with more probes than one atlas.
- Probes outside cascade 0's camera-following sphere gather nothing in an
  `EveryFrame` volume authored to cover a whole scene.
- The 64-texel cube face was argued, never compared with a ray cast, and the
  maps' memory has no cap once the clipmap chooses the probe count.
