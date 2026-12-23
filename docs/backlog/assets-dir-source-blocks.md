# `DirSource` blocks, though `AssetSource` promises it never does

2026-09-17

`DirSource::read` is a synchronous `std::fs::read`. The native viewer opens
documents on a worker, but its texture watch (`apps/viewer/src/textures.rs`)
polls a registry over a `DirSource` on the frame. No stall has been measured.
Either a queued native source that answers `StorageError::Pending`, or narrower
documentation; the second alone leaves the latency requirement unmet. Keep key
containment and request deduplication.
