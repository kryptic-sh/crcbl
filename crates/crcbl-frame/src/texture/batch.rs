//! Batched and deferred startup uploads, plus in-frame region staging.

use crcbl_hal::{
    BufferCopy, BufferDesc, BufferImageCopy, BufferUsage, CommandEncoder, CommandEncoderDesc,
    Device, Extent3d, Features, Format, HalError, ImageAspect, ImageDesc, ImageHandle,
    ImageSubresourceLayers, ImageSubresourceRange, ImageType, ImageUsage, ImageViewDesc,
    ImageViewType, MemoryLocation, QueueHandle, QueueKind, ResourceState, SemaphoreDesc,
    SemaphoreKind, SemaphoreSignal, SubmitInfo,
};

use super::cleared::stage_cleared_texture;
use super::{
    ClearedTextureDesc, UploadArgs, UploadedTexture, color_range, create_staging, padded_row_pitch,
    stage_rows, stage_texture,
};

/// A tightly packed region of `format` texels staged for an in-frame copy: a
/// host-visible `TRANSFER_SRC` buffer holding `pixels` with its rows padded to
/// the device's copy alignment, and the row pitch in texels a
/// [`BufferImageCopy`] reading it names.
///
/// The frame-time half of what [`upload_texture`](super::upload_texture) does at start-up, without the
/// image, the barriers or the wait: the caller records the copy inside a
/// [`RenderGraph`](crate::graph::RenderGraph) copy pass, which is where a
/// barrier recorded during a frame belongs. [`ui_pass`](crate::ui_pass)'s image
/// atlas and `crcbl_render`'s sprite atlas are the callers, and each owns the
/// buffer's lifetime.
///
/// # Errors
///
/// [`HalError::InvalidDescriptor`] if `format` has no single colour plane, if
/// the region is empty or if `pixels` is not exactly `width * height` texels;
/// [`HalError`] from creating or writing the buffer, which is destroyed again
/// if the write fails.
pub fn stage_region(
    device: &dyn Device,
    label: &str,
    format: Format,
    (width, height): (u32, u32),
    pixels: &[u8],
) -> Result<(crcbl_hal::BufferHandle, u32), HalError> {
    let texel = format.texel_size(ImageAspect::COLOR).ok_or_else(|| {
        HalError::InvalidDescriptor(format!("{label}: {format:?} has no single colour plane"))
    })?;
    let row_bytes = u64::from(width) * u64::from(texel);
    if width == 0 || height == 0 || pixels.len() as u64 != row_bytes * u64::from(height) {
        return Err(HalError::InvalidDescriptor(format!(
            "{label}: a {width}x{height} {format:?} region is {} bytes, got {}",
            row_bytes * u64::from(height),
            pixels.len()
        )));
    }
    let alignment = device
        .caps()
        .limits
        .optimal_buffer_copy_offset_alignment
        .max(1);
    let row_pitch = padded_row_pitch(row_bytes, texel, alignment);
    let staged = stage_rows(row_bytes, height, row_pitch, pixels).ok_or_else(|| {
        HalError::InvalidDescriptor(format!(
            "{label}: the staged region does not fit in this host's address space"
        ))
    })?;
    let buffer = device.create_buffer(&BufferDesc {
        label: Some(label),
        size: staged.len() as u64,
        usage: BufferUsage::TRANSFER_SRC,
        memory: MemoryLocation::HostUpload,
    })?;
    if let Err(error) = device.write_buffer(buffer, 0, &staged) {
        device.destroy_buffer(buffer);
        return Err(error);
    }
    // `padded_row_pitch` returns a whole number of texels, so this is exact.
    let row_texels = u32::try_from(row_pitch / u64::from(texel)).unwrap_or(u32::MAX);
    Ok((buffer, row_texels))
}

/// Startup uploads recorded into one command buffer and submitted with one
/// wait.
///
/// Each texture added is created at once, its staging written at once, and its
/// copies queued behind the ones before it; each buffer [`fill`](Self::fill)ed
/// is the caller's already, and its copy joins them. Nothing reaches the device
/// until [`submit`](Self::submit). One submission rather than one per upload
/// is the point: on Mesa's ANV the first submit on a fresh device costs several
/// milliseconds and every later round trip through [`Device::wait_idle`] costs
/// more than the copies of an empty page, and a renderer's start-up — this
/// crate's [`crate::ui_pass`], and `crcbl_render`'s forward renderer with its
/// views — makes many small uploads before its first frame.
///
/// The textures are the caller's from the moment they are returned, and
/// neither they nor a filled buffer may be read until `submit` has returned
/// `Ok` — or, after [`submit_deferred`](Self::submit_deferred), by anything
/// but later work on the batch's queue until its [`PendingUpload`] retires.
/// Binding one into a bind group before then is fine: a descriptor names a
/// resource, it does not read it. The staging and zero buffers are the
/// batch's, released when it drops: after the wait if it was submitted, and
/// before any submission if an add or the caller failed first. A deferred
/// submit hands them to its [`PendingUpload`] instead.
///
/// # No encoder until the submit
///
/// The barriers and copies are kept as data and recorded into an encoder that
/// [`submit`](Self::submit) creates, records, finishes and submits in one go —
/// never one held open while the caller does other work. A batch outlives
/// whole build steps that create, finish and submit encoders of their own, and
/// [`Device::create_command_encoder`] says at most one encoder per device may
/// be recording at a time: `crcbl-webgpu` streams every command into the one
/// encoder its browser side last created, so an encoder opened here at
/// [`new`](Self::new) lost its copies to the first encoder a caller made after
/// it.
///
/// # A failed build abandons the batch
///
/// A caller building several objects into one batch destroys what it had
/// created when a later step fails, and the batch still holds copies into
/// those objects. Submitting them would be a copy into a destroyed image, so a
/// caller that rolls back something it added calls [`abandon`](Self::abandon),
/// and every later add and the submit itself refuse. Dropping the batch
/// unsubmitted is the other way out, and the ordinary one: a build that fails
/// returns its error past the batch, and nothing is submitted.
#[derive(Debug)]
pub struct UploadBatch<'a> {
    pub(super) device: &'a dyn Device,
    queue: QueueHandle,
    /// The encoder's name, so a refusal after [`UploadBatch::abandon`] says
    /// which batch it was.
    label: String,
    /// Every upload added, in the order [`submit`](Self::submit) records them.
    /// [`None`] once abandoned, which is what every add and the submit check.
    uploads: Option<Vec<Upload>>,
    pub(super) buffers: Vec<crcbl_hal::BufferHandle>,
}

/// One add to an [`UploadBatch`], kept as what to record rather than recorded,
/// so the batch holds no encoder open — see the type's docs.
#[derive(Debug)]
enum Upload {
    /// A texture's barriers, its zero clear and its copies; see
    /// [`record_texture`].
    Texture {
        image: ImageHandle,
        range: ImageSubresourceRange,
        /// A buffer the copies zero first, and how many bytes of it.
        cleared: Option<(crcbl_hal::BufferHandle, u64)>,
        copies: Vec<BufferImageCopy>,
    },
    /// A [`fill`](UploadBatch::fill): `copy` into a buffer that has never held
    /// anything, left in `final_state`.
    Fill {
        copy: BufferCopy,
        final_state: ResourceState,
    },
}

impl<'a> UploadBatch<'a> {
    /// An empty batch; `label` is the stem of its encoder's name.
    pub fn new(device: &'a dyn Device, queue: QueueHandle, label: &str) -> Self {
        Self {
            device,
            queue,
            label: format!("{label} upload"),
            uploads: Some(Vec::new()),
            buffers: Vec::new(),
        }
    }

    /// The queue the batch submits to, for a builder that holds the batch and
    /// still submits some work of its own.
    pub fn queue(&self) -> QueueHandle {
        self.queue
    }

    /// [`upload_texture_mip_layers`](super::upload_texture_mip_layers), recorded into this batch:
    /// `layers[layer][level]` at `extent`, viewed as `view_type`.
    /// [`upload_texture`](super::upload_texture)'s one image is `&[&[pixels]]` and
    /// [`ImageViewType::D2`].
    ///
    /// # Errors
    ///
    /// As [`upload_texture_mip_layers`](super::upload_texture_mip_layers), before anything is recorded, and
    /// [`HalError::InvalidDescriptor`] once the batch is abandoned.
    pub fn texture(
        &mut self,
        label: &str,
        format: Format,
        extent: (u32, u32),
        layers: &[&[&[u8]]],
        view_type: ImageViewType,
    ) -> Result<UploadedTexture, HalError> {
        self.recording(label)?;
        stage_texture(self, label, format, extent, layers, view_type)
    }

    /// [`upload_cleared_texture`](super::upload_cleared_texture), recorded into this batch.
    ///
    /// # Errors
    ///
    /// As [`upload_cleared_texture`](super::upload_cleared_texture), before anything is recorded, and
    /// [`HalError::InvalidDescriptor`] once the batch is abandoned.
    pub fn cleared_texture(
        &mut self,
        desc: &ClearedTextureDesc<'_>,
    ) -> Result<UploadedTexture, HalError> {
        self.recording(desc.label)?;
        stage_cleared_texture(self, desc)
    }

    /// Writes `contents` over the start of `buffer` once, before any frame
    /// exists, leaving it in `final_state` once submitted.
    ///
    /// For a **device-local** buffer whose first frame reads something real —
    /// a host write cannot reach one, and a clear cannot say anything but zero
    /// and `crcbl-dx12` refuses one outright. `buffer` must carry
    /// [`BufferUsage::TRANSFER_DST`] and must never have held anything: its
    /// contents are discarded rather than transitioned, so a buffer a frame has
    /// already written is the wrong thing to hand this.
    ///
    /// `final_state` is the state the buffer's first importer declares as its
    /// initial one, so the graph's first barrier on it names a state the buffer
    /// is really in. `label` names the staging buffer, `"{label} staging"`.
    ///
    /// # Errors
    ///
    /// [`HalError`] from creating or writing the staging buffer, which is
    /// destroyed again if the write fails, and [`HalError::InvalidDescriptor`]
    /// once the batch is abandoned. Nothing is recorded on either.
    pub fn fill(
        &mut self,
        label: &str,
        buffer: crcbl_hal::BufferHandle,
        contents: &[u8],
        final_state: ResourceState,
    ) -> Result<(), HalError> {
        self.recording(label)?;
        let staging = create_staging(self.device, label, contents)?;
        self.buffers.push(staging);
        self.uploads
            .as_mut()
            .expect("checked by `recording` above, and nothing between abandons")
            .push(Upload::Fill {
                copy: BufferCopy {
                    src: staging,
                    src_offset: 0,
                    dst: buffer,
                    dst_offset: 0,
                    size: contents.len() as u64,
                },
                final_state,
            });
        Ok(())
    }

    /// Throws away everything recorded, because the caller is about to destroy
    /// something it added — see the type's docs. Every later add and
    /// [`submit`](Self::submit) refuse; the staging buffers are still released
    /// when the batch drops.
    pub fn abandon(&mut self) {
        self.uploads = None;
    }

    /// Records every queued copy into one encoder created here, submits it and
    /// waits for the device, leaving every texture in
    /// [`ResourceState::ShaderRead`] and every filled buffer in the state its
    /// [`fill`](Self::fill) named.
    ///
    /// # Errors
    ///
    /// [`HalError`] from finishing, submitting or waiting, and
    /// [`HalError::InvalidDescriptor`] for an abandoned batch, which submits
    /// nothing. The textures and buffers stay the caller's to destroy.
    pub fn submit(mut self) -> Result<(), HalError> {
        let commands = self.finish()?;
        let submitted = self
            .device
            .submit(self.queue, &SubmitInfo::new(&[commands]))
            .and_then(|()| self.device.wait_idle());
        self.device.destroy_command_buffer(commands);
        submitted
    }

    /// [`submit`](Self::submit) without the wait: the copies are submitted
    /// and the staging and zero buffers, the command buffer and a timeline
    /// semaphore the submission signals move into the returned
    /// [`PendingUpload`], which releases them once the GPU is past them.
    ///
    /// For a start-up whose first submission is expensive — pikr measured the
    /// first one on a fresh device at 7–10 ms on an Intel iGPU under Mesa's
    /// ANV, on 2026-10-29 — and which has other work to do before its first
    /// frame: the copies run under it instead of in front of it.
    ///
    /// The textures and filled buffers may be read by any work submitted
    /// **to the same queue** after this returns, with no wait in between; see
    /// [`PendingUpload`] for why that holds on every backend. Work on another
    /// queue, or a host read, must wait for [`PendingUpload::wait`] first.
    ///
    /// # Without timeline semaphores it waits
    ///
    /// A device without [`Features::TIMELINE_SEMAPHORE`] has nothing that
    /// says when the copies are done short of [`Device::wait_idle`], so this
    /// is [`submit`](Self::submit) there, and the [`PendingUpload`] it returns
    /// holds nothing. That is the WebGPU backend's case, and it costs nothing
    /// there: `crcbl-webgpu`'s `wait_idle` does not block, because the browser
    /// keeps a destroyed buffer alive for the work already queued against it.
    ///
    /// # Errors
    ///
    /// As [`submit`](Self::submit), and [`HalError`] from creating the
    /// semaphore. On every error nothing is pending and the buffers have been
    /// released: either nothing was submitted, or (on the waiting path) the
    /// wait has already run or failed as [`submit`](Self::submit)'s does.
    pub fn submit_deferred(mut self) -> Result<PendingUpload, HalError> {
        let device = self.device;
        if !device.caps().supports(Features::TIMELINE_SEMAPHORE) {
            self.submit()?;
            return Ok(PendingUpload { in_flight: None });
        }
        if self.uploads.is_none() {
            return Err(self.abandoned(&self.label));
        }
        let semaphore = device.create_semaphore(&SemaphoreDesc {
            label: Some(&self.label),
            kind: SemaphoreKind::Timeline { initial_value: 0 },
        })?;
        let commands = match self.finish() {
            Ok(commands) => commands,
            Err(error) => {
                device.destroy_semaphore(semaphore);
                return Err(error);
            }
        };
        let signals = [SemaphoreSignal {
            semaphore,
            value: PendingUpload::LANDED,
        }];
        let submit = SubmitInfo {
            command_buffers: &[commands],
            waits: &[],
            signals: &signals,
        };
        if let Err(error) = device.submit(self.queue, &submit) {
            device.destroy_command_buffer(commands);
            device.destroy_semaphore(semaphore);
            return Err(error);
        }
        Ok(PendingUpload {
            in_flight: Some(InFlightUpload {
                semaphore,
                commands,
                buffers: std::mem::take(&mut self.buffers),
            }),
        })
    }

    /// Records every queued upload into one encoder created here and finishes
    /// it, for either submit.
    fn finish(&mut self) -> Result<crcbl_hal::CommandBufferHandle, HalError> {
        let Some(uploads) = self.uploads.take() else {
            return Err(self.abandoned(&self.label));
        };
        let mut encoder = self.device.create_command_encoder(&CommandEncoderDesc {
            label: Some(&self.label),
            queue: self.queue,
        });
        for upload in &uploads {
            upload.record(encoder.as_mut());
        }
        encoder.finish()
    }

    /// `Ok` while the batch is still recording; the refusal naming `label`
    /// once it is abandoned.
    fn recording(&self, label: &str) -> Result<(), HalError> {
        match self.uploads {
            Some(_) => Ok(()),
            None => Err(self.abandoned(label)),
        }
    }

    fn abandoned(&self, what: &str) -> HalError {
        HalError::InvalidDescriptor(format!(
            "{what}: the batch {:?} was abandoned, because something recorded into it was \
             destroyed, so nothing in it may reach the device",
            self.label
        ))
    }

    /// [`submit`](Self::submit) for a batch of the one `texture`, which is
    /// destroyed if the submission fails.
    pub(super) fn submit_one(self, texture: UploadedTexture) -> Result<UploadedTexture, HalError> {
        let device = self.device;
        match self.submit() {
            Ok(()) => Ok(texture),
            Err(error) => {
                texture.destroy(device);
                Err(error)
            }
        }
    }

    /// Creates the image and the view `args` describe and queues its copies,
    /// leaving it in [`ResourceState::ShaderRead`] once submitted.
    pub(super) fn record(&mut self, args: &UploadArgs<'_>) -> Result<UploadedTexture, HalError> {
        let device = self.device;
        let image = device.create_image(&ImageDesc {
            label: Some(args.label),
            image_type: ImageType::D2,
            format: args.format,
            extent: Extent3d {
                width: args.width,
                height: args.height,
                // A `D2` image's `depth_or_layers` is its array length, which
                // the seam says on the field itself.
                depth_or_layers: args.layer_count,
            },
            mip_levels: args.mip_levels,
            samples: 1,
            // `TRANSFER_SRC` as well as the copy's `TRANSFER_DST`, so a test or
            // a capture can copy a level back out — `tests/forward_e2e/page.rs`
            // reads the page's chain that way. Free on every backend: a sampled
            // image that is also a copy source costs no layout, no memory and
            // no decompression it would not already pay.
            usage: ImageUsage::TRANSFER_SRC | ImageUsage::TRANSFER_DST | ImageUsage::SAMPLED,
        })?;
        let view = match device.create_image_view(&ImageViewDesc {
            label: Some(args.label),
            image,
            view_type: args.view_type,
            format: args.format,
            range: color_range(args.mip_levels, args.layer_count),
        }) {
            Ok(view) => view,
            Err(error) => {
                device.destroy_image(image);
                return Err(error);
            }
        };
        self.uploads
            .as_mut()
            .expect("every add checks `recording` before it creates anything")
            .push(Upload::Texture {
                image,
                range: color_range(args.mip_levels, args.layer_count),
                cleared: args.cleared,
                copies: texture_copies(args, image),
            });
        Ok(UploadedTexture { image, view })
    }
}

/// Refuses any `queue` but `device`'s [`QueueKind::Graphics`] queue for an
/// upload [`UploadBatch::submit_deferred`] will not wait for: `what` names the
/// caller, as "a UI pass" or "a forward renderer's view".
///
/// The rule every deferred caller shares, held in one place. Only the queue the
/// frames are submitted to orders the copies before the frames that read them,
/// since nothing waits on the host.
///
/// # Errors
///
/// [`HalError::InvalidDescriptor`] naming both queues.
pub fn require_frame_queue(
    device: &dyn Device,
    queue: QueueHandle,
    what: &str,
) -> Result<(), HalError> {
    let graphics = device.queue(QueueKind::Graphics);
    if graphics == Some(queue) {
        return Ok(());
    }
    Err(HalError::InvalidDescriptor(format!(
        "{what} must be on the device's graphics queue ({graphics:?}), the one its frames are \
         submitted to, and was given {queue:?}: its start-up uploads are not waited for, and \
         only that queue orders them before the frames that read them"
    )))
}

impl Drop for UploadBatch<'_> {
    fn drop(&mut self) {
        for buffer in self.buffers.drain(..) {
            self.device.destroy_buffer(buffer);
        }
    }
}

/// An [`UploadBatch`] submitted by
/// [`submit_deferred`](UploadBatch::submit_deferred) and not yet known to
/// have run: what it still owns, and the timeline value that says when it may
/// go.
///
/// # Why the textures may be sampled before it retires
///
/// The batch's last barrier on each image leaves it in
/// [`ResourceState::ShaderRead`], and what reads it next is a frame submitted
/// to the same queue after it. That is ordered without a host wait on every
/// backend here:
///
/// - **Vulkan**: a pipeline barrier's second synchronisation scope is every
///   command later in *submission order* on the queue, which spans later
///   `vkQueueSubmit`s, and the image's layout is a property of the image, not
///   of the command buffer that transitioned it.
/// - **D3D12**: a resource barrier's state persists past its command list, and
///   command lists on one queue run in `ExecuteCommandLists` order. An image
///   explicitly transitioned does not decay; a buffer does, to `COMMON`, the
///   same as it does after [`UploadBatch::submit`]'s wait.
/// - **Metal**: every resource `crcbl-mtl` allocates is hazard-tracked, and the
///   driver orders tracked hazards between command buffers committed to one
///   queue.
/// - **WebGPU**: never reaches here — [`UploadBatch::submit_deferred`] waits
///   on a device without timeline semaphores, which is every browser's — and
///   `queue.submit` order is WebGPU's own guarantee anyway.
///
/// Another queue has none of these guarantees, which is why the batch's queue
/// must be the one its readers submit to.
///
/// # What it still owns
///
/// The staging and zero buffers the copies read, the command buffer
/// ([`Device::destroy_command_buffer`] may not run before its submission
/// completes) and the semaphore. [`poll`](Self::poll) releases them once the
/// semaphore has reached [`LANDED`](Self::LANDED), without blocking;
/// [`wait`](Self::wait) blocks for it. One of the two must have released them
/// before the device is destroyed: dropping a pending upload leaks them, and
/// says so in the log, because releasing a buffer the GPU may still be reading
/// is the worse failure.
#[derive(Debug)]
#[must_use = "the staging buffers live until the upload is polled or waited for"]
pub struct PendingUpload {
    /// [`None`] once released, and for an upload that waited at its submit.
    in_flight: Option<InFlightUpload>,
}

/// What a [`PendingUpload`] releases.
#[derive(Debug)]
struct InFlightUpload {
    semaphore: crcbl_hal::SemaphoreHandle,
    commands: crcbl_hal::CommandBufferHandle,
    buffers: Vec<crcbl_hal::BufferHandle>,
}

impl PendingUpload {
    /// The value the submission signals its semaphore to once its copies have
    /// run. The semaphore is the upload's own, so it is the first value.
    pub const LANDED: u64 = 1;

    /// Whether everything has been released — at once for an upload that
    /// waited at its submit.
    #[must_use]
    pub const fn is_retired(&self) -> bool {
        self.in_flight.is_none()
    }

    /// Releases everything if the copies have run, without blocking, and says
    /// whether it is now retired.
    ///
    /// # Errors
    ///
    /// [`HalError`] from reading the semaphore — a lost device. Nothing is
    /// released then.
    pub fn poll(&mut self, device: &dyn Device) -> Result<bool, HalError> {
        let Some(in_flight) = &self.in_flight else {
            return Ok(true);
        };
        if device.semaphore_value(in_flight.semaphore)? < Self::LANDED {
            return Ok(false);
        }
        self.release(device);
        Ok(true)
    }

    /// Blocks until the copies have run, then releases everything. Returns at
    /// once for one already retired.
    ///
    /// No timeout, like the [`Device::wait_idle`] it replaces: a GPU that
    /// never finishes is a lost device, which the wait reports.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the wait. Nothing is released then.
    pub fn wait(&mut self, device: &dyn Device) -> Result<(), HalError> {
        let Some(in_flight) = &self.in_flight else {
            return Ok(());
        };
        let wait = crcbl_hal::SemaphoreWait {
            semaphore: in_flight.semaphore,
            value: Self::LANDED,
        };
        if !device.wait_semaphores(&[wait], u64::MAX)? {
            return Err(HalError::Backend(
                "an upload's semaphore wait with no timeout reported a timeout".to_string(),
            ));
        }
        self.release(device);
        Ok(())
    }

    fn release(&mut self, device: &dyn Device) {
        if let Some(in_flight) = self.in_flight.take() {
            for buffer in in_flight.buffers {
                device.destroy_buffer(buffer);
            }
            device.destroy_command_buffer(in_flight.commands);
            device.destroy_semaphore(in_flight.semaphore);
        }
    }
}

impl Drop for PendingUpload {
    fn drop(&mut self) {
        if let Some(in_flight) = &self.in_flight {
            crcbl_core::log::warn!(
                "PendingUpload dropped before it was polled or waited for — {} staging buffers \
                 leaked",
                in_flight.buffers.len()
            );
        }
    }
}

/// One copy per subresource region `args` stages, into `image`.
///
/// A region's `image_extent` is a 2D extent whatever the image is —
/// `crcbl-dx12` refuses anything else by name, because `CopyTextureRegion`
/// addresses one subresource — so the layer and the level are named by
/// `base_layer` and `mip`, and the buffer offset says where that subresource's
/// rows start.
fn texture_copies(args: &UploadArgs<'_>, image: ImageHandle) -> Vec<BufferImageCopy> {
    args.sources
        .iter()
        .flat_map(|source| source.regions.iter().map(move |region| (source, region)))
        .map(|(source, region)| BufferImageCopy {
            buffer: source.buffer,
            buffer_offset: region.buffer_offset,
            buffer_row_length: region.row_texels,
            buffer_image_height: region.extent.height,
            image,
            image_subresource: ImageSubresourceLayers {
                aspect: ImageAspect::COLOR,
                mip: region.mip,
                base_layer: region.layer,
                layer_count: 1,
            },
            image_offset: region.image_offset,
            image_extent: region.extent,
        })
        .collect()
}

impl Upload {
    /// Records this upload into `encoder`. A texture's barriers name only its
    /// image and its own zero buffer, and a fill's only its buffer, so a
    /// batch's uploads do not wait on one another.
    fn record(&self, encoder: &mut dyn CommandEncoder) {
        match self {
            Self::Texture {
                image,
                range,
                cleared,
                copies,
            } => record_texture(encoder, *image, *range, *cleared, copies),
            Self::Fill { copy, final_state } => {
                // `Undefined` as the source: the buffer has never held
                // anything, so there is no state to preserve and its contents
                // are discarded rather than transitioned.
                encoder.pipeline_barrier(&crcbl_hal::Barriers {
                    buffers: &[crcbl_hal::BufferBarrier::new(
                        copy.dst,
                        ResourceState::Undefined,
                        ResourceState::TransferDst,
                    )],
                    ..Default::default()
                });
                encoder.copy_buffer_to_buffer(copy);
                encoder.pipeline_barrier(&crcbl_hal::Barriers {
                    buffers: &[crcbl_hal::BufferBarrier::new(
                        copy.dst,
                        ResourceState::TransferDst,
                        *final_state,
                    )],
                    ..Default::default()
                });
            }
        }
    }
}

/// Records `image`'s barriers, its zero clear and `copies`, leaving it in
/// [`ResourceState::ShaderRead`].
fn record_texture(
    encoder: &mut dyn CommandEncoder,
    image: ImageHandle,
    range: ImageSubresourceRange,
    cleared: Option<(crcbl_hal::BufferHandle, u64)>,
    copies: &[BufferImageCopy],
) {
    // Undefined → TransferDst: the image has never held anything, so its old
    // contents are explicitly discarded rather than transitioned. The range
    // covers every level of every layer, so one barrier serves all the copies
    // below.
    encoder.pipeline_barrier(&crcbl_hal::Barriers {
        images: &[crcbl_hal::ImageBarrier::new(
            image,
            range,
            ResourceState::Undefined,
            ResourceState::TransferDst,
        )],
        ..Default::default()
    });

    // Outside any pass, and before the copies that read it: a clear is recorded
    // into the same command buffer, so it runs first on every backend. The
    // buffer is then moved to a copy source explicitly, because the clear left
    // it a copy destination: D3D12 promotes a buffer implicitly only out of
    // `COMMON`, which a fresh one is in and this one no longer is.
    if let Some((buffer, size)) = cleared {
        encoder.clear_buffer(buffer, 0, size);
        encoder.pipeline_barrier(&crcbl_hal::Barriers {
            buffers: &[crcbl_hal::BufferBarrier::new(
                buffer,
                ResourceState::TransferDst,
                ResourceState::TransferSrc,
            )],
            ..Default::default()
        });
    }

    for copy in copies {
        encoder.copy_buffer_to_image(copy);
    }

    encoder.pipeline_barrier(&crcbl_hal::Barriers {
        images: &[crcbl_hal::ImageBarrier::new(
            image,
            range,
            ResourceState::TransferDst,
            ResourceState::ShaderRead,
        )],
        ..Default::default()
    });
}
