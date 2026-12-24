# LOD: collapse carries no seams, materials or joint weights

2026-08-27

`crcbl_scene::simplify` carries no skinning weights through a collapse (its
docs), and `lod_resolve` builds the DAG over the bind pose. A skinned mesh needs
each surviving vertex's joint indices and weights, and seams between differently
weighted regions kept, as for UV seams. No skinned asset in the tree has a
generated DAG, so nothing is blocked today.

Nor are UV and normal seams or material boundaries constrained: the function is
handed neither, so a seam that shares positions drifts (split vertices are
locked only by the index topology). Borders are locked. Two shapes: hand
`simplify` the attributes and refuse a collapse across a discontinuity, or
derive the seam edges and pass them to `simplify_with_locked_edges` (smaller,
but freezes them). Golden meshes for the result, and the quadric extended over
attributes if position error proves too coarse.

`simplify` also compares vertices by index, so coincident duplicates read as two
surfaces whose edges are borders and locked; and no test or benchmark runs it on
an authored asset (the `lod gen` CLI tests import synthetic grids).

Waiting on it: quarry's seam review and its one skinned prop (in the DAG, posed,
drawn on every `GeometryPath` with a golden each).
