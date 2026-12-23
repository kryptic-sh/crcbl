# Deformed geometry's clusters are never culled

2026-11-01

Cluster bounds and normal cones are not produced for deformed geometry, so a
skinned instance is culled whole, by its caller's box, and never by cluster. Do
not mutate a shared source mesh's bounds for one actor. The instance box, and
what a cooked per-clip bound would add, are in
[the skinning prepass](skinning-prepass-gaps.md).
