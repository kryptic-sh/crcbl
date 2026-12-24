# Frame graph: unchecked imports and a ledger that only grows

2026-09-17

## The ledger grows on every reload

`set_imported_image_use` and `set_imported_buffer_use` keep one entry per
generational handle, and only `destroy` clears them. The viewer's reload
replaces renderer resources and keeps its pool, so dead handles accumulate
(reproduced on null; bytes per reload not measured). Give the owner a way to
forget a destroyed handle, or replace an older generation of a reused slot; do
not age entries out, since an idle import may return.

## What an import is not checked for

- The buffer half of the import-state rule is not enforced by the compiler: only
  two-frame tests check it. A buffer `InitialClaim` waits for a buffer that
  needs one. The first frame is unchecked by construction.
- `ImportedImage` states no mip or layer count, so a subresource range past them
  is refused for a transient only (`SubresourceOutOfRange`).
