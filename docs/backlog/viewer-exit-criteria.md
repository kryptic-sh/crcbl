# Viewer: three exit criteria unmet

2026-08-27

- **The Khronos suite is a measurement, not a gate.** The bar is at least 90% of
  `glTF-Sample-Assets` loading without a crash, each failure naming the file,
  the feature and the reason. Owed: a script at a pinned commit loading every
  model through `model::load`, the figure and reasons recorded in
  [the samples notes](../notes/samples.md).
- **The hot-reload loop (Blender, re-export, live update) was never recorded**;
  milestone 3 asks for the recording.
- **"Usable with zero instructions" was never tried:** one observed session,
  native and on `/demos/viewer/`, with someone new to the tool. Suspect: the
  native build says nothing on screen about dropping a file (the web page's hint
  does, with the keys).
- By hand on 2026-08-19, then after two importer fixes, 117 of the 118 models
  with a `glTF-Binary` variant loaded and drew. The one left is a
  [non-ASCII name](assets-non-ascii-keys.md). The importer's skip messages are
  asserted for their shape, not against what real documents print.
