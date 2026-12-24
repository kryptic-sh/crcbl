# A reused mesh id names the new mesh

2026-09-06

A mesh id in the GPU table is a bare `u32` with no generation. A freed id draws
nothing; once the slot is reused, an instance still holding the old id draws the
new mesh, silently (`mesh_pool.rs`'s module docs). `MeshHandle` is generational,
the id that reaches the GPU is not.

The fix is a generation in the id or an epoch word in the table entry. Choose it
together with the cull pass's instance record, whose width it decides.
