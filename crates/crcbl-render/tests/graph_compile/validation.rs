//! Compile-time rejection of malformed graphs and pass declarations.

use super::{EXTENT, Harness, scene_color, scene_depth};
use crcbl_hal::{ImageAspect, ImageSubresourceRange, ResourceState};
use crcbl_render::graph::GraphError;
use crcbl_render::transient::TransientPool;

// --- the graph refuses what it cannot execute -------------------------------

#[test]
fn a_pass_that_wants_one_resource_in_two_states_is_refused() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let mut graph = harness.graph();
    let color = graph.create_image("scene", scene_color());
    graph
        .add_render_pass("confused")
        .clear_color(color, [0.0; 4])
        .read_image(color)
        .execute(|_| {});

    let error = graph.compile(&pool).expect_err("one state per pass");
    assert!(
        matches!(error, GraphError::ConflictingAccess { .. }),
        "{error}"
    );
    assert!(error.to_string().contains("scene"), "{error}");
}

#[test]
fn a_render_pass_with_no_attachments_is_refused() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let mut graph = harness.graph();
    let color = graph.create_image("scene", scene_color());
    graph
        .add_render_pass("nowhere")
        .read_image(color)
        .execute(|_| {});

    let error = graph
        .compile(&pool)
        .expect_err("a render pass renders somewhere");
    assert!(matches!(error, GraphError::NoAttachments { .. }), "{error}");
}

#[test]
fn attachments_of_different_sizes_are_refused() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let mut graph = harness.graph();
    let color = graph.create_image("scene-color", scene_color());
    let depth = graph.create_image(
        "scene-depth",
        crcbl_render::targets::scene_depth((EXTENT.0 / 2, EXTENT.1)),
    );
    graph
        .add_render_pass("mismatched")
        .clear_color(color, [0.0; 4])
        .clear_depth(depth)
        .execute(|_| {});

    let error = graph.compile(&pool).expect_err("attachments must agree");
    assert!(
        matches!(error, GraphError::AttachmentExtentMismatch { .. }),
        "{error}"
    );
    assert!(error.to_string().contains("scene-depth"), "{error}");
}

#[test]
fn two_depth_attachments_are_refused() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let mut graph = harness.graph();
    let color = graph.create_image("color", scene_color());
    let first = graph.create_image("depth-a", scene_depth());
    let second = graph.create_image("depth-b", scene_depth());
    graph
        .add_render_pass("greedy")
        .clear_color(color, [0.0; 4])
        .clear_depth(first)
        .clear_depth(second)
        .execute(|_| {});

    let error = graph.compile(&pool).expect_err("one depth attachment");
    assert!(
        matches!(error, GraphError::DuplicateDepthAttachment { .. }),
        "{error}"
    );
}

/// Only a render pass has attachments, and the error names which kind declared
/// one — so the copy pass, which opens no scope either, is refused on the same
/// terms rather than through a check that only knew about compute.
#[test]
fn an_attachment_outside_a_render_pass_is_refused() {
    for kind in ["compute", "copy"] {
        let harness = Harness::open();
        let pool = TransientPool::new();
        let mut graph = harness.graph();
        let color = graph.create_image("scene", scene_color());
        let pass = if kind == "compute" {
            graph.add_compute_pass("confused")
        } else {
            graph.add_copy_pass("confused")
        };
        pass.clear_color(color, [0.0; 4]).execute(|_| {});

        let error = graph
            .compile(&pool)
            .expect_err("only a render pass has attachments");
        assert!(
            matches!(error, GraphError::AttachmentOutsideRenderPass { kind: named, .. } if named == kind),
            "{error}"
        );
    }
}

/// A transient nothing uses has no lifetime, so it cannot be allocated or
/// aliased — and it is nearly always a pass that forgot to declare a read.
#[test]
fn an_unused_transient_is_refused_rather_than_silently_allocated() {
    let harness = Harness::open();
    let pool = TransientPool::new();
    let mut graph = harness.graph();
    let used = graph.create_image("used", scene_color());
    let _forgotten = graph.create_image("forgotten", scene_color());
    graph
        .add_render_pass("forward")
        .clear_color(used, [0.0; 4])
        .execute(|_| {});

    let error = graph
        .compile(&pool)
        .expect_err("an unused transient is a mistake");
    assert!(
        matches!(error, GraphError::UnusedTransient { .. }),
        "{error}"
    );
    assert!(error.to_string().contains("forgotten"), "{error}");
}

/// A range naming a level the image does not have is a declaration mistake, and
/// the graph says so rather than emitting a barrier that covers nothing.
#[test]
fn a_subresource_the_image_does_not_have_is_rejected() {
    let harness = Harness::open();
    let pool = TransientPool::new();

    let mut graph = harness.graph();
    let image = graph.create_image("single-level", scene_color());
    graph
        .add_compute_pass("write-mip3")
        .use_subresource(
            image,
            ResourceState::ShaderReadWrite,
            ImageSubresourceRange {
                aspect: ImageAspect::COLOR,
                base_mip: 3,
                mip_count: 1,
                base_layer: 0,
                layer_count: 1,
            },
        )
        .execute(|_| {});

    let error = graph
        .compile(&pool)
        .expect_err("mip 3 of a one-level image does not exist");
    let text = error.to_string();
    assert!(text.contains("single-level"), "{text}");
    assert!(text.contains("mip 3"), "{text}");
}

/// Declaring one resource twice in a pass is a mistake with a name: two colour
/// attachments over one view are two shader outputs writing the same pixels in
/// an order nothing defines.
#[test]
fn declaring_one_image_twice_in_a_pass_is_an_error() {
    let harness = Harness::open();
    let pool = TransientPool::new();

    let mut graph = harness.graph();
    let color = graph.create_image("scene", scene_color());
    graph
        .add_render_pass("double")
        .clear_color(color, [0.0; 4])
        .clear_color(color, [1.0; 4])
        .execute(|_| {});

    let error = graph.compile(&pool).expect_err("one view, two attachments");
    let text = error.to_string();
    assert!(text.contains("twice"), "{text}");
    assert!(text.contains("scene"), "{text}");
}
