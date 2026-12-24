# Assets: ids from paths, and what the registry does not do

2026-08-11

- **`AssetId` is still a hash of the path**, so renaming a file orphans every
  reference. Decided: a `crate.glb.meta.ron` sidecar with a random 128-bit GUID,
  minted on first import ([tooling notes](../notes/tooling.md)).
  `AssetId::from_bits` takes it; no reader, writer or registry path prefers it,
  and nothing writes a `.meta.ron`. The same file takes the per-asset LOD
  override (decided 2026-09-25: it scales the runtime selection error, not the
  generator) and whatever the importer's report should persist.
- **`crcbl-assets` ships no browser source:** the viewer writes the adapter over
  `crcbl_store::web::FetchSource` for itself (`FetchAssets` in `shelf.rs`).
- **The exit criterion "no synchronous IO in engine crates"** has no CI gate
  (`DirSource` reaches files through `crcbl_store::NativeStorage`, so a lint on
  `std::fs` would not name it); whoever writes it decides what it forbids.
- `Failed` is terminal: no retry, backoff or "not found" against a transient
  error, which a browser source would need.
- `AssetSource` requires only `Debug` where `StorageSource` requires `Send`;
  adding the bound later breaks implementors. The registry has no size cap,
  eviction or limit on outstanding loads, and `poll` walks every loading entry
  (unmeasured for thousands).
- The viewer's texture watch is the registry's one consumer, and the importer
  reads those images itself, so a document's images are read twice on open.
