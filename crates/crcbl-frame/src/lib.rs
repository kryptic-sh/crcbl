//! Frame core: the render graph, its transient pool, texture uploads, pass
//! timers and the UI pass — what a frame needs before it has a scene in it.
//!
//! ```text
//! DrawList ──▶ UiRenderer ──adds passes──▶ RenderGraph
//!                                               │ compile()
//!                                               ▼
//!                  ordered passes + exact barriers + transients
//!                                               │ execute()
//!                                               ▼
//!                             crcbl-hal ──▶ crcbl-vk / null / …
//! ```
//!
//! `crcbl-render` builds the engine's 3D frame on this crate and re-exports
//! every module of it, so the engine's own callers name these items through
//! `crcbl_render`. A program that draws only a UI — a status bar, a launcher —
//! depends on this crate, `crcbl-hal`, a backend and `crcbl-ui`, and on nothing
//! that knows a mesh, a material or a body of water.
//!
//! # The one rule
//!
//! **No manual barriers outside the graph, ever** — the Vulkan backend plan's
//! rule (`docs/backends.md`). Passes say what they read and write;
//! [`graph::RenderGraph::compile`] works out the transitions, the layout
//! changes, the transient aliasing and the final states, and
//! [`graph::CompiledGraph::execute`] is the only code in the engine that calls
//! [`pipeline_barrier`](crcbl_hal::CommandEncoder::pipeline_barrier) during a
//! frame.
//!
//! The barriers outside it are the **startup uploads** — [`texture`]'s, for
//! every image a pass creates before its first frame, such as [`ui_pass`]'s
//! glyph atlas — and `crcbl-render`'s own, which its crate docs list. Each runs
//! before any frame exists and has no graph to belong to. A barrier recorded
//! during a frame from anywhere but [`graph::CompiledGraph::execute`] is a bug.
//!
//! # Nothing here knows a backend
//!
//! This crate depends on `crcbl-hal`, `crcbl-core`, `crcbl-shaders` for the UI
//! pass's compiled shader, and `crcbl-ui` for the draw lists that pass turns
//! into pixels. It contains no backend and no `#[cfg(target_os = …)]`, per the
//! HAL rules in `docs/backends.md`. The graph compiles identically against
//! [`NullBackend`](crcbl_hal::null), which is what lets the graph-compile suite
//! run on every machine with no ICD in the room.
//!
//! # Example
//!
//! ```
//! use crcbl_frame::graph::RenderGraph;
//! use crcbl_frame::transient::{TransientImageDesc, TransientPool};
//! use crcbl_hal::null::NullInstance;
//! use crcbl_hal::{DeviceDesc, Format, ImageUsage, Instance, QueueKind, ResourceState};
//!
//! let instance = NullInstance::gpu_driven();
//! let adapter = instance.adapters().remove(0);
//! let device = instance.create_device(&DeviceDesc::for_adapter(adapter.id))?;
//! let queue = device.queue(QueueKind::Graphics).expect("always present");
//!
//! // The pool outlives the graph: it owns the physical images, and it is what
//! // remembers what the last frame left them in.
//! let mut pool = TransientPool::new();
//!
//! let mut graph = RenderGraph::new(queue);
//! let target = graph.create_image(
//!     "target",
//!     TransientImageDesc::new((64, 48), Format::Rgba8Unorm, ImageUsage::COLOR_ATTACHMENT),
//! );
//! graph
//!     .add_render_pass("clear")
//!     .clear_color(target, [0.0, 0.0, 0.0, 1.0])
//!     .execute(|_| {});
//!
//! let compiled = graph.compile(&pool)?;
//! assert_eq!(compiled.passes().len(), 1);
//! // Nothing has ever used this pool, so the transient really is undefined and
//! // the graph transitions it before use.
//! let barriers = compiled.passes()[0].barriers();
//! assert_eq!(barriers.images[0].from, ResourceState::Undefined);
//! assert_eq!(barriers.images[0].to, ResourceState::ColorAttachment);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub mod counters;
pub mod graph;
pub mod mip;
pub mod texture;
pub mod timing;
pub mod transient;
pub mod ui_pass;

pub use counters::{FrameCounters, INDIRECT, UNKNOWN};
pub use graph::{
    Attachment, BufferId, CompiledGraph, CompiledPass, GraphBarriers, GraphBufferBarrier,
    GraphError, GraphImageBarrier, ImageId, ImportField, ImportedBuffer, ImportedImage,
    InitialClaim, PassBuilder, PassContext, PassKind, RenderGraph,
};
pub use texture::{
    ClearedTextureDesc, PendingUpload, TexturePatch, UploadBatch, UploadedTexture,
    require_frame_queue, upload_cleared_texture, upload_texture, upload_texture_layers,
    upload_texture_mip_layers,
};
pub use timing::{FrameTimings, PassTimers, PassTiming};
pub use transient::{TransientBufferDesc, TransientImageDesc, TransientPool, TransientUse};
pub use ui_pass::{UiRenderer, UiTexture};

/// The granularity [`grown`] rounds a ring's size up to, in bytes.
const RING_GROW_GRANULARITY_BYTES: u64 = 256;

/// The entry point for `stage` in `shader`, or a refusal naming the drift.
///
/// `artifact` names what the manifest should agree with — such as `"SPIR-V"`
/// or `"artifact"` — and appears in the refusal that says the committed
/// artifact and its manifest disagree. [`None`] omits that reminder, leaving
/// only the missing entry point.
///
/// Every pipeline a pass builds resolves its entry points through this, so a
/// missing or ambiguous entry point in the committed manifest surfaces as one
/// [`crcbl_hal::HalError::ShaderCompilation`] rather than an `expect` in
/// engine code.
///
/// # Errors
///
/// [`crcbl_hal::HalError::ShaderCompilation`] if `shader` exposes no entry
/// point for `stage`, or more than one, so the lookup cannot choose between
/// them.
pub fn shader_entry(
    shader: &crcbl_shaders::Shader,
    stage: crcbl_shaders::Stage,
    artifact: Option<&str>,
) -> Result<&'static str, crcbl_hal::HalError> {
    shader.entry_point(stage).ok_or_else(|| {
        let reminder = match artifact {
            Some(artifact) => format!(
                "; the committed {artifact} and its manifest disagree, which \
                 crates/crcbl-shaders/tools/compile-shaders.sh would fix"
            ),
            None => String::new(),
        };
        crcbl_hal::HalError::ShaderCompilation(format!(
            "{}.slang exposes no unambiguous {stage:?} entry point{reminder}",
            shader.name()
        ))
    })
}

/// The size a ring buffer grows to when `needed` bytes no longer fit.
///
/// Doubling rather than fitting exactly, so a ring that gains a few elements a
/// frame reallocates a handful of times rather than every frame. `floor` is the
/// ring's starting size, which differs between the passes that share this. The
/// result is a power of two at least `floor`, rounded up to a whole number of
/// blocks of the granularity `RING_GROW_GRANULARITY_BYTES`.
#[must_use]
pub fn grown(needed: u64, floor: u64) -> u64 {
    needed
        .max(floor)
        .next_power_of_two()
        .next_multiple_of(RING_GROW_GRANULARITY_BYTES)
}
