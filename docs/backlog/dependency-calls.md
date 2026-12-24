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
- **`zbus` in `crcbl-notify`**, for Linux
  [notifications](notify-create-and-other-platforms.md). Options: add it; leave
  Linux unbuilt. Recommendation (not an answer): add it at the major version
  `crcbl-shell`'s accessibility already resolves, so the tree gains no second
  copy; lyr's daemon is on zbus 6 and would be ported down.
- **Localisation** ([item](localisation-layer.md)). Options: Fluent; an own
  key-to-string table read through `AssetSource`. Recommendation (not an
  answer): the own table, because `AssetSource` and `HintLabels` already give
  loading and overrides.
- **`socket2` in `crcbl-net`**, for address reuse (more than one LAN announcer a
  machine) and socket buffer sizing ([LAN](net-lan-real-network.md),
  [UDP](net-udp-transport-gaps.md)). Options: add it; have one announcer answer
  for several local hosts (no dependency, and it lifts the one-host limit, not
  the buffer one); keep `std` as it is. Recommendation (not an answer): keep
  `std` as it is, because one host a machine works and a dropped burst only
  costs resends.
- **A percent codec for [non-ASCII asset names](assets-non-ascii-keys.md).**
  Options: add `percent-encoding`; write it. Recommendation (not an answer): add
  it, because encoding is what this tree does not hand-roll.
- **A browser clock** for CPU spans and the debug panel's system times. Options:
  a crate; a `performance.now()` wasm import, which `check-exports.mjs` refuses
  today; leave both untimed. Recommendation (not an answer): leave them until a
  browser trace is asked for, because nothing has asked.
- **`meshopt` in `crcbl-scene`**, for the meshlet
  [spatial pre-sort](rendering-meshlet-gaps.md). The 2026-09-06 record picks it;
  none shows the owner approving the dependency. Its cost (0.7.0, read from
  crates.io on 2026-12-24, not built here): it compiles vendored C++ through
  `cc`, the first C or C++ in this build (`cc` is not in `Cargo.lock`), and the
  viewer's browser build links the meshlet builder. Its build script has a
  `wasm32` path with its own headers, which needs a clang that targets wasm32.
  Options: add it; write a sort by hand. Recommendation (not an answer): add it
  if a `wasm32` build passes on the runners, because a clusteriser is the kind
  of geometry code that passes review and is wrong on the case nobody tried.
