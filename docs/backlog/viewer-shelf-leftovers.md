# Shelf leftovers: the `shasum` branch and the sample gate

2026-12-26

- No CI job runs `tools/fetch-shelf.sh` on macOS, so its `shasum` branch has
  never run there.
- `generate_viewer_model` in `tools/run-samples-windowed.sh` builds a triangle
  for `viewer` to open; the committed Suzanne could replace it.
