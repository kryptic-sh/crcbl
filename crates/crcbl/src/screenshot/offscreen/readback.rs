//! Readback of an offscreen frame: the blocking copy, the pollable half, and the
//! channel order its bytes arrive in.

use super::*;

/// The colour [`Scene::Sprite`] and [`Scene::Ui`] composite onto, in **linear**
/// light — which is what a clear value on an sRGB attachment means.
///
/// Neither pass clears: both load what is already in the target, because
/// compositing onto it is what they are for. So the scene clears first, and
/// deliberately not to black — alpha blending onto black is the one background
/// where `src * a + dst * (1 - a)` and `src * a` agree, so a premultiplication
/// mistake would be invisible in exactly the frame meant to reveal it. Same
/// value, and the same reasoning, as `crcbl-vk`'s sprite suite.
const SCENE_CLEAR: [f32; 4] = [0.10, 0.20, 0.35, 1.0];

/// One frame read back: its `(width, height)` and its tightly packed bytes, in
/// [`OffscreenSetup::format`]'s channel order.
type ReadbackFrame = ((u32, u32), Vec<u8>);

impl OffscreenSetup {
    /// Copies `bytes` bytes out of `buffer` and blocks until they land.
    ///
    /// **A device-local buffer a pass wrote is not readable any other way**, and
    /// the claims `docs/plan/57-grass.md` grades rung G1 on are about instance
    /// data rather than about pixels: "the same tile generates the same blades,
    /// in the same slots, on every backend — compared as instance data read
    /// back". [`Self::draw_and_readback`] answers the pixel half; this is the
    /// other one, and it is here rather than in the test because the device, the
    /// queue and the deadline are all this type's.
    ///
    /// `buffer` must have been created with
    /// [`BufferUsage::TRANSFER_SRC`](crate::hal::BufferUsage::TRANSFER_SRC) and
    /// must be in [`ResourceState::ShaderReadWrite`](crate::hal::ResourceState),
    /// which is the state the render graph leaves the grass buffers in.
    ///
    /// # Errors
    ///
    /// [`OffscreenError::Hal`] if the copy cannot be recorded or submitted, and
    /// [`OffscreenError::ReadbackTimeout`] if it has not landed after
    /// [`READBACK_DEADLINE`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_buffer(
        &mut self,
        buffer: crate::hal::BufferHandle,
        bytes: u64,
    ) -> Result<Vec<u8>, OffscreenError> {
        use crate::hal::{
            Barriers, BufferBarrier, BufferCopy, BufferDesc, BufferUsage, CommandEncoderDesc,
            MemoryLocation, ReadbackDesc, ReadbackState, ResourceState, SubmitInfo,
        };

        let device = self.device.as_ref();
        let staging = device.create_buffer(&BufferDesc {
            label: Some("offscreen buffer readback"),
            size: bytes,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })?;
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
            label: Some("offscreen buffer readback"),
            queue: self.queue,
        });
        let barrier = |from, to| [BufferBarrier::new(buffer, from, to)];
        let out = barrier(ResourceState::ShaderReadWrite, ResourceState::TransferSrc);
        let back = barrier(ResourceState::TransferSrc, ResourceState::ShaderReadWrite);
        encoder.pipeline_barrier(&Barriers {
            buffers: &out,
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&BufferCopy {
            src: buffer,
            src_offset: 0,
            dst: staging,
            dst_offset: 0,
            size: bytes,
        });
        encoder.pipeline_barrier(&Barriers {
            buffers: &back,
            ..Barriers::default()
        });
        let recorded = encoder.finish();
        let commands = match recorded {
            Ok(commands) => commands,
            Err(error) => {
                device.destroy_buffer(staging);
                return Err(error.into());
            }
        };
        let readback = device
            .submit(self.queue, &SubmitInfo::new(&[commands]))
            .and_then(|()| {
                device.request_readback(&ReadbackDesc {
                    label: Some("offscreen buffer readback"),
                    buffer: staging,
                    offset: 0,
                    size: bytes,
                    after: None,
                })
            });
        let readback = match readback {
            Ok(readback) => readback,
            Err(error) => {
                device.destroy_command_buffer(commands);
                device.destroy_buffer(staging);
                return Err(error.into());
            }
        };

        // The poison byte the GPU suites fill a destination with: neither a
        // plausible instance nor a plausible count, so a byte of it surviving
        // into an assertion is evidence that nothing was copied over it.
        let mut out = vec![0xA5u8; usize::try_from(bytes).unwrap_or(usize::MAX)];
        let deadline = std::time::Instant::now() + READBACK_DEADLINE;
        let landed = loop {
            match device.poll_readback(readback, &mut out) {
                Ok(ReadbackState::Ready) => break Ok(()),
                Ok(ReadbackState::Pending) if std::time::Instant::now() < deadline => {
                    std::thread::yield_now();
                }
                Ok(ReadbackState::Pending) => {
                    break Err(OffscreenError::ReadbackTimeout(READBACK_DEADLINE));
                }
                Err(error) => break Err(error.into()),
            }
        };
        device.destroy_readback(readback);
        device.destroy_command_buffer(commands);
        device.destroy_buffer(staging);
        landed.map(|()| out)
    }

    /// Records, submits, and reads back one frame, blocking until it lands.
    ///
    /// Returns the swapchain image's bytes as `((width, height), Vec<u8>)`,
    /// four bytes per pixel, row-major, top row first, in [`Self::format`]'s
    /// channel order — **not** necessarily RGBA.
    ///
    /// The pose is fixed at `t = 0`: a screenshot is a golden-image input, and
    /// a deterministic frame is the only kind worth comparing against a
    /// reference. (There was an `advance`/`elapsed` pair here to move the
    /// clock; nothing ever called it, so every screenshot rendered `t = 0`
    /// anyway and the state only made the frame look configurable.)
    ///
    /// **Blocks** on the copy landing, so `wasm32` has none: browser code drives
    /// [`Self::begin_readback`] → [`PendingReadback::poll`] across its frame loop
    /// instead. This is the convenience over exactly that, spinning with
    /// [`std::thread::yield_now`] — never a sleep — until the copy is ready or
    /// [`READBACK_DEADLINE`] passes.
    ///
    /// # Errors
    ///
    /// [`OffscreenError::Hal`] if recording, submission, or readback fail,
    /// [`OffscreenError::OutOfDate`] if the swapchain is stale,
    /// [`OffscreenError::TooLarge`] if the acquired extent's byte count does
    /// not fit in a `usize`, or [`OffscreenError::ReadbackTimeout`] if the copy
    /// has not landed after [`READBACK_DEADLINE`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn draw_and_readback(&mut self) -> Result<ReadbackFrame, OffscreenError> {
        let mut pending = self.begin_readback()?;
        let deadline = std::time::Instant::now() + READBACK_DEADLINE;
        loop {
            if let Some(frame) = pending.poll()? {
                return Ok(frame);
            }
            if std::time::Instant::now() > deadline {
                // The in-flight resources are left alone deliberately: the GPU
                // may still be reading them, and destroying them now would be
                // worse than leaking them until `finish` waits the device idle
                // and drops it. Dropping `pending` does not touch them.
                return Err(OffscreenError::ReadbackTimeout(READBACK_DEADLINE));
            }
            std::thread::yield_now();
        }
    }

    /// Records and submits one frame, returning the readback still in flight.
    ///
    /// The non-blocking half of `Self::draw_and_readback`: it does everything
    /// up to and including the readback request, then hands back a
    /// [`PendingReadback`] whose [`poll`](PendingReadback::poll) the caller drives
    /// until the copy lands. Builds on `wasm32`, so a browser harness reads a
    /// frame back across `requestAnimationFrame` frames without blocking.
    ///
    /// The frame is the blocking path's, unchanged — same passes, same
    /// barriers, same fixed `t = 0` pose, same bytes in [`Self::format`]'s channel
    /// order.
    ///
    /// # Errors
    ///
    /// [`OffscreenError::Hal`] if recording or submission fail,
    /// [`OffscreenError::OutOfDate`] if the swapchain is stale, or
    /// [`OffscreenError::TooLarge`] if the acquired extent's byte count does not
    /// fit in a `usize`. The copy landing (and its own failures) is
    /// [`PendingReadback::poll`]'s.
    pub fn begin_readback(&mut self) -> Result<PendingReadback<'_>, OffscreenError> {
        let device = self.device.as_ref();
        let acquired = device
            .acquire_next_frame(self.swapchain)
            .map_err(|error| match error {
                SurfaceError::OutOfDate => OffscreenError::OutOfDate,
                other => OffscreenError::Surface(other),
            })?;

        let extent = acquired.extent;
        // The extent comes back from the swapchain rather than from `open`, so
        // it is checked here too — see `ReadbackLayout::for_extent`, which is
        // where the arithmetic lives now that the engine's `--screenshot`
        // capture reads a swapchain image back through the same steps.
        let layout = ReadbackLayout::for_extent(extent).ok_or(OffscreenError::TooLarge {
            width: extent.0,
            height: extent.1,
        })?;

        // ---- render the frame through the graph ----

        let compiled = {
            let mut graph = RenderGraph::new(self.queue);
            // The same swapchain import for every scene: what differs between
            // them is which passes are hung off it, not how it is presented.
            let target = graph.import_image(
                "swapchain",
                ForwardRenderer::present_target(acquired.image, acquired.view, self.format, extent),
            );
            match &mut self.scene {
                SceneState::Forward {
                    camera,
                    light,
                    renderer,
                } => {
                    renderer.begin_frame(device, camera, light, extent)?;
                    let _hdr = renderer.add_passes(&mut graph, &self.pool, target, extent);
                }
                SceneState::Sprite { renderer, sheets } => {
                    let sprites = sprite_scene(*sheets);
                    let aspect = extent.0 as f32 / extent.1 as f32;
                    renderer.begin_frame(
                        device,
                        &sprites,
                        sprite_camera().view_projection(aspect),
                        extent,
                    )?;
                    // Both of the passes below load rather than clear, so the
                    // scene supplies the background they composite onto.
                    graph
                        .add_render_pass("scene background")
                        .clear_color(target, SCENE_CLEAR)
                        .execute(|_| {});
                    renderer.add_pass(&mut graph, target);
                }
                SceneState::Ui {
                    renderer,
                    atlas,
                    content,
                } => {
                    let list = match content {
                        UiContent::Widgets => ui_draw_list(extent),
                        UiContent::Primitives(images) => ui_primitives_draw_list(extent, images),
                        UiContent::Tree => ui_tree_draw_list(extent),
                        UiContent::Style => ui_style_draw_list(extent),
                        #[cfg(feature = "parsed-font")]
                        UiContent::Text => ui_text_draw_list(extent),
                        UiContent::Focus => ui_focus_draw_list(extent),
                        UiContent::WidgetSet => ui_widgets_draw_list(extent),
                        UiContent::TextInput => ui_text_input_draw_list(extent),
                        UiContent::Layout => ui_layout_draw_list(extent),
                        UiContent::Inspector => ui_inspector_draw_list(extent),
                    };
                    // `scale` is 1.0 because every size in the draw list is
                    // already this frame's pixels; a second multiplier is a
                    // second thing that can disagree with it.
                    renderer.begin_frame(device, &list, atlas, 1.0)?;
                    graph
                        .add_render_pass("scene background")
                        .clear_color(target, SCENE_CLEAR)
                        .execute(|_| {});
                    // `ui_draw_list` never cuts the list, so the frame is the
                    // one `ui-composite` pass it has always been.
                    renderer.add_passes(&mut graph, target, extent);
                }
            }
            graph.compile(&self.pool)?
        };

        let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
            label: Some("screenshot frame"),
            queue: self.queue,
        });
        compiled.execute(device, &mut self.pool, encoder.as_mut(), None)?;

        // ---- readback: barrier to TransferSrc, copy, barrier back, submit ----
        //
        // The copy is recorded into **this** encoder, after the graph, so the
        // frame and its readback are one submission. `record_image_readback`
        // owns the barrier pair and says why both ends of it are `Present`.

        let staging = record_image_readback(
            device,
            encoder.as_mut(),
            acquired.image,
            self.format,
            extent,
            &layout,
            "screenshot readback",
        )?;

        let commands = encoder.finish()?;
        device.submit(self.queue, &SubmitInfo::new(&[commands]))?;
        device.present(
            self.queue,
            &PresentInfo {
                swapchain: self.swapchain,
                waits: acquired.present_semaphore.as_slice(),
                present_id: None,
            },
        )?;

        let readback = device.request_readback(&ReadbackDesc {
            label: Some("screenshot readback"),
            buffer: staging,
            offset: 0,
            size: layout.byte_count,
            after: None,
        })?;

        let staged = vec![0u8; layout.staged_capacity];

        Ok(PendingReadback {
            setup: self,
            commands,
            staging,
            readback,
            staged,
            extent,
            layout,
        })
    }

    /// Tears down in correct order: wait idle, destroy the scene and the
    /// transient pool, then swapchain → surface → device.
    ///
    /// # Errors
    ///
    /// [`OffscreenError::Hal`] if the device could not be brought to idle — a
    /// device lost during the frame surfaces here and nowhere else, and a
    /// caller about to save the pixels as a golden image needs to be told
    /// before it trusts them. The teardown still runs either way; the failure
    /// is reported after it.
    ///
    /// [`OffscreenError::DeviceReported`] if the device reported a failure its
    /// return values did not carry. Same reason, one layer out: pixels produced
    /// by commands the validation layer refused are not evidence about anything,
    /// and this is the only moment the offscreen path asks.
    pub fn finish(mut self) -> Result<(), OffscreenError> {
        let idle = self.device.wait_idle();
        // After the wait, because both of these hand handles back to a device
        // that may still be reading them. `SpriteRenderer` and `UiRenderer` warn
        // on a drop that skipped this; `ForwardRenderer` and `TransientPool`
        // leak silently, which is why the screenshot path used to.
        self.scene.destroy(self.device.as_ref());
        self.pool.destroy(self.device.as_ref());
        self.device.destroy_swapchain(self.swapchain);
        self.instance.destroy_surface(self.surface);
        // After the teardown and before the device goes: the destruction order
        // above is itself something the layer is watching, so asking any earlier
        // would report on the frames and miss the release.
        let reported = self.device.take_error();
        drop(self.device);
        drop(self.instance);
        teardown_verdict(idle, reported)
    }
}

/// A recorded, submitted frame whose readback copy has not yet landed — the
/// non-blocking half of `OffscreenSetup::draw_and_readback`.
///
/// Returned by [`OffscreenSetup::begin_readback`]; poll it once per frame with
/// [`Self::poll`] until it hands over the pixels. It blocks nowhere and builds on
/// `wasm32`, so a browser harness drives it from `requestAnimationFrame`.
///
/// Dropping one before the copy lands abandons the in-flight command buffer,
/// staging buffer and readback rather than destroying them: the GPU may still be
/// reading them, and [`OffscreenSetup::finish`] waits the device idle and frees
/// them. That is why the blocking `draw_and_readback` can drop this on a
/// timeout and leave the leak for `finish`, exactly as it always has.
#[allow(missing_debug_implementations)]
pub struct PendingReadback<'a> {
    setup: &'a OffscreenSetup,
    commands: CommandBufferHandle,
    staging: BufferHandle,
    readback: ReadbackHandle,
    /// The padded readback bytes, filled by [`Device::poll_readback`] once ready.
    staged: Vec<u8>,
    extent: (u32, u32),
    layout: ReadbackLayout,
}

impl PendingReadback<'_> {
    /// Advances the readback. `Ok(None)` means "not landed yet, poll again".
    ///
    /// On `Ready` it destroys the frame's command buffer, staging buffer and
    /// readback, drops the row padding, and hands back the pixels as
    /// [`OffscreenSetup::begin_readback`] documents — four bytes per pixel,
    /// row-major, top row first, in [`OffscreenSetup::format`]'s channel order.
    ///
    /// # Errors
    ///
    /// [`OffscreenError::Hal`] if the readback poll fails.
    pub fn poll(&mut self) -> Result<Option<ReadbackFrame>, OffscreenError> {
        let device = self.setup.device.as_ref();
        match device.poll_readback(self.readback, &mut self.staged)? {
            ReadbackState::Pending => Ok(None),
            ReadbackState::Ready => {
                device.destroy_command_buffer(self.commands);
                device.destroy_buffer(self.staging);
                device.destroy_readback(self.readback);

                // Drop the row padding. Done here rather than left to the caller
                // because the pitch is this module's decision, and a caller that
                // forgot it would get a sheared image — the one failure a
                // structural comparison sees and a per-pixel one does not
                // describe usefully.
                let pixels = compact_rows(
                    &self.staged,
                    self.layout.staged_pitch,
                    self.layout.packed_pitch,
                    self.layout.host_capacity,
                );
                Ok(Some((self.extent, pixels)))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Readback, shared with the engine
// ---------------------------------------------------------------------------

/// The channel order a readback in `format` arrives in.
///
/// Named after the memory order, like the HAL format itself, so the mapping is
/// a rename rather than a judgement.
///
/// **The bug it exists to stop:** an ordinary desktop surface prefers
/// `Bgra8UnormSrgb`, and a readback of one handed to
/// [`Image::from_rgba8`](crcbl_golden::Image::from_rgba8) writes a PNG with red
/// and blue swapped — swapped in a way a structural comparison cannot see,
/// because SSIM is computed on luma and a channel swap barely moves it.
/// [`Image::from_readback`](crcbl_golden::Image::from_readback) does the
/// swizzle, and this is what tells it which one.
///
/// Native-only because [`crcbl_golden`] is: it is what puts a PNG encoder in a
/// binary, and a browser build has no file to write one to.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn channel_order(format: Format) -> crcbl_golden::ChannelOrder {
    match format {
        Format::Bgra8Unorm | Format::Bgra8UnormSrgb => crcbl_golden::ChannelOrder::Bgra,
        _ => crcbl_golden::ChannelOrder::Rgba,
    }
}
