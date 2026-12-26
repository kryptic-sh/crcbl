//! One texture upload, for every format and every caller.
//!
//! ```text
//! pixels ──pad rows to the device's copy alignment──▶ staging buffer
//!            │
//!            └──barrier ▸ copy_buffer_to_image ▸ barrier──▶ sampled image + view
//! ```
//!
//! # One layer or several, one level or a chain
//!
//! [`upload_texture`] uploads a single-layer `D2` image, which is what a sprite
//! sheet and a glyph atlas are. [`upload_texture_layers`] uploads several layers
//! of the same size into one `D2Array` image, which is the GPU-driven rendering
//! plan's (`docs/rendering.md`)
//! [`ArrayPages`](crcbl_hal::BindingModel::ArrayPages) page: one image, one
//! descriptor, and a layer index in the material row selecting between them.
//! [`upload_texture_mip_layers`] is the same page with every layer's mip chain
//! behind it, for filtering; [`crate::mip`] builds that chain on the host.
//!
//! All three go through the same body, and it records **one copy per level of
//! every layer** rather than one covering all of them. That is not caution: a
//! copy region's extent is a 2D extent on every backend here — `crcbl-dx12`
//! refuses a `depth_or_layers` other than 1 by name, because
//! `CopyTextureRegion` addresses one subresource — so the layer travels in
//! [`ImageSubresourceLayers::base_layer`](crcbl_hal::ImageSubresourceLayers::base_layer), the level in
//! [`ImageSubresourceLayers::mip`](crcbl_hal::ImageSubresourceLayers::mip), and the buffer offset says where that
//! subresource's rows start.
//!
//! # A page that starts empty
//!
//! [`upload_cleared_texture`] is the same copy for an image that is mostly
//! zeroes — an atlas when it is created. The zeroes are written by a
//! [`clear_buffer`](crcbl_hal::CommandEncoder::clear_buffer) on the GPU and
//! copied into every layer, and only the rectangles written over them are
//! staged from the host. See that function for why the difference is the wasm
//! heap's.
//!
//! # Several at once
//!
//! Each function above is a batch of one: it records its copies, submits them
//! and waits. A caller with many uploads to make before its first frame records
//! them all into one [`UploadBatch`] instead, and pays for one submission and
//! one wait. The batch also carries [`UploadBatch::fill`], the same staging
//! copy into a device-local *buffer*, so a renderer's start-up state rides the
//! same submission as its textures. A caller with work of its own to do before
//! its first frame — [`crate::ui_pass`]'s renderer, and `crcbl_render`'s
//! forward renderer — submits the batch with
//! [`UploadBatch::submit_deferred`] instead, which does not wait: the copies
//! run under that work, and the [`PendingUpload`] it returns frees the staging
//! once the GPU is past it.
//!
//! This is a **startup** path, not a frame path: it records its own barriers
//! and blocks on [`Device::wait_idle`], which is only legal because no graph
//! is being recorded while it runs. See this crate's docs on the one rule — the
//! two staging uploads (`crcbl_render::forward`'s cube and this) are its named
//! exceptions. Its barriers name only the image it creates, so a caller between
//! two frames — `ForwardRenderer::replace_page`
//! reloading a page — touches nothing a frame in flight reads, and the wait
//! means no frame can bind the image before its copy has landed. A deferred
//! submit has no wait, and leans on queue order instead: see [`PendingUpload`]
//! for why that holds for a frame on the same queue.
//!
//! # Why it is not in `ui_pass`
//!
//! It was, and it was `R8_UNORM` only, with the glyph atlas's labels baked in.
//! The interesting part is that the old code was *right by coincidence*: it
//! computed a row pitch from `width`, called it `row_texels`, and handed it to
//! [`BufferImageCopy::buffer_row_length`](crcbl_hal::BufferImageCopy::buffer_row_length) — which really is in texels, and
//! really did equal the byte count, because `R8Unorm` is one byte per texel.
//! For `Rgba8Unorm` the two differ by four, so the pitch here is computed in
//! **bytes** and converted back to texels exactly once, at the copy.

mod batch;
mod cleared;

pub use batch::{PendingUpload, UploadBatch, require_frame_queue, stage_region};
pub use cleared::{ClearedTextureDesc, upload_cleared_texture};

use crcbl_hal::{
    BufferDesc, BufferUsage, Device, Extent3d, Format, HalError, ImageAspect, ImageHandle,
    ImageSubresourceRange, ImageType, ImageViewHandle, ImageViewType, MemoryLocation, Offset3d,
    QueueHandle,
};

use crate::mip::level_extent;

/// A texture that has been uploaded: the image, and the view callers bind.
///
/// The two travel together because they die together, and every caller that
/// kept them as two loose handles has had to remember that on both its failure
/// path and its teardown path. [`UploadedTexture::destroy`] is the one place
/// the order lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadedTexture {
    /// The device-local image the copy filled.
    pub image: ImageHandle,
    /// A full-subresource colour view of [`UploadedTexture::image`]: `D2` from
    /// [`upload_texture`], `D2Array` from [`upload_texture_layers`] and
    /// [`upload_texture_mip_layers`].
    pub view: ImageViewHandle,
}

impl UploadedTexture {
    /// Releases the view and then the image. The device must be idle.
    pub fn destroy(&self, device: &dyn Device) {
        device.destroy_image_view(self.view);
        device.destroy_image(self.image);
    }
}

/// Uploads a 2D colour texture via a staging-buffer copy, and returns the image
/// and a view onto it.
///
/// `label` names the image and the view, and is the stem of the staging
/// buffer's and the encoder's names, so a capture shows which texture an
/// upload belonged to.
///
/// `pixels` must be exactly `width * height * texel_size` bytes, tightly
/// packed; the row padding the device's copy alignment wants is added here.
/// Padding rather than packing is what makes one upload path work on both
/// backends: Vulkan takes either, WebGPU requires a 256-byte row pitch and says
/// so through
/// [`optimal_buffer_copy_offset_alignment`](crcbl_hal::Limits::optimal_buffer_copy_offset_alignment).
///
/// Every object this creates is released on every path out, including the
/// failing ones: a `?` that dropped the staging buffer on the floor would leak
/// one per failed startup, and the recorder's leak assertions would only notice
/// once something actually failed.
///
/// # Errors
///
/// [`HalError::InvalidDescriptor`] if `format` has no single colour plane, if
/// either extent is zero, or if `pixels` is not exactly the size the extent and
/// the format imply — the last of which used to be a `copy_from_slice` panic
/// naming neither number. [`HalError`] from any seam call otherwise; an extent
/// past the device's `max_image_2d` is the device's to refuse, not this
/// function's.
pub fn upload_texture(
    device: &dyn Device,
    queue: QueueHandle,
    label: &str,
    format: Format,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<UploadedTexture, HalError> {
    upload(
        device,
        queue,
        label,
        format,
        (width, height),
        &[&[pixels]],
        ImageViewType::D2,
    )
}

/// Uploads several equally-sized layers into one `D2Array` colour image, and
/// returns it with an array view onto every layer.
///
/// An [`ArrayPages`](crcbl_hal::BindingModel::ArrayPages) page: the index a
/// material row carries is a layer of the image this returns. One image rather
/// than one descriptor per texture is what makes the lookup need no
/// [`Features::DESCRIPTOR_INDEXING`](crcbl_hal::Features::DESCRIPTOR_INDEXING),
/// and therefore run on every backend the engine has — see
/// `crcbl_render::forward`, which builds the page this crate's only caller binds.
///
/// Every slice in `layers` must be exactly one tightly packed
/// `width * height * texel_size` image, and they become layers 0, 1, … in the
/// order given. [`upload_texture`]'s account of the label, the row padding and
/// the release-on-every-path rule applies here unchanged. The image has one
/// mip level; [`upload_texture_mip_layers`] is the form that carries a chain.
///
/// # Errors
///
/// [`upload_texture`]'s errors, plus [`HalError::InvalidDescriptor`] when
/// `layers` is empty — a zero-layer image is not a page, and it reaches the
/// device as a zero extent whose complaint names a different thing. A layer
/// count past the device's `max_image_array_layers` is the device's to refuse.
pub fn upload_texture_layers(
    device: &dyn Device,
    queue: QueueHandle,
    label: &str,
    format: Format,
    width: u32,
    height: u32,
    layers: &[&[u8]],
) -> Result<UploadedTexture, HalError> {
    let chains: Vec<[&[u8]; 1]> = layers.iter().map(|pixels| [*pixels]).collect();
    let layers: Vec<&[&[u8]]> = chains.iter().map(|chain| &chain[..]).collect();
    upload(
        device,
        queue,
        label,
        format,
        (width, height),
        &layers,
        ImageViewType::D2Array,
    )
}

/// [`upload_texture_layers`] with a mip chain behind every layer: one
/// `D2Array` image whose level count is the chain's length, and an array view
/// onto every level of every layer.
///
/// `layers[layer][level]` is level `level` of layer `layer`, tightly packed at
/// that level's extent — `width` and `height` each halved per level and never
/// below one texel, which is [`crate::mip::level_extent`] and every backend's
/// own definition. Every layer carries the same number of levels, at least one
/// and at most the full chain
/// [`Extent3d::full_mip_levels`](crcbl_hal::Extent3d::full_mip_levels) counts;
/// a shorter chain is legal and leaves the sampler's `lod_max` to the caller.
///
/// # Errors
///
/// [`upload_texture_layers`]'s errors, plus [`HalError::InvalidDescriptor`]
/// when a layer has no levels, when two layers disagree on how many, when the
/// count exceeds the full chain, or when a level is not exactly its own
/// extent's worth of texels — each naming the layer and the level.
pub fn upload_texture_mip_layers(
    device: &dyn Device,
    queue: QueueHandle,
    label: &str,
    format: Format,
    width: u32,
    height: u32,
    layers: &[&[&[u8]]],
) -> Result<UploadedTexture, HalError> {
    upload(
        device,
        queue,
        label,
        format,
        (width, height),
        layers,
        ImageViewType::D2Array,
    )
}

/// Texels written over an [`upload_cleared_texture`] image as it is created: a
/// `width` by `height` rectangle of layer `layer`, its top-left texel at `x`,
/// `y`.
#[derive(Clone, Copy, Debug)]
pub struct TexturePatch<'a> {
    /// The array layer the rectangle is written to.
    pub layer: u32,
    /// The rectangle's left column.
    pub x: u32,
    /// The rectangle's top row.
    pub y: u32,
    /// Its width in texels.
    pub width: u32,
    /// Its height in texels.
    pub height: u32,
    /// Exactly `width * height * texel_size` bytes, tightly packed, rows top to
    /// bottom.
    pub pixels: &'a [u8],
}

/// The body the public uploads share, as a batch of one.
///
/// `extent` is `(width, height)` as one argument rather than two, which is what
/// keeps this inside the argument count the public wrappers already sit at.
fn upload(
    device: &dyn Device,
    queue: QueueHandle,
    label: &str,
    format: Format,
    extent: (u32, u32),
    layers: &[&[&[u8]]],
    view_type: ImageViewType,
) -> Result<UploadedTexture, HalError> {
    let mut batch = UploadBatch::new(device, queue, label);
    let texture = batch.texture(label, format, extent, layers, view_type)?;
    batch.submit_one(texture)
}

/// Validates `layers`, stages every level of every layer into one buffer, and
/// records the copies into `batch`.
fn stage_texture(
    batch: &mut UploadBatch<'_>,
    label: &str,
    format: Format,
    extent: (u32, u32),
    layers: &[&[&[u8]]],
    view_type: ImageViewType,
) -> Result<UploadedTexture, HalError> {
    let device = batch.device;
    let (width, height) = extent;
    let texel = image_texel(label, format, extent)?;
    let layer_count = u32::try_from(layers.len()).unwrap_or(u32::MAX);
    if layer_count == 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "{label}: a texture needs at least one layer of pixels"
        )));
    }
    let mip_levels = u32::try_from(layers[0].len()).unwrap_or(u32::MAX);
    let full_chain = Extent3d::d2(width, height).full_mip_levels(ImageType::D2);
    if mip_levels == 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "{label}: layer 0 has no mip levels; a layer needs at least its own texels"
        )));
    }
    if mip_levels > full_chain {
        return Err(HalError::InvalidDescriptor(format!(
            "{label}: {mip_levels} mip levels for a {width}x{height} image, whose full chain \
             is {full_chain}"
        )));
    }

    let alignment = device
        .caps()
        .limits
        .optimal_buffer_copy_offset_alignment
        .max(1);

    // Every level of every layer is validated and staged in the order the
    // copies below read them: layer-major, level-minor. Each level's rows are a
    // multiple of the alignment, so stacking them puts every subresource's own
    // offset on it too — which is what lets each copy name one buffer offset.
    let mut padded = Vec::new();
    let mut regions = Vec::with_capacity(layers.len() * mip_levels as usize);
    for (layer, chain) in layers.iter().enumerate() {
        if chain.len() as u32 != mip_levels {
            return Err(HalError::InvalidDescriptor(format!(
                "{label}: layer {layer} carries {} mip levels and layer 0 carries {mip_levels}; \
                 every layer of one image has the same chain",
                chain.len()
            )));
        }
        for (level, pixels) in chain.iter().enumerate() {
            let level_width = level_extent(width, level as u32);
            let level_height = level_extent(height, level as u32);
            let row_bytes = u64::from(level_width) * u64::from(texel);
            let expected = row_bytes * u64::from(level_height);
            if pixels.len() as u64 != expected {
                return Err(HalError::InvalidDescriptor(format!(
                    "{label}: layer {layer} level {level} of a {width}x{height} {format:?} image \
                     is {level_width}x{level_height}, {expected} bytes ({texel} per texel), got {}",
                    pixels.len()
                )));
            }
            let row_pitch = padded_row_pitch(row_bytes, texel, alignment);
            let staged =
                stage_rows(row_bytes, level_height, row_pitch, pixels).ok_or_else(|| {
                    HalError::InvalidDescriptor(format!(
                        "{label}: a staging image of {} bytes and more does not fit in this \
                         host's address space",
                        padded.len()
                    ))
                })?;
            regions.push(StagedRegion {
                buffer_offset: padded.len() as u64,
                // The copy is in texels; the pitch above is in bytes.
                // `padded_row_pitch` guarantees the division is exact.
                row_texels: u32::try_from(row_pitch / u64::from(texel)).unwrap_or(u32::MAX),
                extent: Extent3d::d2(level_width, level_height),
                layer: layer as u32,
                mip: level as u32,
                image_offset: Offset3d { x: 0, y: 0, z: 0 },
            });
            padded.extend_from_slice(&staged);
        }
    }

    let staging = create_staging(device, label, &padded)?;
    batch.buffers.push(staging);
    batch.record(&UploadArgs {
        label,
        format,
        width,
        height,
        layer_count,
        mip_levels,
        view_type,
        cleared: None,
        sources: &[CopySource {
            buffer: staging,
            regions: &regions,
        }],
    })
}

/// The bytes one texel of `format` occupies, once `format` and `extent` are
/// known to describe an image this module can stage.
///
/// # Errors
///
/// [`HalError::InvalidDescriptor`] for a format with no single colour plane, a
/// block-compressed format, or a zero extent, each naming `label`.
fn image_texel(label: &str, format: Format, (width, height): (u32, u32)) -> Result<u32, HalError> {
    // `texel_size`, not `block_size`: it is the number a `BufferImageCopy` is
    // sized against, and it is `None` for exactly the formats this path cannot
    // describe — a combined depth/stencil format, whose two planes need two
    // copies and neither of which is a `COLOR` aspect.
    let texel = format.texel_size(ImageAspect::COLOR).ok_or_else(|| {
        HalError::InvalidDescriptor(format!(
            "{label}: {format:?} has no single colour plane, so it cannot be uploaded as one \
             colour-aspect copy"
        ))
    })?;
    // A compressed format's `block_size` covers a 4×4 block, not one texel, so
    // the per-texel sizing below would be wrong by a factor of four: a BC1 row
    // is `ceil(width / 4) × 8` bytes, not `width × 8`. No caller uploads one
    // today; refuse rather than corrupt.
    if format.is_compressed() {
        return Err(HalError::InvalidDescriptor(format!(
            "{label}: {format:?} is block-compressed and this path sizes per texel; \
             it cannot be uploaded as a colour-aspect copy"
        )));
    }
    if width == 0 || height == 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "{label}: texture extent {width}x{height} must be non-zero in both dimensions"
        )));
    }
    Ok(texel)
}

/// A host-visible `TRANSFER_SRC` buffer labelled `"{label} staging"` holding
/// `bytes`, destroyed again if the write fails.
fn create_staging(
    device: &dyn Device,
    label: &str,
    bytes: &[u8],
) -> Result<crcbl_hal::BufferHandle, HalError> {
    let staging_label = format!("{label} staging");
    let staging = device.create_buffer(&BufferDesc {
        label: Some(&staging_label),
        size: bytes.len() as u64,
        usage: BufferUsage::TRANSFER_SRC,
        memory: MemoryLocation::HostUpload,
    })?;
    if let Err(error) = device.write_buffer(staging, 0, bytes) {
        device.destroy_buffer(staging);
        return Err(error);
    }
    Ok(staging)
}

/// The row pitch in **bytes**: at least `row_bytes`, a multiple of `alignment`,
/// and a whole number of `texel`-byte texels.
///
/// The last of those is why this is not one `next_multiple_of` call. The copy
/// expresses its pitch in texels, so a byte pitch that is not divisible by the
/// texel size cannot be expressed at all. Every real device's alignment is a
/// power of two at least as large as any uncompressed texel, so in practice the
/// lcm *is* the alignment — this costs nothing and removes the assumption.
///
/// `texel` is the byte size of one texel; a zero is treated as one rather than
/// dividing by zero.
pub fn padded_row_pitch(row_bytes: u64, texel: u32, alignment: u64) -> u64 {
    let texel = u64::from(texel).max(1);
    let alignment = alignment.max(1);
    let step = texel / gcd(texel, alignment) * alignment;
    row_bytes.next_multiple_of(step)
}

/// Greatest common divisor, for [`padded_row_pitch`]'s lcm.
fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Copies `height` tightly-packed rows of `row_bytes` into a buffer whose rows
/// are `row_pitch` bytes apart, zero-filling the padding.
///
/// `None` only when the padded image does not fit in a `usize`, which on a
/// 64-bit host means the caller asked for more than the address space.
fn stage_rows(row_bytes: u64, height: u32, row_pitch: u64, pixels: &[u8]) -> Option<Vec<u8>> {
    let size = usize::try_from(row_pitch * u64::from(height)).ok()?;
    let row_bytes = usize::try_from(row_bytes).ok()?;
    let row_pitch = usize::try_from(row_pitch).ok()?;
    let mut padded = vec![0u8; size];
    for row in 0..height as usize {
        let src = row * row_bytes;
        let dst = row * row_pitch;
        padded[dst..dst + row_bytes].copy_from_slice(&pixels[src..src + row_bytes]);
    }
    Some(padded)
}

/// One subresource's place in the staging buffer: what its
/// [`BufferImageCopy`](crcbl_hal::BufferImageCopy) names besides the buffer and the image.
struct StagedRegion {
    /// Where this subresource's first row starts, on the copy alignment.
    buffer_offset: u64,
    /// The padded row pitch, in texels — the unit
    /// [`BufferImageCopy::buffer_row_length`](crcbl_hal::BufferImageCopy::buffer_row_length) documents.
    row_texels: u32,
    /// This level's own extent, halved from the image's per level.
    extent: Extent3d,
    layer: u32,
    mip: u32,
    /// Where in that subresource the rows land: the origin for a whole level,
    /// the rectangle's corner for a [`TexturePatch`].
    image_offset: Offset3d,
}

/// One buffer the copies read, and the regions they read from it.
struct CopySource<'a> {
    buffer: crcbl_hal::BufferHandle,
    regions: &'a [StagedRegion],
}

/// Everything [`UploadBatch::record`] needs that is not the device, the queue
/// or the bytes — one struct rather than seven positional arguments, which is what
/// `clippy::too_many_arguments` is objecting to and also what makes the two
/// `u32`s impossible to swap at the call site.
struct UploadArgs<'a> {
    label: &'a str,
    format: Format,
    width: u32,
    height: u32,
    /// Array layers in the image.
    layer_count: u32,
    /// Mip levels in the image, and in every layer's chain.
    mip_levels: u32,
    /// `D2` for one layer, `D2Array` for a page. Not derived from
    /// `layer_count`: a one-layer array view is a legitimate thing to want, and
    /// the shader's declaration is what decides which it is.
    view_type: ImageViewType,
    /// A buffer the copies zero first, and how many bytes of it, for
    /// [`upload_cleared_texture`].
    cleared: Option<(crcbl_hal::BufferHandle, u64)>,
    /// Every copy, in the order they are recorded.
    sources: &'a [CopySource<'a>],
}

/// The whole of a colour image `mips` levels deep and `layers` layers deep.
pub const fn color_range(mips: u32, layers: u32) -> ImageSubresourceRange {
    ImageSubresourceRange {
        aspect: ImageAspect::COLOR,
        base_mip: 0,
        mip_count: mips,
        base_layer: 0,
        layer_count: layers,
    }
}

// `Instance::create_device` is native-only: see the `crcbl_hal::device` module docs.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
