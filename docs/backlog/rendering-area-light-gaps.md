# Area lights: shapes, shadows and antialiasing

2026-08-31

Rectangles are built (LTC).

- **Decided 2026-09-06, not done:** lantern sets `fill: true` on its downlight
  (`room::spot`) and is re-blessed, so a sample exercises the arm.
- Sphere, tube and disc need corners and a shape word in the row, not a second
  fit. Textured lights need a page and a filtered fetch.
- No area light casts a shadow (`shadow::can_be_shadowed`). The usual answer is
  a map from the rectangle's centre plus a contact term.
- `volumetric.slang` scatters a rectangle as a point at its centre; the polygon
  integral per froxel is unpriced.
- **LTC specular is not antialiased** (`specular_aa_kernel` widens only the
  direct GGX lobe): on a fast normal field at low roughness a rectangle aliases.
  It needs a widened perceptual roughness for the table (two square roots and a
  tap) without moving flat goldens, and a fixture with an area light on a
  corrugated surface, of which there is none.
- Unpriced: the browser tier (by ALU count only), and what the branch costs a
  scene with no area light.
