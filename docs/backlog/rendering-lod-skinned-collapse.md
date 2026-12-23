# LOD: collapse does not carry joint weights

2026-08-27

`crcbl_scene::simplify` carries no skinning weights through a collapse (its
docs), and `lod_resolve` builds the DAG over the bind pose. A skinned mesh needs
each surviving vertex's joint indices and weights, and seams between differently
weighted regions kept, as for UV seams. No skinned asset in the tree has a
generated DAG, so nothing is blocked today.
