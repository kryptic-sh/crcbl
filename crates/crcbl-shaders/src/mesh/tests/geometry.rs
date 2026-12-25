//! Demo geometry: cube, pyramid, and open box.

use super::super::shapes::{H, PYRAMID_BASE_Y, QUAD_UV, TRIANGLE_UV, triangle_normal};
use super::super::*;

/// Every coordinate this module's meshes carry survives the trip through
/// [`demo_uv_range`], which is what says that one range really does cover
/// all three.
///
/// The open box is the one that could drift: its coordinates are generated
/// from [`OPEN_BOX_SUBDIVISIONS`] rather than read out of a table, so a
/// subdivision count that stopped reaching the edges — or a face laid out
/// past them — would be a mesh quantised against a range that does not
/// contain it, and every lane would clamp to an edge instead.
#[test]
fn the_demo_meshes_are_authored_on_the_range_they_declare() {
    let range = demo_uv_range();
    assert_eq!(range, UvRange::from_uvs(&[[0.0, 0.0], [1.0, 1.0]]));
    let step = 1.0 / OPEN_BOX_SUBDIVISIONS as f32;
    let intended: Vec<(&str, Vec<[f32; 2]>)> = vec![
        (
            "cube",
            FACES.iter().flat_map(|_| QUAD_UV).collect::<Vec<_>>(),
        ),
        (
            "pyramid",
            QUAD_UV
                .into_iter()
                .chain(
                    PYRAMID_SIDE_COLORS
                        .iter()
                        .flat_map(|_| TRIANGLE_UV.into_iter()),
                )
                .collect(),
        ),
        (
            "open box",
            OPEN_BOX_FACES
                .iter()
                .flat_map(|_| {
                    (0..OPEN_BOX_SUBDIVISIONS).flat_map(move |row| {
                        (0..OPEN_BOX_SUBDIVISIONS).flat_map(move |column| {
                            QUAD_UV.into_iter().map(move |uv| {
                                [(column as f32 + uv[0]) * step, (row as f32 + uv[1]) * step]
                            })
                        })
                    })
                })
                .collect(),
        ),
    ];
    for ((name, coordinates), vertices) in
        intended
            .into_iter()
            .zip([cube_vertices(), pyramid_vertices(), open_box_vertices()])
    {
        assert_eq!(
            coordinates.len(),
            vertices.len(),
            "{name} carries a different number of coordinates than vertices"
        );
        for (index, (uv, vertex)) in coordinates.iter().zip(&vertices).enumerate() {
            let decoded = range.decode(vertex.uv0);
            for axis in 0..2 {
                assert!(
                    (decoded[axis] - uv[axis]).abs() <= UvRange::MAX_RELATIVE_ERROR,
                    "{name} vertex {index} decodes {decoded:?} where it was authored {uv:?}"
                );
            }
        }
    }
}

/// Every face is wound counter-clockwise **as seen from outside**, which is
/// what makes back-face culling legal. Checked by the right-hand rule
/// rather than by eye: the cross product of two consecutive edges must point
/// the same way as the declared normal.
#[test]
fn every_face_is_wound_counter_clockwise_from_outside() {
    for face in &FACES {
        let [a, b, c, d] = face.corners;
        let edge = |p: [f32; 3], q: [f32; 3]| [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
        let (u, v) = (edge(a, b), edge(a, c));
        let cross = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let dot = cross
            .iter()
            .zip(&face.normal)
            .map(|(l, r)| l * r)
            .sum::<f32>();
        assert!(
            dot > 0.0,
            "face {} is wound clockwise from outside, so back-face culling \
             would delete it: cross {cross:?} vs normal {:?}",
            face.name,
            face.normal
        );

        // And the fourth corner is coplanar with the first three, or the
        // "quad" is two triangles that do not meet.
        let w = edge(a, d);
        let out_of_plane = w
            .iter()
            .zip(&face.normal)
            .map(|(l, r)| l * r)
            .sum::<f32>()
            .abs();
        assert!(out_of_plane < 1e-6, "face {} is not planar", face.name);
    }
}

/// The diagnostic property the golden images depend on: no two faces share
/// a colour, and every normal is a unit axis.
#[test]
fn faces_are_individually_identifiable() {
    for (index, face) in FACES.iter().enumerate() {
        let length = face.normal.iter().map(|c| c * c).sum::<f32>().sqrt();
        assert!(
            (length - 1.0).abs() < 1e-6,
            "face {} normal is not unit length",
            face.name
        );
        for other in &FACES[index + 1..] {
            assert_ne!(
                face.color, other.color,
                "{} and {} share a colour, so a mirrored axis would be invisible",
                face.name, other.name
            );
        }
    }
    // Opposite faces exist in both directions on every axis, so no
    // orientation is unrepresented.
    let mut normals: Vec<[f32; 3]> = FACES.iter().map(|face| face.normal).collect();
    normals.sort_by(|a, b| a.partial_cmp(b).expect("no NaN in a constant"));
    normals.dedup();
    assert_eq!(normals.len(), 6);
}

/// Every index addresses a vertex that exists. A cube is small enough that
/// an off-by-one would still render *something*, which is why this is
/// checked rather than eyeballed.
#[test]
fn every_index_is_in_range() {
    let vertices = cube_vertices().len();
    for index in cube_indices() {
        assert!(
            (index as usize) < vertices,
            "index {index} addresses past the {vertices} vertices"
        );
    }
}

/// The cube really is centred on the origin and half a unit across, which is
/// what lets the model matrix stay a pure rotation.
#[test]
fn the_cube_is_centred_on_the_origin() {
    let vertices = cube_vertices();
    for axis in 0..3 {
        let sum: f32 = vertices.iter().map(|v| v.position[axis]).sum();
        assert!(sum.abs() < 1e-5, "axis {axis} is off-centre by {sum}");
        let max = vertices
            .iter()
            .map(|v| v.position[axis].abs())
            .fold(0.0f32, f32::max);
        assert!((max - H).abs() < 1e-6, "axis {axis} half-extent is {max}");
    }
}

/// Every pyramid face is wound counter-clockwise as seen from outside, on
/// the same terms as [`every_face_is_wound_counter_clockwise_from_outside`]
/// — a side wound the other way would be culled and the mesh would render
/// with a hole in it.
///
/// Checked against a point known to be *inside* the solid rather than
/// against a declared normal, because the sides' normals are computed from
/// the same winding this is trying to check.
#[test]
fn every_pyramid_face_faces_away_from_the_interior() {
    let vertices = pyramid_vertices();
    let indices = pyramid_indices();
    // Comfortably inside: the base's centre is on the base plane, so this
    // is lifted off it.
    let inside = [0.0f32, PYRAMID_BASE_Y + 0.1, 0.0];
    for triangle in indices.as_chunks::<3>().0 {
        let corner = |slot: usize| {
            let position = vertices[triangle[slot] as usize].position;
            [position[0], position[1], position[2]]
        };
        let (a, b, c) = (corner(0), corner(1), corner(2));
        let normal = triangle_normal(a, b, c);
        let outward: f32 = (0..3)
            .map(|axis| normal[axis] * (a[axis] - inside[axis]))
            .sum();
        assert!(
            outward > 0.0,
            "triangle {triangle:?} is wound towards the interior, so back-face \
             culling would delete it"
        );
        // And the declared normals agree with the winding, or the lighting
        // is inside out on a face that still draws.
        for slot in 0..3 {
            let declared = vertices[triangle[slot] as usize].qtangent.decode().normal;
            for axis in 0..3 {
                assert!(
                    (declared[axis] - normal[axis]).abs() < 1e-4,
                    "vertex {} of {triangle:?} declares {declared:?}, not {normal:?}",
                    triangle[slot]
                );
            }
        }
    }
}

/// The pyramid's counts, and the property that makes it usable as evidence:
/// it shares no colour with the cube, so a frame that drew it from the
/// cube's vertices is a visibly different frame.
#[test]
fn the_pyramid_is_nothing_like_the_cube() {
    assert_eq!(pyramid_vertices().len(), PYRAMID_VERTEX_COUNT);
    assert_eq!(pyramid_indices().len(), PYRAMID_INDEX_COUNT);
    assert_eq!(
        pyramid_vertex_bytes().len(),
        PYRAMID_VERTEX_COUNT * VERTEX_STRIDE
    );
    let vertices = pyramid_vertices();
    for index in pyramid_indices() {
        assert!(
            (index as usize) < vertices.len(),
            "index {index} addresses past the {} vertices",
            vertices.len()
        );
    }
    for color in PYRAMID_SIDE_COLORS.iter().chain([&PYRAMID_BASE_COLOR]) {
        for face in &FACES {
            assert_ne!(
                *color, face.color,
                "the pyramid shares the cube's {} colour, so drawing it from the \
                 cube's vertices would be hard to see",
                face.name
            );
        }
    }
}

/// The open box's counts, its index range, and the property that makes it
/// evidence rather than a third box: no colour it carries belongs to
/// another mesh here.
#[test]
fn the_open_box_is_nothing_like_the_other_two() {
    assert_eq!(open_box_vertices().len(), OPEN_BOX_VERTEX_COUNT);
    assert_eq!(open_box_indices().len(), OPEN_BOX_INDEX_COUNT);
    assert_eq!(
        open_box_vertex_bytes().len(),
        OPEN_BOX_VERTEX_COUNT * VERTEX_STRIDE
    );
    let vertices = open_box_vertices();
    for index in open_box_indices() {
        assert!(
            (index as usize) < vertices.len(),
            "index {index} addresses past the {} vertices",
            vertices.len()
        );
    }
    for (position, face) in OPEN_BOX_FACES.iter().enumerate() {
        for other in &OPEN_BOX_FACES[position + 1..] {
            assert_ne!(
                face.color, other.color,
                "{} and {} share a colour, so a face drawn in another's place \
                 would be invisible",
                face.name, other.name
            );
        }
        for cube in &FACES {
            assert_ne!(face.color, cube.color, "{} is a cube colour", face.name);
        }
        for pyramid in PYRAMID_SIDE_COLORS.iter().chain([&PYRAMID_BASE_COLOR]) {
            assert_ne!(face.color, *pyramid, "{} is a pyramid colour", face.name);
        }
    }
}

/// **Every triangle of a face faces exactly the way that face says**, which
/// is what makes each cluster's normal cone a single direction and its
/// cutoff exactly `1.0` — see `crcbl_shaders::meshlet::open_box_clusters`,
/// whose committed bounds are computed from that claim.
///
/// Checked over the *generated* triangles rather than over
/// [`OPEN_BOX_FACES`]' four declared corners, because the subdivision is
/// what could go wrong: a bilinear step that left the plane, or a quad
/// emitted with its corners transposed, gives a face several normals and a
/// cone wide enough to cull nothing at all.
#[test]
fn every_open_box_triangle_faces_the_way_its_face_says() {
    let vertices = open_box_vertices();
    let indices = open_box_indices();
    let per_face = OPEN_BOX_QUADS_PER_FACE * 6;
    for (triangle, corners) in indices.as_chunks::<3>().0.iter().enumerate() {
        let face = &OPEN_BOX_FACES[triangle * 3 / per_face];
        let corner = |slot: usize| {
            let position = vertices[corners[slot] as usize].position;
            [position[0], position[1], position[2]]
        };
        let normal = triangle_normal(corner(0), corner(1), corner(2));
        for axis in 0..3 {
            assert!(
                (normal[axis] - face.normal[axis]).abs() < 1e-6,
                "triangle {triangle} of the {} faces {normal:?}, not {:?}",
                face.name,
                face.normal
            );
            // And the vertex normals agree with the winding, or the face
            // still draws and is lit inside out.
            for slot in 0..3 {
                let declared = vertices[corners[slot] as usize].qtangent.decode().normal;
                assert!(
                    (declared[axis] - face.normal[axis]).abs() <= QTangent::MAX_COMPONENT_ERROR,
                    "vertex {} of triangle {triangle} declares {declared:?}",
                    corners[slot]
                );
            }
        }
    }
}

/// **Every coordinate of this mesh is a multiple of a quarter**, which is
/// exact in `f32` on every target.
///
/// That is the property `crcbl_shaders::meshlet::open_box_clusters` rests
/// on and `crcbl-scene`'s pin test cashes in: it compares cooked bounds
/// against the builder's for **equality**, so a coordinate that was merely
/// close — anything through `sinf`/`cosf`, whose last place is the
/// platform's business — would make that comparison a portability failure
/// waiting for a runner this team cannot log into.
#[test]
fn every_open_box_coordinate_is_exact_in_f32() {
    for vertex in open_box_vertices() {
        for axis in 0..3 {
            let quarters = vertex.position[axis] * 4.0;
            assert_eq!(
                quarters,
                quarters.trunc(),
                "position {:?} is not on the quarter grid",
                vertex.position
            );
        }
        // The texture coordinates run the same grid over `0..=1`, so a face
        // samples the whole of its layer exactly as the cube's does. On the
        // grid rather than exact in `f32`: an `unorm16` lane is a
        // sixty-five-thousandth of the range and a quarter is not a
        // multiple of it, so what survives quantisation is the coordinate
        // to within one step and not its last bit.
        let uv = demo_uv_range().decode(vertex.uv0);
        for axis in 0..2 {
            let quarters = uv[axis] * OPEN_BOX_SUBDIVISIONS as f32;
            assert!(
                (quarters - quarters.round()).abs()
                    <= UvRange::MAX_RELATIVE_ERROR * OPEN_BOX_SUBDIVISIONS as f32,
                "uv {uv:?} is not on the subdivision grid"
            );
            assert!((0.0..=1.0).contains(&uv[axis]), "uv {uv:?}");
        }
    }
}
