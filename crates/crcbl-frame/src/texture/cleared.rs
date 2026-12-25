//! Cleared-texture uploads: GPU-zeroed pages with host-staged patches.

use crcbl_hal::{
    BufferDesc, BufferUsage, Device, Extent3d, Format, HalError, ImageViewType, MemoryLocation,
    Offset3d, QueueHandle,
};

use super::{
    CopySource, StagedRegion, TexturePatch, UploadArgs, UploadBatch, UploadedTexture,
    create_staging, image_texel, padded_row_pitch, stage_rows,
};

/// The image [`upload_cleared_texture`] creates, and what goes on it.
#[derive(Clone, Copy, Debug)]
pub struct ClearedTextureDesc<'a> {
    /// Names the image and the view, and is the stem of the buffers' and the
    /// encoder's names, as in [`upload_texture`](super::upload_texture).
    pub label: &'a str,
    /// An uncompressed format with a single colour plane.
    pub format: Format,
    /// Width of every layer, in texels.
    pub width: u32,
    /// Height of every layer, in texels.
    pub height: u32,
    /// Array layers in the image; at least one.
    pub layers: u32,
    /// `D2` or `D2Array`: the shader's declaration decides, not `layers`.
    pub view_type: ImageViewType,
    /// Rectangles written over the zeroes, in order.
    pub patches: &'a [TexturePatch<'a>],
}

/// Creates a sampled colour image whose every texel is zero, with `patches`
/// written over it, and returns it with a full view.
///
/// **For a page that is mostly empty**, which is what an atlas is when it is
/// created: [`crate::ui_pass`]'s image atlas and glyph pages. Staging such a
/// page through [`upload_texture`](super::upload_texture) builds every zero texel on the host, pads a
/// second copy of it, and writes it into a staging buffer — and on
/// `crcbl-webgpu` that write is bytes on the command stream, which lives in the
/// wasm heap, grows to hold the whole start-up frame and never gives the
/// address space back. Here the zeroes never exist on the host: one
/// device-local buffer a layer in size is zeroed by
/// [`clear_buffer`](crcbl_hal::CommandEncoder::clear_buffer) and copied into
/// every layer, and only the patches are staged and written. The page is
/// transparent black where nothing was patched, on every backend, rather than
/// whatever an uninitialised image held.
///
/// One mip level. The same startup rules as [`upload_texture`](super::upload_texture): it records its
/// own barriers, blocks on [`Device::wait_idle`], and releases every buffer it
/// created on every path out.
///
/// # Errors
///
/// [`upload_texture`](super::upload_texture)'s format and extent errors;
/// [`HalError::InvalidDescriptor`] for zero layers, and for a patch that is
/// empty, is not on a layer or inside the extent, or whose `pixels` is not its
/// own size — naming the patch. [`HalError`] from any seam call otherwise.
pub fn upload_cleared_texture(
    device: &dyn Device,
    queue: QueueHandle,
    desc: &ClearedTextureDesc<'_>,
) -> Result<UploadedTexture, HalError> {
    let mut batch = UploadBatch::new(device, queue, desc.label);
    let texture = batch.cleared_texture(desc)?;
    batch.submit_one(texture)
}

/// [`upload_cleared_texture`]'s validation and staging, recorded into
/// `batch`.
pub(super) fn stage_cleared_texture(
    batch: &mut UploadBatch<'_>,
    desc: &ClearedTextureDesc<'_>,
) -> Result<UploadedTexture, HalError> {
    let device = batch.device;
    let label = desc.label;
    let texel = image_texel(label, desc.format, (desc.width, desc.height))?;
    if desc.layers == 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "{label}: a texture needs at least one layer"
        )));
    }
    let alignment = device
        .caps()
        .limits
        .optimal_buffer_copy_offset_alignment
        .max(1);
    let full = u64::from(desc.width) * u64::from(texel);
    let full_pitch = padded_row_pitch(full, texel, alignment);
    // Whole words: `vkCmdFillBuffer` and `crcbl-dx12`'s clear refuse a size that
    // is not a multiple of four.
    let cleared = (full_pitch * u64::from(desc.height)).next_multiple_of(CLEAR_WORD_BYTES);
    let patches = stage_patches(desc, texel, alignment)?;
    let row_texels = u32::try_from(full_pitch / u64::from(texel)).unwrap_or(u32::MAX);
    let layer_regions = zero_regions(desc, row_texels);
    record_cleared(batch, desc, cleared, &layer_regions, patches)
}

/// The staged patch bytes and the regions of the upload buffer they fill.
struct Patches {
    bytes: Vec<u8>,
    regions: Vec<StagedRegion>,
}

/// Validates every patch against the image and one another, and stages it into
/// the one bytes buffer patches share.
fn stage_patches(
    desc: &ClearedTextureDesc<'_>,
    texel: u32,
    alignment: u64,
) -> Result<Patches, HalError> {
    let label = desc.label;
    let mut patched = Vec::new();
    let mut patch_regions = Vec::with_capacity(desc.patches.len());
    for (index, patch) in desc.patches.iter().enumerate() {
        let inside = patch
            .x
            .checked_add(patch.width)
            .is_some_and(|right| right <= desc.width)
            && patch
                .y
                .checked_add(patch.height)
                .is_some_and(|bottom| bottom <= desc.height);
        if patch.width == 0 || patch.height == 0 || patch.layer >= desc.layers || !inside {
            return Err(HalError::InvalidDescriptor(format!(
                "{label}: patch {index} is {}x{} at {},{} on layer {}, which is not a non-empty \
                 rectangle inside a {}x{} image of {} layer(s)",
                patch.width,
                patch.height,
                patch.x,
                patch.y,
                patch.layer,
                desc.width,
                desc.height,
                desc.layers
            )));
        }
        if let Some(other) = desc.patches[..index]
            .iter()
            .position(|earlier| earlier.layer == patch.layer && overlaps(earlier, patch))
        {
            return Err(HalError::InvalidDescriptor(format!(
                "{label}: patch {index} overlaps patch {other} on layer {}, and a texel written \
                 twice in one upload is a synchronisation hazard",
                patch.layer
            )));
        }
        let row_bytes = u64::from(patch.width) * u64::from(texel);
        let expected = row_bytes * u64::from(patch.height);
        if patch.pixels.len() as u64 != expected {
            return Err(HalError::InvalidDescriptor(format!(
                "{label}: patch {index} is {}x{} {:?}, {expected} bytes, got {}",
                patch.width,
                patch.height,
                desc.format,
                patch.pixels.len()
            )));
        }
        let row_pitch = padded_row_pitch(row_bytes, texel, alignment);
        let staged =
            stage_rows(row_bytes, patch.height, row_pitch, patch.pixels).ok_or_else(|| {
                HalError::InvalidDescriptor(format!(
                    "{label}: patch {index} does not fit in this host's address space"
                ))
            })?;
        patch_regions.push(StagedRegion {
            buffer_offset: patched.len() as u64,
            row_texels: u32::try_from(row_pitch / u64::from(texel)).unwrap_or(u32::MAX),
            extent: Extent3d::d2(patch.width, patch.height),
            layer: patch.layer,
            mip: 0,
            image_offset: Offset3d {
                x: i32::try_from(patch.x).unwrap_or(i32::MAX),
                y: i32::try_from(patch.y).unwrap_or(i32::MAX),
                z: 0,
            },
        });
        patched.extend_from_slice(&staged);
    }
    Ok(Patches {
        bytes: patched,
        regions: patch_regions,
    })
}

/// The regions of every layer no patch touches: the zeroes go only where no
/// patch does, so no texel is written twice — two unbarriered writes to one
/// subresource in one command buffer are a synchronisation hazard Vulkan's
/// sync validation reports.
fn zero_regions(desc: &ClearedTextureDesc<'_>, row_texels: u32) -> Vec<StagedRegion> {
    (0..desc.layers)
        .flat_map(|layer| {
            let covered: Vec<&TexturePatch<'_>> = desc
                .patches
                .iter()
                .filter(|patch| patch.layer == layer)
                .collect();
            uncovered(desc.width, desc.height, &covered)
                .into_iter()
                .map(move |(x, y, width, height)| StagedRegion {
                    buffer_offset: 0,
                    row_texels,
                    extent: Extent3d::d2(width, height),
                    layer,
                    mip: 0,
                    image_offset: Offset3d {
                        x: i32::try_from(x).unwrap_or(i32::MAX),
                        y: i32::try_from(y).unwrap_or(i32::MAX),
                        z: 0,
                    },
                })
        })
        .collect()
}

/// Creates the zeroed device-local buffer and, when there are patches, their
/// host-visible staging buffer, and records the upload into `batch`.
fn record_cleared(
    batch: &mut UploadBatch<'_>,
    desc: &ClearedTextureDesc<'_>,
    cleared: u64,
    layer_regions: &[StagedRegion],
    patches: Patches,
) -> Result<UploadedTexture, HalError> {
    let device = batch.device;
    let label = desc.label;
    // Device-local, because a clear writes into the buffer on the GPU: a
    // `crcbl-dx12` upload-heap buffer can never be a copy destination.
    let zero_label = format!("{label} zero");
    let zero = device.create_buffer(&BufferDesc {
        label: Some(&zero_label),
        size: cleared,
        usage: BufferUsage::TRANSFER_SRC | BufferUsage::TRANSFER_DST,
        memory: MemoryLocation::DeviceLocal,
    })?;
    batch.buffers.push(zero);
    let staging = if patches.bytes.is_empty() {
        None
    } else {
        let staging = create_staging(device, label, &patches.bytes)?;
        batch.buffers.push(staging);
        Some(staging)
    };
    let zero_source = CopySource {
        buffer: zero,
        regions: layer_regions,
    };
    let sources: Vec<CopySource<'_>> = core::iter::once(zero_source)
        .chain(staging.map(|buffer| CopySource {
            buffer,
            regions: &patches.regions,
        }))
        .collect();
    batch.record(&UploadArgs {
        label,
        format: desc.format,
        width: desc.width,
        height: desc.height,
        layer_count: desc.layers,
        mip_levels: 1,
        view_type: desc.view_type,
        cleared: Some((zero, cleared)),
        sources: &sources,
    })
}

/// Whether two patches share a texel.
fn overlaps(a: &TexturePatch<'_>, b: &TexturePatch<'_>) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

/// The rectangles of a `width` by `height` layer that no patch in `covered`
/// touches, as `(x, y, width, height)`: the layer cut into horizontal bands at
/// every patch's top and bottom edge, and each band's gaps between patches.
/// The patches must not overlap and must lie inside the layer.
fn uncovered(width: u32, height: u32, covered: &[&TexturePatch<'_>]) -> Vec<(u32, u32, u32, u32)> {
    let mut edges: Vec<u32> = covered
        .iter()
        .flat_map(|patch| [patch.y, patch.y + patch.height])
        .chain([0, height])
        .collect();
    edges.sort_unstable();
    edges.dedup();
    let mut gaps = Vec::new();
    for band in edges.windows(2) {
        let (top, bottom) = (band[0], band[1]);
        let mut spans: Vec<(u32, u32)> = covered
            .iter()
            .filter(|patch| patch.y < bottom && top < patch.y + patch.height)
            .map(|patch| (patch.x, patch.x + patch.width))
            .collect();
        spans.sort_unstable();
        let mut x = 0;
        for (left, right) in spans.into_iter().chain([(width, width)]) {
            if left > x {
                gaps.push((x, top, left - x, bottom - top));
            }
            x = x.max(right);
        }
    }
    gaps
}

/// The word [`clear_buffer`](crcbl_hal::CommandEncoder::clear_buffer) zeroes in
/// on the backends that fill `u32`s, and so the unit its size is rounded to.
const CLEAR_WORD_BYTES: u64 = 4;
