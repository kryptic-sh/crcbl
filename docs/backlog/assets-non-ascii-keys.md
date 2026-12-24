# Non-ASCII asset names are refused; percent-encoding is not built

2026-09-06

**Decided 2026-09-06:** they must load, by percent-encoding on the way in, so
the key stays ASCII while the file does not. The refusal is
`crcbl_store::web::canonical_key`, hit by `DirSource::read`, the importer's
`uri_sibling` and the viewer's `model::load`. Where the fix lands, and why the
traversal tests survive it, is in [the tooling notes](../notes/tooling.md).

It also changes the viewer's `USAGE`. Gate it with a fixture shaped like the
corpus's `Unicode❤♻Test`. The codec is a [dependency call](dependency-calls.md).
