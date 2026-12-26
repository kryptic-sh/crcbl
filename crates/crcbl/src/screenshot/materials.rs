//! Material fixtures: [`Scene::AlphaMask`] and [`Scene::DoubleSided`].

use super::build::forward_renderer;
use super::*;

/// [`Scene::AlphaMask`]'s page layer, in the description `alpha_mask_scene`
/// builds.
///
/// The demo scene's one layer and this one after it, so
/// `crcbl_render::scene::CHECKER_LAYER` keeps the index it has always had —
/// [`AREA_FLOOR`](super::lights::AREA_FLOOR)'s arrangement, one page along.
const ALPHA_MASK_LAYER: u32 = 1;

/// [`ALPHA_MASK_LAYER`]: one column of texels at alpha `0x00` and one at
/// `0xFF`, at the same white RGB.
///
/// **A straight cut and not a speckle.** `crcbl_render::scene::PAGE_EXTENT` is
/// two texels a side and the page is read through the renderer's trilinear
/// sampler, so a single transparent texel would arrive as a blend of its
/// neighbours and the mip chain would average it away entirely. Half the layer
/// is the one shape that survives both: the sampled alpha is exactly `0` for
/// the first quarter of the axis, exactly `1` for the last quarter and a ramp
/// between, so the cut against `alpha_cutoff` lands on the plane where the ramp
/// crosses it — the middle of the plate — however the sampler filters.
///
/// The cut is in **u**, which on the cube's `+Y` face runs along `+x` — see
/// `crcbl_shaders::mesh::cube_vertices`, whose quad puts `u = 0` at `-x`. So
/// the transparent half is the plate's `-x` half, which
/// [`alpha_camera`](fn@alpha_camera)'s framing puts on the **right** of the
/// frame.
///
/// **Every texel's RGB is [`PageDesc::WHITE`]**, cut and kept alike, which is
/// what makes the hole an absence rather than a colour. A layer whose
/// transparent half were also a different colour would draw very nearly this
/// picture with the discard wired to nothing, and every band below would still
/// read what it expects.
///
/// [`PageDesc::WHITE`]: crate::render::scene::PageDesc::WHITE
const ALPHA_MASK_TEXELS: [u8; 16] = [
    0xFF, 0xFF, 0xFF, 0x00, // (0, 0) — cut
    0xFF, 0xFF, 0xFF, 0xFF, // (1, 0) — kept
    0xFF, 0xFF, 0xFF, 0x00, // (0, 1) — cut
    0xFF, 0xFF, 0xFF, 0xFF, // (1, 1) — kept
];

/// [`Scene::AlphaMask`]'s floor row, in the description `alpha_mask_scene`
/// builds.
pub(super) const ALPHA_FLOOR: usize = 3;

/// Its masked plate's row, the one past the floor's.
pub(super) const ALPHA_PLATE: usize = 4;

/// The base-colour factor [`Scene::AlphaMask`]'s floor shades through.
///
/// A **grey** factor rather than a tint, on [`AREA_ALBEDO`](super::lights::AREA_ALBEDO)'s terms exactly: the
/// floor's colour is then the cube's own `+Y` face and nothing else, and the
/// plate is the only thing in the frame carrying a hue of its own. Bright rather
/// than dark, because two of this scene's three claims are about a *shadow* on
/// this floor and the third is about seeing it through a hole — all three want
/// the lit floor as far above the ambient as the sun can put it.
const ALPHA_FLOOR_ALBEDO: f32 = 0.8;

/// The base-colour factor [`Scene::AlphaMask`]'s plate shades through.
///
/// **Red against the floor's green, and the hue is what the first claim is read
/// in.** The cube's `+Y` face is `(0.25, 0.80, 0.30)`, so this row's green
/// channel lands near a seventh of the floor's while its red lands above it: a
/// band inside the hole and a band on the solid half of the plate are then
/// separated by a factor in one channel rather than by a brightness a shading
/// bug could also produce. `tests/render_e2e.rs` reads exactly that channel —
/// see its `ALPHA_HOLE_RATIO`.
const ALPHA_PLATE_TINT: [f32; 4] = [1.0, 0.12, 0.12, 1.0];

/// [`Scene::AlphaMask`]'s scene: the engine's own, with the mask layer and the
/// two material rows appended.
///
/// A description of its own for [`Scene::Bloom`]'s reason — this fixture needs
/// materials the demo scene does not have — and it is the only description in
/// this module that appends a **page layer**, because it is the only fixture
/// whose subject is a texel's alpha.
pub(super) fn alpha_mask_scene() -> crate::render::scene::SceneDesc<'static> {
    const {
        let extent = crate::render::scene::PAGE_EXTENT as usize;
        assert!(
            ALPHA_MASK_TEXELS.len() == extent * extent * 4,
            "the mask layer is authored at the page's own extent, and a layer of any other \
             length is refused before a frame is drawn"
        );
    }
    let mut scene = crate::render::scene::demo();
    let mask = scene.page.push_layer(
        crate::render::scene::PageKind::BaseColor,
        &ALPHA_MASK_TEXELS[..],
    );
    debug_assert_eq!(
        mask, ALPHA_MASK_LAYER,
        "the mask is the layer past the demo scene's checker"
    );
    scene.materials.push(crate::shaders::mesh::GpuMaterial {
        base_color: [
            ALPHA_FLOOR_ALBEDO,
            ALPHA_FLOOR_ALBEDO,
            ALPHA_FLOOR_ALBEDO,
            1.0,
        ],
        ..crate::shaders::mesh::GpuMaterial::UNTINTED
    });
    debug_assert_eq!(
        scene.materials.len() - 1,
        ALPHA_FLOOR,
        "the floor row is the one past the demo scene's three"
    );
    scene.materials.push(crate::shaders::mesh::GpuMaterial {
        base_color: ALPHA_PLATE_TINT,
        base_color_texture: mask,
        // The whole of what makes this scene a fixture: without the bit the row
        // is an ordinary opaque one, `MaterialTable::mode` answers `OPAQUE`, the
        // plate's instances scatter into the opaque bucket, and the frame draws
        // a solid plate over a solid shadow.
        flags: crate::shaders::mesh::GpuMaterial::ALPHA_MODE_MASK,
        ..crate::shaders::mesh::GpuMaterial::UNTINTED
    });
    debug_assert_eq!(
        scene.materials.len() - 1,
        ALPHA_PLATE,
        "the plate's row is the one past the floor's"
    );
    scene
}

/// How much [`Scene::AlphaMask`] scales the cube by to get its floor.
///
/// **Deliberately smaller than [`SPOT_FLOOR_SCALE`](super::lights::SPOT_FLOOR_SCALE), and that is a claim rather
/// than a framing choice.** This scene's second claim is that the hole reads as
/// *floor* and not as the frame's clear — which is what a depth prepass that
/// wrote the plate's whole silhouette would leave there — and a claim of that
/// shape needs a band of clear in the same frame to be read against. A floor
/// running past every edge leaves none, so this one stops inside all four: at
/// [`ALPHA_CAMERA_UP`] the frame covers `±1.85` of floor across and `±1.39`
/// along, and the floor reaches `±1.2`.
///
/// Large enough that the plate, the whole of its shadow and every band beside
/// them are on it: the furthest is the shadow's own far edge at `z = -1.01`.
const ALPHA_FLOOR_SCALE: f32 = 2.4;

/// [`Scene::AlphaMask`]'s floor: the cube scaled by [`ALPHA_FLOOR_SCALE`] and
/// dropped so its `+Y` face is the plane `y = 0`.
///
/// [`spot_floor`]'s shape at this scene's own scale — the cube spans half a unit
/// either side of its origin, so the drop is half the scale. Not that helper
/// itself, for the reason [`ALPHA_FLOOR_SCALE`] gives.
pub(super) fn alpha_floor() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, -0.5 * ALPHA_FLOOR_SCALE, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::splat(ALPHA_FLOOR_SCALE))
}

/// How far above the floor [`Scene::AlphaMask`] hangs its plate.
///
/// **This is the separation between the shadow and the thing casting it.**
/// [`alpha_sun`] comes in at 45° with no `x` component, so a caster at height
/// `h` throws its shadow `h` along `-z` — and the plate reaches `0.25` along
/// that axis, so any height past `0.5` puts the shadow clear of the footprint.
/// This is half again as far, which leaves near a quarter of a unit of lit
/// floor between the plate's near edge and its shadow's, wide enough to be
/// legible in the golden.
///
/// Not higher: the shadow's far edge is already at `z = -1.01` and the floor
/// stops at `-1.2`. Past `crcbl_shaders::ssao::RADIUS_DEFAULT`, which is what
/// the occlusion pass gathers within: nothing of the plate is then in reach of
/// the floor under it, so the band inside the hole is lit floor and not a floor
/// darkened by the plate's proximity.
const ALPHA_PLATE_UP: f32 = 0.75;

/// How much [`Scene::AlphaMask`] scales the cube by to get its plate: flat and
/// wide.
///
/// Wide along `x`, which is the axis the mask cuts across, so both halves are
/// tens of pixels wide at the golden suite's 256×192 and a band fits inside
/// each. Short along `z`, which is the axis the shadow travels along, because
/// the gap between the plate and its own shadow is [`ALPHA_PLATE_UP`] less this
/// half-depth — a deeper plate walks its shadow back under itself.
///
/// **Thin, and the thinness was swept rather than picked.** A slab's two faces
/// cast two shadow edges a slab-thickness apart, so at a thickness comparable to
/// the cascade filter's own width the near edge of the shadow is a double edge
/// inside that filter — which is exactly where a last-bit depth difference
/// between the two geometry paths flips a tap. Measured on lavapipe, as the
/// channels `render_e2e.rs`'s
/// `the_alpha_mask_scene_draws_the_same_frame_on_every_geometry_path` reports:
/// `0.02` and `0.24` disagree about **nothing**, `0.12` about one channel by one
/// level, and `0.06` about sixteen channels by up to seven — every one of them
/// along that near edge, and radv answers zero at all four. So the thickness is
/// either well inside the filter or well outside it, and this is the first:
/// `0.02` puts the two edges about one and a half pixels apart at this framing,
/// which is one edge.
///
/// Not zero: a zero-thickness slab has a back face coincident with its front
/// one, and the depth prepass this scene is evidence about would then be
/// measuring z-fighting.
const ALPHA_PLATE_SCALE: glam::Vec3 = glam::Vec3::new(1.4, 0.02, 0.5);

/// [`Scene::AlphaMask`]'s plate: the cube at [`ALPHA_PLATE_SCALE`], centred over
/// the floor's origin at [`ALPHA_PLATE_UP`].
pub(super) fn alpha_plate() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, ALPHA_PLATE_UP, 0.0))
        * glam::Mat4::from_scale(ALPHA_PLATE_SCALE)
}

/// How far above the floor [`Scene::AlphaMask`]'s camera stands.
///
/// Sets the scale of the picture on [`POINT_CAMERA_UP`](super::lights::POINT_CAMERA_UP)'s terms — the frame's
/// short half-axis on the floor is `up * tan(30°)`. High enough that the floor's
/// own edges are inside the frame on all four sides, which is what
/// [`ALPHA_FLOOR_SCALE`] needs of it; low enough that the plate's two halves and
/// the two halves of its shadow are each tens of pixels across.
const ALPHA_CAMERA_UP: f32 = 2.4;

/// The camera [`Scene::AlphaMask`] is drawn with: straight down at the floor, on
/// [`spot_camera`](super::lights::spot_camera)'s terms exactly.
///
/// Overhead so the floor is a plane at a known scale and a pixel maps to a floor
/// position by a division — which is what lets the assertions name the band the
/// hole and its shadow fall in rather than searching for them.
pub(super) fn alpha_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, ALPHA_CAMERA_UP, 0.0),
        target: glam::Vec3::ZERO,
        // `Y` is the view direction, so `up` cannot also be `Y`; `+Z` puts the
        // world's `+Z` axis at the top of the frame, which is the direction the
        // light comes from and so the direction the shadow falls away from.
        up: glam::Vec3::Z,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// The sun [`Scene::AlphaMask`] runs under: [`DirectionalLight::default`]'s
/// colour and ambient, tilted to 45° in the `z` plane alone.
///
/// **No `x` component, and that is the whole of the tilt's job.** The mask's cut
/// runs along `z` at the plate's own `x = 0`, so a sun with an `x` component
/// would slide the shadow's cut away from the plate's and the two bands under
/// the shadow would no longer be the shadow of the two bands on the plate. With
/// the `x` component gone the shadow is the plate translated along `-z` by
/// exactly its height, and every band below is its own mirror one step down the
/// frame.
///
/// 45° rather than steeper, on [`SPOT_SHADOW_LIGHT_AT`](super::lights::SPOT_SHADOW_LIGHT_AT)'s terms: the shadow
/// moves by the caster's height, which is what carries it out from under the
/// plate. Not shallower, which would run the shadow off the floor — see
/// [`ALPHA_PLATE_UP`], where the arithmetic is.
///
/// The colour and ambient are the default sun's rather than a dimmed pair: this
/// scene's claims are ratios between lit floor, shadowed floor and a plate, and
/// each of them is widest under a bright key.
pub(super) fn alpha_sun() -> crcbl_render::DirectionalLight {
    crcbl_render::DirectionalLight {
        direction: glam::Vec3::new(0.0, 1.0, 1.0).normalize(),
        ..crcbl_render::DirectionalLight::default()
    }
}

/// [`Scene::DoubleSided`]'s floor row, in the description
/// `double_sided_scene` builds — the row past the demo scene's three.
pub(super) const DOUBLE_FLOOR: usize = 3;

/// Its single-sided quad row, the one past the floor's.
///
/// Worn by two of the three quads: the one the camera and the sun both see the
/// back of, which is therefore culled everywhere, and the mirror, which is the
/// same row turned over.
const DOUBLE_SINGLE: usize = 4;

/// Its double-sided quad row, the one past that — the same factors with
/// [`GpuMaterial::DOUBLE_SIDED`] set and nothing else.
///
/// **The same factors is the whole of what makes the frame a comparison.** The
/// claim is that the double-sided quad reads what the mirror reads, so a row
/// that also differed in a colour or a roughness would make the two bands
/// incomparable and the claim untestable.
///
/// [`GpuMaterial::DOUBLE_SIDED`]: crate::shaders::mesh::GpuMaterial::DOUBLE_SIDED
const DOUBLE_DOUBLE: usize = 5;

/// [`Scene::DoubleSided`]'s quad, the mesh past the demo scene's four.
pub(super) const DOUBLE_QUAD_MESH: usize = 4;

/// The frame height every pixel figure in this fixture is arithmetic for, on
/// [`SPECULAR_ALIGNED_ROWS`](super::specular::SPECULAR_ALIGNED_ROWS)' terms exactly.
const DOUBLE_ALIGNED_ROWS: f32 = 192.0;

/// The frame width that goes with it.
const DOUBLE_ALIGNED_COLUMNS: f32 = 256.0;

/// The tangent of half [`double_camera`]'s vertical field of view.
///
/// Thirty degrees, written out because a trigonometric function is not `const`.
/// Nothing rests on the last digit: [`double_sided_quad_mesh`] asserts the pixel
/// alignment through the camera's own matrix, so an inaccurate constant here
/// fails there rather than drifting into the golden.
const DOUBLE_TAN_HALF_FOV: f32 = 0.577_350_3;

/// How far above the floor [`Scene::DoubleSided`]'s camera stands, and how far
/// the frame reaches across the floor because of it.
///
/// [`ALPHA_CAMERA_UP`] exactly, and for its reasons — the floor's own edges are
/// inside the frame on all four sides, and each quad and each shadow is tens of
/// pixels across.
const DOUBLE_CAMERA_UP: f32 = ALPHA_CAMERA_UP;

/// How far above the floor the three quads hang.
///
/// [`ALPHA_PLATE_UP`] exactly: [`double_sun`] comes in at 45° with no `x`
/// component, so a caster at height `h` throws its shadow `h` along `-z`, and
/// this height clears the quad's own footprint with a band of lit floor left
/// between the two. Past `crcbl_shaders::ssao::RADIUS_DEFAULT` for that
/// constant's reason as well: the floor under a quad is lit floor and not floor
/// darkened by the quad's proximity.
const DOUBLE_QUAD_UP: f32 = ALPHA_PLATE_UP;

/// How many pixels of the golden frame one world unit **at the quads' height**
/// covers.
///
/// The three quads are one plane at one distance under a camera looking
/// straight down, so their projection is affine and this is the whole of it —
/// [`SPECULAR_ALIGNED_PIXELS_PER_UNIT`](super::specular::SPECULAR_ALIGNED_PIXELS_PER_UNIT)'s arithmetic with the plane's own
/// distance from the eye in place of the plate's.
const DOUBLE_QUAD_PIXELS_PER_UNIT: f32 =
    DOUBLE_ALIGNED_ROWS * 0.5 / ((DOUBLE_CAMERA_UP - DOUBLE_QUAD_UP) * DOUBLE_TAN_HALF_FOV);

/// Half a quad's extent along `x`, in world units — **eleven whole pixels of
/// the golden frame either side of its centre.**
///
/// [`SPECULAR_STRIP_PITCH`](super::specular::SPECULAR_STRIP_PITCH)'s argument at this fixture's scale: Vulkan
/// guarantees only four `subPixelPrecisionBits`, so a vertex at an arbitrary
/// fraction of a pixel snaps to different points on radv's eighth-bit grid and
/// SwiftShader's sixteenth, and a quad edge is the highest-contrast thing in
/// this frame. On an integer coordinate it snaps to the same point on any of
/// those grids. [`double_sided_quad_mesh`] asserts the property through the
/// scene's own camera and model matrices rather than trusting this arithmetic.
///
/// Thirty-six pixels across is wide enough for a band of twenty-four with six
/// clear either side, and narrow enough that three of them and the gaps between
/// them fit inside the floor — see [`DOUBLE_QUAD_AT`].
const DOUBLE_PLATE_HALF_X: f32 = 18.0 / DOUBLE_QUAD_PIXELS_PER_UNIT;

/// Half a quad's extent along `z`, on [`DOUBLE_PLATE_HALF_X`]'s terms and the
/// same size: square, so the shadow it throws is as legible along the axis the
/// sun moves it on as the quad is across it.
const DOUBLE_PLATE_HALF_Z: f32 = DOUBLE_PLATE_HALF_X;

/// How far out along `x` the double-sided quad and its mirror stand, in world
/// units — thirty pixels of the golden frame, and a whole number for
/// [`DOUBLE_PLATE_HALF_X`]'s reason.
///
/// **The pair is symmetric about the frame's axis, and that is what makes the
/// mirror a reference rather than a second reading.** [`double_sun`] has no `x`
/// component and the quads' normals have none either, so under `x → -x` the
/// Lambert term is unchanged, the eye vector's `y` is unchanged and the
/// half-vector's `y` with it — every term of the lobe is the same number on
/// both sides.
///
/// Far enough out that the three quads do not touch: their projected half-width
/// is [`DOUBLE_PLATE_HALF_X`]'s eighteen pixels, so forty-four leaves eight
/// clear between the axis quad and each neighbour. Near enough in that the
/// outer edge at sixty-two pixels is inside the floor's own edge, which
/// [`DOUBLE_FLOOR_SCALE`] puts at about eighty-three.
const DOUBLE_QUAD_AT: f32 = 44.0 / DOUBLE_QUAD_PIXELS_PER_UNIT;

/// How far off a pixel boundary [`double_sided_quad_mesh`] lets a projected
/// vertex sit — [`SPECULAR_ALIGNMENT_SLACK`]'s thousandth of a pixel, for its
/// reason.
const DOUBLE_ALIGNMENT_SLACK: f32 = SPECULAR_ALIGNMENT_SLACK;

/// How much [`Scene::DoubleSided`] scales the cube by to get its floor —
/// [`ALPHA_FLOOR_SCALE`], for that constant's reasons.
const DOUBLE_FLOOR_SCALE: f32 = ALPHA_FLOOR_SCALE;

/// The base-colour factor [`Scene::DoubleSided`]'s floor shades through —
/// [`ALPHA_FLOOR_ALBEDO`]'s grey, so the floor's colour is the cube's own `+Y`
/// face and the quads are the only things in the frame carrying a hue.
const DOUBLE_FLOOR_ALBEDO: f32 = ALPHA_FLOOR_ALBEDO;

/// The base-colour factor all three quads shade through.
///
/// [`ALPHA_PLATE_TINT`]'s red against the floor's green, and for its reason: a
/// band on a quad and a band of floor seen where a quad was culled are then
/// separated by a factor in one channel rather than by a brightness a shading
/// change could also produce. `tests/render_e2e.rs` reads that channel.
const DOUBLE_QUAD_TINT: [f32; 4] = ALPHA_PLATE_TINT;

/// The roughness all three quads shade through.
///
/// **Rough on purpose.** The claim is that the double-sided quad and its mirror
/// read the same brightness, and the two are symmetric about the frame's axis
/// rather than at the same place — so the flatter the specular lobe, the less
/// any residual asymmetry in the frame can separate them. A near-mirror lobe
/// would put the highlight on one of them and not the other.
///
/// Under one, so the row is not the extreme the clamp in `mesh.slang` would
/// pin, and a dielectric — `UNTINTED`'s zero metallic — so the diffuse term
/// carries the band.
const DOUBLE_QUAD_ROUGHNESS: f32 = 0.9;

/// The transform that turns one of [`Scene::DoubleSided`]'s quads over, so its
/// front face and its normal both point up.
///
/// **A rotation, not a mirror.** A half turn about `z` written as a scale by
/// `(-1, -1, 1)`: its determinant is `+1`, so the winding is preserved and the
/// face still faces along its own normal, and every entry is exact in binary so
/// the turned quad's vertices land on the same pixel grid as the others. A
/// negative scale on one axis would flip the winding *and* need the cofactor
/// matrix to carry the normal, which is two ways for a fixture to be measuring
/// its own transform rather than the renderer.
///
/// The quad is centred on its own origin and square, so the turn moves no
/// vertex anywhere the untouched quad does not already reach.
fn double_sided_mirror() -> glam::Mat4 {
    glam::Mat4::from_scale(glam::Vec3::new(-1.0, -1.0, 1.0))
}

/// [`Scene::DoubleSided`]'s quad: one square in the plane `y = 0`, facing `-Y`.
///
/// **Both halves of "facing `-Y`" and they have to agree.** The authored normal
/// is `(0, -1, 0)`, which is what the lighting reads, and the corner order is
/// `crcbl_shaders::mesh`'s own `-Y` face — so the winding the rasteriser reads
/// puts the front face on the same side. A quad whose two disagreed would be
/// drawn by the cull mode of one side and lit by the normal of the other, and
/// nothing in the frame could say which.
///
/// **An open quad and not a slab**, which is what the shadow half of this
/// fixture needs: whichever way a closed solid is lit, some face of it is
/// front-facing to the light, so a cull mode cannot change its shadow. This has
/// one face, and it is turned away from the sun.
///
/// **The cluster carries its real normal cone**, which points the way the face
/// does: straight down, away from a camera above it. That is what makes the
/// mesh path's per-cluster cull the thing this fixture measures — the
/// amplification stage rejects a wholly back-facing cluster, so the
/// double-sided quad reaches the rasteriser only because
/// `mesh_cluster.slang`'s `cone_may_reject` reads the instance's material mode
/// and declines to run the cone test at all. A cone softened here would be a
/// fixture that draws the same frame whether or not that predicate exists.
fn double_sided_quad_mesh() -> crate::render::scene::MeshDesc<'static> {
    use crate::shaders::mesh::MeshVertex;
    use crate::shaders::meshlet::{MeshClusters, Meshlet};

    let range = crate::shaders::mesh::demo_uv_range();
    let tint = [1.0, 1.0, 1.0, 1.0];
    let normal = [0.0, -1.0, 0.0];
    // `crcbl_shaders::mesh`'s `-Y` face corner order, which `0 1 2, 0 2 3`
    // winds counter-clockwise seen from below.
    let corners = [
        [-DOUBLE_PLATE_HALF_X, 0.0, -DOUBLE_PLATE_HALF_Z],
        [DOUBLE_PLATE_HALF_X, 0.0, -DOUBLE_PLATE_HALF_Z],
        [DOUBLE_PLATE_HALF_X, 0.0, DOUBLE_PLATE_HALF_Z],
        [-DOUBLE_PLATE_HALF_X, 0.0, DOUBLE_PLATE_HALF_Z],
    ];
    let vertices: Vec<MeshVertex> = corners
        .iter()
        .zip(&SPECULAR_QUAD_UV)
        .map(|(corner, uv)| MeshVertex::from_normal(*corner, normal, tint, *uv, &range))
        .collect();

    // Every vertex of every placed quad on an integer pixel of the golden
    // frame, checked through the scene's own camera and each instance's own
    // model matrix rather than re-derived from the constants above — which is
    // the check `SPECULAR_STRIP_PITCH` argues for, and the mirror's turn is one
    // of the transforms it has to hold under.
    let clip = double_camera().view_projection(DOUBLE_ALIGNED_COLUMNS / DOUBLE_ALIGNED_ROWS);
    for model in double_sided_quads().map(|(_, model)| model) {
        for corner in &corners {
            let projected = clip * model * glam::Vec4::new(corner[0], corner[1], corner[2], 1.0);
            let ndc = projected.truncate() / projected.w;
            for (coordinate, extent, axis) in [
                (ndc.x, DOUBLE_ALIGNED_COLUMNS, "column"),
                (ndc.y, DOUBLE_ALIGNED_ROWS, "row"),
            ] {
                let frame = (coordinate * 0.5 + 0.5) * extent;
                // A full assertion rather than a debug one, on
                // `specular_plate_mesh`'s terms: the browser gate draws this
                // scene through a second rasteriser in release.
                assert!(
                    (frame - frame.round()).abs() <= DOUBLE_ALIGNMENT_SLACK,
                    "a quad has a vertex at {axis} {frame}, off the pixel grid, so two \
                     rasterisers may put its edge in different pixels: see \
                     DOUBLE_PLATE_HALF_X"
                );
            }
        }
    }

    let mut clusters = MeshClusters::default();
    // `crcbl_scene::meshlet`'s own rule for this cluster, spelled out because
    // this mesh is authored here rather than cooked: the axis is the
    // area-weighted average of the triangles' normals, which for one flat quad
    // is the face normal, and the cutoff is the smallest dot of that with them,
    // which is one. `specular_cluster_bounds` writes that cutoff already and an
    // axis of `+Y`, which is the plate it is named for rather than this quad.
    let bounds = crate::shaders::meshlet::ClusterBounds {
        cone_axis: normal,
        ..specular_cluster_bounds(&corners)
    };
    clusters.clusters.push(
        Meshlet::new(0, 4, 0, 2, bounds)
            .unwrap_or_else(|error| unreachable!("four vertices of fixture geometry: {error}")),
    );
    clusters.vertices.extend_from_slice(&[0, 1, 2, 3]);
    clusters.corners.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    clusters
        .check(vertices.len())
        .unwrap_or_else(|fault| unreachable!("the fixture's own cluster is in range: {fault}"));

    crate::render::scene::MeshDesc {
        label: std::borrow::Cow::Borrowed("double sided quad"),
        geometry: crate::render::scene::Geometry::Flat {
            vertices: std::borrow::Cow::Owned(crate::shaders::mesh::vertex_bytes(&vertices)),
            uv_range: range,
            indices: std::borrow::Cow::Owned(vec![0u32, 1, 2, 0, 2, 3]),
            clusters,
            // No authored tangents, on `specular_plate_mesh`'s terms.
            flags: 0,
        },
    }
}

/// The three quads [`Scene::DoubleSided`] places, as the material row each
/// wears and the transform it wears it at.
///
/// One list because two readers need exactly the same one: the scene builder
/// places them, and [`double_sided_quad_mesh`] projects each corner through
/// each of these matrices to check the pixel alignment. A second copy is a
/// second chance for a transform to move in one and not the other.
///
/// The order is left to right down the `x` axis as the world spells it, which
/// the overhead camera puts **right to left** across the frame — see
/// `tests/render_e2e.rs`'s reader, which is where each band's column comes
/// from.
pub(super) fn double_sided_quads() -> impl Iterator<Item = (usize, glam::Mat4)> {
    [
        // The double-sided one, out along `-x`.
        (
            DOUBLE_DOUBLE,
            glam::Mat4::from_translation(glam::Vec3::new(-DOUBLE_QUAD_AT, DOUBLE_QUAD_UP, 0.0)),
        ),
        // The culled one, on the axis: a single-sided row and the mesh as
        // authored, so both the camera and the sun see its back.
        (
            DOUBLE_SINGLE,
            glam::Mat4::from_translation(glam::Vec3::new(0.0, DOUBLE_QUAD_UP, 0.0)),
        ),
        // The mirror, out along `+x`: the same single-sided row, turned over.
        (
            DOUBLE_SINGLE,
            glam::Mat4::from_translation(glam::Vec3::new(DOUBLE_QUAD_AT, DOUBLE_QUAD_UP, 0.0))
                * double_sided_mirror(),
        ),
    ]
    .into_iter()
}

/// [`Scene::DoubleSided`]'s floor: the cube at [`DOUBLE_FLOOR_SCALE`], dropped
/// so its `+Y` face is the plane `y = 0` — [`alpha_floor`]'s shape at this
/// scene's own scale.
pub(super) fn double_floor() -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(0.0, -0.5 * DOUBLE_FLOOR_SCALE, 0.0))
        * glam::Mat4::from_scale(glam::Vec3::splat(DOUBLE_FLOOR_SCALE))
}

/// The camera [`Scene::DoubleSided`] is drawn with — [`alpha_camera`]'s, at
/// this scene's own height, and straight down for that camera's reason.
pub(super) fn double_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(0.0, DOUBLE_CAMERA_UP, 0.0),
        target: glam::Vec3::ZERO,
        up: glam::Vec3::Z,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// The sun [`Scene::DoubleSided`] runs under — [`alpha_sun`]'s, and for its
/// reason: no `x` component, so each quad's shadow is that quad translated
/// along `-z` by exactly its height and sits directly down-frame of it.
///
/// It is also what puts the sun on the **camera's** side of every quad, which is
/// the whole of the lighting claim: a quad whose authored normal points away
/// from both has a negative Lambert term until something reverses it.
pub(super) fn double_sun() -> crcbl_render::DirectionalLight {
    crcbl_render::DirectionalLight {
        direction: glam::Vec3::new(0.0, 1.0, 1.0).normalize(),
        ..crcbl_render::DirectionalLight::default()
    }
}

/// [`Scene::DoubleSided`]'s scene: the engine's own, with the quad mesh and the
/// three material rows appended.
///
/// A description of its own on
/// [`specular_aa_scene`](super::specular::specular_aa_scene)'s terms — this
/// fixture needs a mesh and materials the demo scene has not got — and the two
/// quad rows differ in one flags word, which is what the frame is a comparison
/// of.
pub(super) fn double_sided_scene() -> crate::render::scene::SceneDesc<'static> {
    use crate::shaders::mesh::GpuMaterial;

    let mut scene = crate::render::scene::demo();
    scene.meshes.push(double_sided_quad_mesh());
    debug_assert_eq!(
        scene.meshes.len() - 1,
        DOUBLE_QUAD_MESH,
        "the quad is the mesh past the demo scene's four"
    );
    scene.materials.push(GpuMaterial {
        base_color: [
            DOUBLE_FLOOR_ALBEDO,
            DOUBLE_FLOOR_ALBEDO,
            DOUBLE_FLOOR_ALBEDO,
            1.0,
        ],
        ..GpuMaterial::UNTINTED
    });
    debug_assert_eq!(
        scene.materials.len() - 1,
        DOUBLE_FLOOR,
        "the floor row is the one past the demo scene's three"
    );
    let quad = GpuMaterial {
        base_color: DOUBLE_QUAD_TINT,
        roughness: DOUBLE_QUAD_ROUGHNESS,
        ..GpuMaterial::UNTINTED
    };
    scene.materials.push(quad);
    debug_assert_eq!(scene.materials.len() - 1, DOUBLE_SINGLE);
    scene.materials.push(GpuMaterial {
        // The whole of what makes this scene a fixture, and the only field that
        // differs from the row above: without the bit the row is an ordinary
        // single-sided one, its quad is culled in every pass, and the frame
        // shows floor where the evidence should be.
        flags: GpuMaterial::DOUBLE_SIDED,
        ..quad
    });
    debug_assert_eq!(scene.materials.len() - 1, DOUBLE_DOUBLE);
    scene
}

// ---------------------------------------------------------------------------
// The double-sided updater fixture
// ---------------------------------------------------------------------------

/// How much [`double_bounce_quad`] scales [`double_sided_quad_mesh`] by, so the
/// square stands nine tenths of the room's height along each of its own axes.
///
/// **Uniform**, which is what lets the fixture turn the quad over with a
/// rotation and leave the authored normal a unit vector on both arms — a
/// non-uniform scale would need the cofactor matrix to carry the normal and the
/// fixture would be measuring that instead of the reflective shadow map.
///
/// Nine tenths rather than the whole: the quad hangs clear of the floor, the
/// ceiling's opening and both `±Z` walls, so no edge of it is coincident with a
/// wall the depth buffer would then have to separate it from.
const DOUBLE_BOUNCE_SCALE: f32 = 0.9 * LEAK_ROOM_HEIGHT / (2.0 * DOUBLE_PLATE_HALF_X);

/// How far in from the `+X` wall's inner face [`double_bounce_quad`] stands, in
/// world units.
///
/// The quad has no thickness, so it needs a gap the depth buffer can resolve
/// against the wall behind it — [`BOUNCE_PANEL_THICKNESS`](super::probes::BOUNCE_PANEL_THICKNESS)'s reasoning for a
/// surface that has none of its own — and small enough that the sun reaching
/// the wall past its edges is the same sliver on both arms.
const DOUBLE_BOUNCE_GAP: f32 = 0.05;

/// The base-colour factor [`double_bounce_forward`]'s quad reflects the sun
/// with — [`BOUNCE_PANEL_GAIN`]'s red, and for its reasons.
const DOUBLE_BOUNCE_GAIN: f32 = BOUNCE_PANEL_GAIN;

/// Where [`double_bounce_forward`] stands its quad, and which way round.
///
/// **One square in one place, turned two ways.** [`double_sided_quad_mesh`]'s
/// authored normal is `-Y`, so a quarter turn about `z` points it at `+X` — into
/// the `+X` wall, away from [`bounce_sun`] — and the opposite quarter turn
/// points it at `-X`, into the sun. The quad is square and centred on its own
/// origin, so the two turns put its four corners on exactly the same four
/// points: what differs between the arms is the normal the lighting reads, the
/// winding the rasteriser reads, and nothing else.
///
/// Both turns are rotations rather than mirrors — determinant `+1` — so the
/// face still faces along its own normal on both arms, which is
/// [`double_sided_mirror`]'s argument at this fixture's scale.
fn double_bounce_quad(mirror: bool) -> glam::Mat4 {
    let turn = if mirror {
        -std::f32::consts::FRAC_PI_2
    } else {
        std::f32::consts::FRAC_PI_2
    };
    glam::Mat4::from_translation(glam::Vec3::new(
        0.5 * LEAK_ROOM_WIDTH - DOUBLE_BOUNCE_GAP,
        0.5 * LEAK_ROOM_HEIGHT,
        0.0,
    )) * glam::Mat4::from_rotation_z(turn)
        * glam::Mat4::from_scale(glam::Vec3::splat(DOUBLE_BOUNCE_SCALE))
}

/// **The double-sided updater fixture**: one sunlit red quad against the `+X`
/// wall of [`probe_bounce_forward`]'s room, standing either back to the sun with
/// [`GpuMaterial::DOUBLE_SIDED`] set or face to it as an ordinary single-sided
/// surface, and two probes the reflective shadow map fills every frame.
///
/// **What it is for.** `mesh.slang`'s `rsmFragmentMain` calls
/// `double_sided_normal` before it records a patch's normal, and
/// `probe_gather.slang`'s `gather_patch` drops any patch whose recorded normal
/// faces away from the probe — `facing = dot(sample_normal, -direction)`, and a
/// patch with `facing <= 0` returns before it is weighed. So a build whose
/// reflective shadow map wrote the *unreversed* normal records this quad facing
/// into the wall, every probe in the room drops it, and the room loses the only
/// red in it. Nothing in the tree drew that: `Scene::DoubleSided` has no probe
/// volume, and `probe_bounce_forward`'s panel is a closed slab whose sunlit face
/// is front-facing whatever the cull mode is.
///
/// **The two arms are the same square in the same place**, which is what makes
/// the comparison a claim about the reversal rather than about two scenes: see
/// `double_bounce_quad`. The single-sided arm's quad faces the sun and needs no
/// reversal at all, so it is the reading the double-sided arm has to match.
///
/// **What is measured is the probe term alone** — `bounce_camera`'s frame, for
/// its reasons: the camera looks straight at the `-X` wall's inner face, which
/// `bounce_sun` never touches, the sun carries no ambient and the sky is
/// off. There is no divider here, because visibility is not what this fixture is
/// about and a wall between the quad and the measured face would take the whole
/// of the reading on both arms.
///
/// [`GpuMaterial::DOUBLE_SIDED`]: crate::shaders::mesh::GpuMaterial::DOUBLE_SIDED
///
/// # Errors
///
/// [`OffscreenError::Hal`] if the renderer cannot be built or the capture cannot
/// be uploaded.
pub fn double_bounce_forward(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    mirror: bool,
) -> Result<ForwardScene, OffscreenError> {
    use crate::shaders::mesh::GpuMaterial;

    let probes = probe_bounce_grid();
    let mut scene = crate::render::scene::demo();
    scene.capacities.probes = probes.volume.total();
    scene.probes = probes;
    scene.meshes.push(double_sided_quad_mesh());
    let quad_mesh = scene.meshes.len() - 1;
    // Appended rather than edited in place, on `probe_bounce_forward`'s terms.
    // Two rows differing in one flags word, on `double_sided_scene`'s: the same
    // colour and the same roughness, so the two arms cannot differ in what the
    // quad reflects.
    let lit = GpuMaterial {
        base_color: [DOUBLE_BOUNCE_GAIN, 0.0, 0.0, 1.0],
        ..GpuMaterial::UNTINTED
    };
    scene.materials.push(lit);
    let single = scene.materials.len() - 1;
    scene.materials.push(GpuMaterial {
        flags: GpuMaterial::DOUBLE_SIDED,
        ..lit
    });
    let double = scene.materials.len() - 1;

    let mut renderer = ForwardRenderer::with_scene(device, queue, format, &scene)?;
    // On `probe_bounce_forward`'s terms: the measured pixels are the diffuse
    // probe term, and a rough surface's reflection would put specular into them.
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none()
            .force(crcbl_render::RenderEffects::REFLECTIONS, Some(false)),
        ..EffectRequest::default()
    });
    renderer.set_sky(crcbl_render::Sky::NONE);
    place(&mut renderer, DEMO_OPEN_BOX, DEMO_UNTINTED, leak_room());
    place(
        &mut renderer,
        quad_mesh,
        if mirror { single } else { double },
        double_bounce_quad(mirror),
    );
    // After the geometry and before the frame, on `probe_bounce_forward`'s
    // terms: the gather weighs every map texel by the visibility this records.
    renderer.capture_probe_visibility(device, queue)?;
    Ok(ForwardScene {
        camera: bounce_camera(),
        sun: bounce_sun(),
        renderer: Box::new(renderer),
    })
}

/// Builds [`Scene::AlphaMask`]: the floor with an alpha-masked plate over it.
pub(super) fn open_alpha_mask(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // **The floor first, and the plate over it.** The cube is
    // placed rather than parked, so it is still the first insertion
    // and still holds the pool slot every other forward scene gives
    // it — see `place`, where insertion order is argued — and it is
    // placed through the grey row `alpha_mask_scene` appends for it
    // rather than through `DEMO_UNTINTED`, which is why there is no
    // `place_cube` call.
    //
    // The plate is the second and last: nothing else is in the
    // frame, for `Scene::Spot`'s reason and one sharper. Two of this
    // scene's three claims are read off bands of *floor* — one seen
    // through the hole, one in the shadow's hole — and any other
    // object standing on that floor is something a band could be
    // measuring instead.
    let mut renderer = forward_renderer(device, queue, format, &alpha_mask_scene(), path)?;
    place(&mut renderer, DEMO_CUBE, ALPHA_FLOOR, alpha_floor());
    place(&mut renderer, DEMO_CUBE, ALPHA_PLATE, alpha_plate());
    Ok(SceneState::Forward {
        camera: alpha_camera(),
        light: alpha_sun(),
        renderer,
    })
}

/// Builds [`Scene::DoubleSided`]: the floor with three double-sided quads over it.
pub(super) fn open_double_sided(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    // **The floor first, and the three quads over it**, on
    // `Scene::AlphaMask`'s terms exactly: the cube is placed rather
    // than parked so it holds the pool slot every forward scene
    // gives it, and through the grey row `double_sided_scene`
    // appends for it rather than through `DEMO_UNTINTED`.
    //
    // Nothing else is in the frame. Four of this scene's bands are
    // read off *floor* — one where a culled quad is not, one of open
    // lit floor, and two inside shadows — and any other object
    // standing on that floor is something a band could be measuring
    // instead.
    let mut renderer = forward_renderer(device, queue, format, &double_sided_scene(), path)?;
    place(&mut renderer, DEMO_CUBE, DOUBLE_FLOOR, double_floor());
    for (material, model) in double_sided_quads() {
        place(&mut renderer, DOUBLE_QUAD_MESH, material, model);
    }
    Ok(SceneState::Forward {
        camera: double_camera(),
        light: double_sun(),
        renderer,
    })
}
