//! CPU skinning oracle matching `crates/crcbl-shaders/shaders/skinning.slang`.

use crcbl_shaders::mesh::MeshVertex;
use crcbl_shaders::skinning::{JOINTS_PER_VERTEX, SkinBinding};
use crcbl_shaders::vertex::{QTangent, TangentFrame};
use glam::{Mat3, Mat4, Vec3, Vec4};

/// The matrix `computeMain` blends before it transforms anything: the four
/// palette matrices scaled by the four weights and summed.
///
/// **Blended first, transformed once** — the shader's own order, and for a
/// normal it is not the same answer as transforming four times and blending the
/// results. The kernel's header carries that argument.
///
/// `joints` are clamped against `palette.len() - 1` exactly as the shader
/// clamps them, so this reproduces what a malformed asset actually draws rather
/// than what it meant to.
///
/// # Panics
///
/// If `palette` is empty, which is the clamp's `joint_count - 1` wrapping and
/// what [`Params::to_bytes`](crcbl_shaders::skinning::Params::to_bytes) refuses
/// on the buffer side.
#[must_use]
pub fn blend(palette: &[Mat4], binding: &SkinBinding) -> Mat4 {
    assert!(
        !palette.is_empty(),
        "a skinned vertex with an empty joint palette has nothing to blend onto, and the \
         shader's index clamp would wrap"
    );
    let last = palette.len() - 1;
    let mut blended = Mat4::ZERO;
    for slot in 0..JOINTS_PER_VERTEX {
        let joint = (binding.joints[slot] as usize).min(last);
        blended += palette[joint] * binding.weights[slot];
    }
    blended
}

/// The matrix that carries a normal through the linear part `basis` carries a
/// tangent through: the **cofactor** matrix, matching `normal_basis` in
/// `crates/crcbl-shaders/shaders/skinning.slang` term for term.
///
/// Row `i` is the cross product of the other two rows in cyclic order, which is
/// `det(basis)` times the inverse transpose. A normal is perpendicular to a
/// surface and only an angle-preserving transform carries a perpendicular the
/// way it carries a tangent, so the bare 3×3 is the wrong matrix the moment a
/// joint carries a non-uniform scale.
///
/// The cross-product form rather than `inverse().transpose() * determinant()`:
/// it is what the shader computes, and it is defined for a singular basis —
/// where the inverse is not, and where a blend of joints can genuinely land.
#[must_use]
pub fn normal_basis(basis: Mat3) -> Mat3 {
    let (first, second, third) = (basis.row(0), basis.row(1), basis.row(2));
    // The three cross products are the cofactor's *rows*, and `from_cols` takes
    // columns — so this builds the transpose and puts it back.
    Mat3::from_cols(second.cross(third), third.cross(first), first.cross(second)).transpose()
}

/// One vertex as `computeMain` writes it: the oracle a readback compares
/// against.
///
/// Ordinary Rust, and nothing in a frame calls it — [`crate::cull`]'s
/// [`visible_instances`](crate::cull::visible_instances) is the same shape for
/// the same reason. A dispatch that runs and writes a buffer nobody reads is
/// indistinguishable from one that does nothing.
///
/// Everything the kernel does, in the order it does it:
///
/// * the four palette matrices are blended by the four weights, **used exactly
///   as stored and never renormalised** — a set summing to 0.9 pulls its vertex
///   a tenth of the way to the palette's origin, which is the loudest failure
///   available and what the shader deliberately keeps;
/// * the position goes through the blended matrix;
/// * the normal goes through [`normal_basis`] of its linear part, and is
///   normalised **only if it is non-zero** — the shader's guard, whose fallback
///   is the bind-pose normal, because a `NaN` written into the pool is read
///   again by the shadow passes;
/// * the tangent goes through the **bare** linear part, because a tangent lies
///   in the surface where a normal is perpendicular to it, and is then
///   Gram-Schmidted against the posed normal — a quaternion is three axes at
///   right angles, and a shearing blend leaves the pair at some other one;
/// * the handedness is the bind pose's, carried rather than re-derived: it is
///   a property of the UV parameterisation, which no pose changes;
/// * `uv0`, `uv1` and `color` are copied through, because the destination is a
///   different range of the pool and a field left alone is a field holding
///   whatever the allocator last put there.
///
/// # Panics
///
/// If `palette` is empty — see [`blend`].
#[must_use]
pub fn skin_vertex(palette: &[Mat4], binding: &SkinBinding, vertex: &MeshVertex) -> MeshVertex {
    let blended = blend(palette, binding);
    let position = blended * Vec4::from((Vec3::from_array(vertex.position), 1.0));
    let bind_pose = vertex.qtangent.decode();
    let bind_normal = Vec3::from_array(bind_pose.normal);
    let bind_tangent = Vec3::from_array(bind_pose.tangent);

    let carried = normal_basis(Mat3::from_mat4(blended)) * bind_normal;
    let square_length = carried.dot(carried);
    let normal = if square_length > 0.0 {
        carried / square_length.sqrt()
    } else {
        bind_normal
    };
    let projected = {
        let moved = Mat3::from_mat4(blended) * bind_tangent;
        moved - normal * normal.dot(moved)
    };
    let square_length = projected.dot(projected);
    let tangent = if square_length > 0.0 {
        projected / square_length.sqrt()
    } else {
        bind_tangent
    };
    let handedness = Vec3::from_array(bind_pose.normal)
        .cross(bind_tangent)
        .dot(Vec3::from_array(bind_pose.bitangent));
    MeshVertex {
        position: [position.x, position.y, position.z],
        qtangent: QTangent::encode(TangentFrame {
            tangent: tangent.to_array(),
            bitangent: (normal.cross(tangent) * if handedness < 0.0 { -1.0 } else { 1.0 })
                .to_array(),
            normal: normal.to_array(),
        }),
        uv0: vertex.uv0,
        uv1: vertex.uv1,
        color: vertex.color,
    }
}
