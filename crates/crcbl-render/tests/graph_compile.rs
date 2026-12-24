//! The graph-compile suite: what the render graph produces, asserted against
//! `NullBackend`'s recorded command stream.
//!
//! `docs/process.md` lists this among the per-subsystem "non-negotiables"
//! — "`crcbl-hal`/`crcbl-vk`/`crcbl-webgpu`: graph-compile unit suite on
//! NullBackend" — and `crcbl-hal`'s null backend exists to make exactly this
//! assertable. Every test here runs **with no ICD, no driver and no GPU**, which
//! is what lets it run on the macOS and Windows CI legs and under
//! `VK_ICD_FILENAMES=/nonexistent.json`.
//!
//! The suite checks two different things, and the distinction matters:
//!
//! 1. **What `compile` decided** — pass order, barrier placement, layout
//!    transitions, transient aliasing, final states. Pure, no device.
//! 2. **What `execute` actually recorded** — that the stream the backend saw is
//!    the one compilation predicted, in that order, with no barrier the graph
//!    did not compute and none it did missing.
//!
//! The second is what makes the first evidence rather than a self-consistent
//! model of itself.

// `Instance::create_device` is native-only: see the `crcbl_hal::device` module docs.
#![cfg(not(target_arch = "wasm32"))]

#[path = "graph_compile/barriers.rs"]
mod barriers;
#[path = "graph_compile/engine_passes.rs"]
mod engine_passes;
#[path = "graph_compile/imports.rs"]
mod imports;
#[path = "graph_compile/transients.rs"]
mod transients;
#[path = "graph_compile/validation.rs"]
mod validation;

use crcbl_hal::null::{Command, NullInstance, Recorder};
use crcbl_hal::{
    BufferHandle, CommandEncoderDesc, Device, DeviceDesc, Format, ImageUsage, Instance,
    QueueHandle, QueueKind, ResourceState,
};
use crcbl_render::graph::{ImportedImage, InitialClaim, RenderGraph};
use crcbl_render::transient::TransientImageDesc;

const EXTENT: (u32, u32) = (256, 192);

struct Harness {
    recorder: Recorder,
    device: Box<dyn Device>,
    queue: QueueHandle,
}

impl Harness {
    fn open() -> Self {
        let recorder = Recorder::new();
        let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
        let adapter = instance.adapters().remove(0);
        let device = instance
            .create_device(&DeviceDesc {
                label: Some("graph compile"),
                adapter: adapter.id,
                required_features: crcbl_hal::Features::GPU_DRIVEN,
                // `TIMESTAMP_QUERY` is deliberately *not* in `GPU_DRIVEN` — topic
                // 10's browsers may lack it — so a device that wants per-pass
                // timers has to ask, and `DeviceDesc::for_adapter` does not.
                // The same for the counts timers take when asked.
                optional_features: crcbl_hal::Features::TIMESTAMP_QUERY
                    | crcbl_hal::Features::PIPELINE_STATISTICS_QUERY,
                compatible_surface: None,
            })
            .expect("the null backend always opens");
        let queue = device.queue(QueueKind::Graphics).expect("always present");
        Self {
            recorder,
            device,
            queue,
        }
    }

    fn graph(&self) -> RenderGraph<'static> {
        RenderGraph::new(self.queue)
    }

    /// A stand-in for a swapchain image: created by hand, imported into the
    /// graph exactly as an acquired frame would be.
    fn target(&self, format: Format) -> ImportedImage {
        let image = self
            .device
            .create_image(&crcbl_hal::ImageDesc {
                label: Some("fake swapchain image"),
                image_type: crcbl_hal::ImageType::D2,
                extent: crcbl_hal::Extent3d::d2(EXTENT.0, EXTENT.1),
                format,
                mip_levels: 1,
                samples: 1,
                usage: ImageUsage::COLOR_ATTACHMENT | ImageUsage::PRESENT,
            })
            .expect("an image");
        let view = self
            .device
            .create_image_view(&crcbl_hal::ImageViewDesc {
                label: Some("fake swapchain view"),
                image,
                view_type: crcbl_hal::ImageViewType::D2,
                format,
                range: crcbl_hal::ImageSubresourceRange::all(format),
            })
            .expect("a view");
        ImportedImage {
            image,
            view,
            format,
            extent: EXTENT,
            initial: ResourceState::Undefined,
            // `Acquired`, because that is what it stands in for: the cross-frame
            // tests in `transients` hand the same handle to frame after frame
            // exactly as a swapchain ring does, and each one declares `Undefined`
            // because the acquire's semaphore — not a barrier — is what orders it
            // after the present that came before. The `imports` module covers the
            // other kind, with an image nothing acquires.
            claim: InitialClaim::Acquired,
            final_state: ResourceState::Present,
        }
    }

    /// An image the *importer* owns across frames: made by hand like
    /// [`Harness::target`], but declared [`InitialClaim::Tracked`] because
    /// nothing acquires it. The shadow atlas and its 1×1 placeholder are the
    /// real ones; this is their shape with no renderer attached.
    fn tracked_target(&self, format: Format) -> ImportedImage {
        ImportedImage {
            initial: ResourceState::Undefined,
            claim: InitialClaim::Tracked,
            // Sampled by the frame after, which is what makes a second
            // `Undefined` a write-after-read rather than a harmless relabel.
            final_state: ResourceState::ShaderRead,
            ..self.target(format)
        }
    }

    /// A buffer the *importer* owns across frames, which is what every buffer
    /// import is: a light grid or a cull counter with no renderer attached.
    fn owned_buffer(&self) -> BufferHandle {
        self.device
            .create_buffer(&crcbl_hal::BufferDesc {
                label: Some("light grid"),
                size: 4096,
                usage: crcbl_hal::BufferUsage::STORAGE,
                memory: crcbl_hal::MemoryLocation::DeviceLocal,
            })
            .expect("a buffer")
    }

    fn record(&self, run: impl FnOnce(&mut dyn crcbl_hal::CommandEncoder)) {
        let mut encoder = self.device.create_command_encoder(&CommandEncoderDesc {
            label: Some("graph frame"),
            queue: self.queue,
        });
        run(encoder.as_mut());
        let commands = encoder.finish().expect("recording succeeded");
        self.device.destroy_command_buffer(commands);
    }

    /// Every barrier the backend actually saw, in order.
    fn recorded_barriers(&self) -> Vec<Command> {
        self.recorder
            .commands()
            .into_iter()
            .filter(|command| matches!(command, Command::Barrier { .. }))
            .collect()
    }
}

fn scene_color() -> TransientImageDesc {
    crcbl_render::targets::scene_color(EXTENT)
}

fn scene_depth() -> TransientImageDesc {
    crcbl_render::targets::scene_depth(EXTENT)
}
