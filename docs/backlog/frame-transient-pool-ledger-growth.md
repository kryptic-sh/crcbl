# `TransientPool`'s imported-resource ledger grows on every reload

2026-09-17

`set_imported_image_use` and `set_imported_buffer_use` keep one entry per
generational handle, and only `destroy` clears them. The viewer's reload
replaces renderer resources and keeps its pool, so dead handles accumulate
(reproduced on null; bytes per reload not measured). Give the owner a way to
forget a destroyed handle, or replace an older generation of a reused slot; do
not age entries out, since an idle import may return.
