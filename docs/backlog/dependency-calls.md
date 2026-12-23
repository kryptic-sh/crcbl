# New dependencies asked for, one answer each

2026-10-16

Each is a new dependency (or a new edge to one), so it is the owner's call.

- **A fast hasher for crcbl-ui's tree.** SipHash (`hash_of`, `NodeKey` maps) is
  3–4% of a heavy UI frame; see [UI text cost](ui-text-shaping-cost.md).
  Options: add one; keep `DefaultHasher`. Recommendation (not an answer): keep,
  because the measured share is small.
- **`unicode-segmentation` in `crcbl-image`**, so SVG text clusters by UAX #29
  (see [SVG gaps](image-svg-gaps.md)). Options: add it behind `svg-text`; keep
  clusters from bidi classes. Recommendation (not an answer): add it, because
  the workspace already resolves it for `crcbl-ui`.
- **Localisation** ([item](localisation-layer.md)). Options: Fluent; an own
  key-to-string table read through `AssetSource`. Recommendation (not an
  answer): the own table, because `AssetSource` and `HintLabels` already give
  loading and overrides.
