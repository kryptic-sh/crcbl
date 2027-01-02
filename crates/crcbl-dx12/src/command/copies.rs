//! Buffer and image copies and the buffer clear.

use core::mem::ManuallyDrop;

use crcbl_hal::{
    BackendKind,
    BufferCopy,
    BufferHandle,
    BufferImageCopy,
    Extent3d,
    Format,
    HalError,
    ImageAspect,
    ImageCopy,
    ImageSubresourceLayers,
    ImageType,
    Offset3d,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BOX,
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    D3D12_SUBRESOURCE_FOOTPRINT,
    D3D12_TEXTURE_COPY_LOCATION,
    D3D12_TEXTURE_COPY_LOCATION_0,
    D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
    D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
    D3D12_TEXTURE_DATA_PITCH_ALIGNMENT,
    D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT,
    ID3D12Resource,
};
use windows::core::Interface;

use crate::conv;
#[cfg(doc)]
use crate::device::DeviceInner;
use crate::device::{
    BufferRef,
    ImageRef,
    ZERO_SOURCE_BYTES,
};

use super::Dx12CommandEncoder;
#[cfg(doc)]
use super::Transitions;

/// One `CopyTextureRegion` a buffer↔image copy expands into.
///
/// A copy of several array layers is several calls, because a D3D12 texture
/// copy names exactly one subresource — which is also why the buffer offset is
/// per region rather than taken from the descriptor once.
///
/// The box is **not** stored, because the two directions need it in two
/// different coordinate spaces: copying out of an image, it names the region of
/// the image's subresource; copying into one, it names the region of the
/// *footprint*, which is where a `buffer_row_length` wider than the copy puts
/// the padding. Storing one box and using it for both is how a padded upload
/// writes the wrong texels.
#[derive(Clone, Copy, Debug)]
struct CopyRegion {
    /// Subresource index in the image: mip, array layer, and the plane the
    /// copy's aspect names.
    subresource: u32,
    /// Where in the buffer this layer's rows sit, and how they are laid out.
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    /// Where in the image's subresource the region sits, in texels.
    image_offset: (u32, u32, u32),
    /// The region's size, in texels.
    size: (u32, u32, u32),
}

/// The texture side of a copy: one subresource of one image.
fn texture_location(image: &ID3D12Resource, subresource: u32) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: ManuallyDrop::new(Some(image.clone())),
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            SubresourceIndex: subresource,
        },
    }
}

/// The buffer side of a copy: rows at a stride, at an offset.
fn buffer_location(
    buffer: &ID3D12Resource,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: ManuallyDrop::new(Some(buffer.clone())),
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: footprint,
        },
    }
}

/// Releases the reference a copy location borrowed.
///
/// The two constructors above clone into a `ManuallyDrop`, for the same reason
/// [`Transitions`] does; unlike a barrier batch there are exactly two of these
/// per call and they are released on the next line, so a type is more machinery
/// than the problem needs.
fn release_location(location: &mut D3D12_TEXTURE_COPY_LOCATION) {
    // SAFETY: `pResource` is the `ManuallyDrop<Option<ID3D12Resource>>` the
    // constructor above cloned into, and this is its matching release. The
    // location is not used again by any caller.
    unsafe { ManuallyDrop::drop(&mut location.pResource) };
}

/// The one buffer↔image copy D3D12 has no expression for, refused by name.
///
/// A *permanent* refusal and deliberately not the voice of unwritten work, for
/// the reason `crate::instance::create_surface` gives about the window-system
/// targets: no amount of work makes it arrive. No fully typed
/// single-plane DXGI format has 24-bit unorm elements, so nothing can describe
/// the buffer side of this copy — [`conv::copy_footprint_format`] carries the
/// enumeration, and `wgpu-hal` and WebGPU both withhold the same pair.
///
/// It names the format and the aspect because it is the *only* pair
/// [`conv::copy_footprint_format`] has no answer for; `conv`'s
/// `the_depth_plane_of_d24_unorm_s8_uint_is_the_only_copy_with_no_footprint`
/// is what holds that to being true rather than remembered.
pub(super) const NO_D24_DEPTH_FOOTPRINT: &str = "a buffer copy of the DEPTH plane of a D24UnormS8Uint image: DXGI has no fully typed \
     single-plane format with 24-bit unorm elements — the plane's own spellings, \
     R24_UNORM_X8_TYPELESS and R24G8_TYPELESS, are typeless — so there is no placed footprint to \
     lay the buffer's rows out with and this backend refuses the pair rather than reinterpreting \
     the plane's bits. Its STENCIL plane copies, and so does every plane of D16Unorm, D32Float \
     and D32FloatS8Uint";

/// Which plane of one image an aspect names, and how wide that plane's texel is.
///
/// One question rather than two: a plane a format does not have has no width,
/// and a width taken from a format that has two planes is the wrong one for
/// either. `None` when the format does not have that plane or the set names
/// more than one.
///
/// Depth and colour are both plane zero because a format has only one of them;
/// stencil is plane one, which is the mapping `wgpu-hal`'s dx12 backend makes in
/// `calc_subresource_for_copy`.
/// [`Format::texel_size`](crcbl_hal::Format::texel_size) is the arbiter of both
/// halves — and is **not** [`Format::block_size`](crcbl_hal::Format::block_size)
/// for a combined depth-stencil format, whose planes are narrower than the
/// element the format as a whole occupies — so the answer is the seam's, given
/// once for every backend rather than re-derived here.
fn plane_slice(format: Format, aspect: ImageAspect) -> Option<(u32, u32)> {
    let texel_size = format.texel_size(aspect)?;
    Some((u32::from(aspect.contains(ImageAspect::STENCIL)), texel_size))
}

/// One side of a copy: the region of one image it names, checked against that
/// image.
#[derive(Clone, Copy, Debug)]
struct ImageRegion {
    /// Plane slice the subresource's aspect names.
    plane: u32,
    /// Bytes one texel of **that plane** occupies in a copy's buffer. Not the
    /// format's element size where the two differ: the depth plane of a
    /// combined depth-stencil format is narrower than the format is.
    texel_size: u32,
    /// Mip level.
    mip: u32,
    /// First array layer, and how many. Always `0` and `1` for a volume.
    base_layer: u32,
    layers: u32,
    /// Where in the image's subresource the region starts, in texels.
    offset: (u32, u32, u32),
    /// The region's size in texels. The depth is a **volume's** slice count and
    /// `1` for everything else, because an array's layers are subresources of
    /// their own rather than a third dimension of one.
    size: (u32, u32, u32),
}

/// Checks one image's side of a copy and resolves it into texel coordinates.
///
/// Shared by [`plan_copy`] and [`plan_image_copy`], because "does this
/// subresource, offset and extent name a region of this image" is one question
/// however many images the copy has — and two copies of the answer are two
/// copies that drift. `what` names the side for the error message, so an
/// image-to-image copy says which of its two images was wrong.
fn plan_region(
    image: &ImageRef,
    subresource: ImageSubresourceLayers,
    offset: Offset3d,
    extent: Extent3d,
    what: &str,
) -> Result<ImageRegion, HalError> {
    let format = image.format;
    let Some((plane, texel_size)) = plane_slice(format, subresource.aspect) else {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} of a {format:?} image names {:?}; a copy names exactly one plane, and this \
             format has {:?}",
            subresource.aspect,
            ImageAspect::of(format)
        )));
    };
    let mip = subresource.mip;
    if mip >= image.mip_levels {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} names mip {mip} of an image with {} mips",
            image.mip_levels
        )));
    }
    let (base_layer, layers) = check_region_layers(image, subresource, what)?;
    let RegionBounds { origin, extent } = check_region_bounds(image, offset, extent, mip, what)?;
    Ok(ImageRegion {
        plane,
        texel_size,
        mip,
        base_layer,
        layers,
        offset: origin,
        size: extent,
    })
}

/// Checks the subresource's array-layer range against `image`.
fn check_region_layers(
    image: &ImageRef,
    subresource: ImageSubresourceLayers,
    what: &str,
) -> Result<(u32, u32), HalError> {
    let is_3d = matches!(image.image_type, ImageType::D3);
    let base_layer = subresource.base_layer;
    let layers = subresource.layer_count;
    if layers == 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} covers no array layers, which moves nothing"
        )));
    }
    if is_3d && (base_layer != 0 || layers != 1) {
        return Err(HalError::InvalidDescriptor(format!(
            "a volume has one array layer, and {what} names {layers} from {base_layer}: a \
             volume's slices are its depth, which belongs in the copy's extent"
        )));
    }
    if !is_3d {
        let end = base_layer.checked_add(layers).ok_or_else(|| {
            HalError::InvalidDescriptor(format!("{what}'s array range overflows"))
        })?;
        if end > image.slices {
            return Err(HalError::InvalidDescriptor(format!(
                "{what} names layers {base_layer}..{end} of a {}-layer image",
                image.slices
            )));
        }
    }
    Ok((base_layer, layers))
}

/// Validated texel origin and extent of a copy region.
struct RegionBounds {
    origin: (u32, u32, u32),
    extent: (u32, u32, u32),
}

/// Checks the copy's offset, extent, mip bounds, and block alignment.
fn check_region_bounds(
    image: &ImageRef,
    offset: Offset3d,
    extent: Extent3d,
    mip: u32,
    what: &str,
) -> Result<RegionBounds, HalError> {
    let format = image.format;
    let is_3d = matches!(image.image_type, ImageType::D3);
    let (mip_width, mip_height, mip_depth) = image.mip_extent(mip);

    if offset.x < 0 || offset.y < 0 || offset.z < 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "{what}'s image offset {offset:?} is negative; D3D12's copy box is unsigned"
        )));
    }
    let (offset_x, offset_y, offset_z) = (offset.x as u32, offset.y as u32, offset.z as u32);
    let depth = if is_3d { extent.depth_or_layers } else { 1 };
    if !is_3d && extent.depth_or_layers != 1 {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} of a {:?} image has an extent depth of {}; layers belong in \
             ImageSubresourceLayers::layer_count",
            image.image_type, extent.depth_or_layers
        )));
    }
    if extent.width == 0 || extent.height == 0 || depth == 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} of {extent:?} texels moves nothing"
        )));
    }
    let fits =
        |start: u32, size: u32, limit: u32| start.checked_add(size).is_some_and(|end| end <= limit);
    if !fits(offset_x, extent.width, mip_width)
        || !fits(offset_y, extent.height, mip_height)
        || !fits(offset_z, depth, mip_depth)
    {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} of {extent:?} at {offset:?} runs past mip {mip}, which is \
             {mip_width}x{mip_height}x{mip_depth}"
        )));
    }

    // A block is one texel for an uncompressed format, which is what makes this
    // one calculation rather than two.
    let (block_width, block_height) = format.block_extent();
    if offset_x % block_width != 0 || offset_y % block_height != 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} of a {format:?} image starts at {offset:?}, which is not on a \
             {block_width}x{block_height} block boundary"
        )));
    }
    // A compressed region ends on a block boundary too — unless it ends at the
    // edge of the mip, which is the case a mip narrower than one block exists
    // for and the one D3D12 carves out. Nothing here is exercised by an
    // uncompressed format, whose block is one texel.
    let ends_on_a_block = |offset: u32, size: u32, block: u32, mip: u32| {
        (offset + size).is_multiple_of(block) || offset + size == mip
    };
    if !ends_on_a_block(offset_x, extent.width, block_width, mip_width)
        || !ends_on_a_block(offset_y, extent.height, block_height, mip_height)
    {
        return Err(HalError::InvalidDescriptor(format!(
            "{what} of a {format:?} image ends {extent:?} from {offset:?}, which is neither on a \
             {block_width}x{block_height} block boundary nor at the edge of mip {mip}"
        )));
    }
    Ok(RegionBounds {
        origin: (offset_x, offset_y, offset_z),
        extent: (extent.width, extent.height, depth),
    })
}

/// Validated row dimensions, pitch, and per-layer byte size of a buffer copy.
#[derive(Clone, Copy, Debug)]
struct BufferLayout {
    row_texels: u32,
    column_texels: u32,
    row_pitch: u32,
    slice_bytes: u64,
}

/// Computes and validates the buffer row pitch and per-layer size of a copy.
fn plan_buffer_layout(
    format: Format,
    texel_size: u32,
    copy: &BufferImageCopy,
    depth: u32,
) -> Result<BufferLayout, HalError> {
    let (block_width, block_height) = format.block_extent();
    let extent = copy.image_extent;
    // Zero means tightly packed, which is the copy's own extent.
    let row_texels = if copy.buffer_row_length == 0 {
        extent.width
    } else {
        copy.buffer_row_length
    };
    let column_texels = if copy.buffer_image_height == 0 {
        extent.height
    } else {
        copy.buffer_image_height
    };
    if row_texels < extent.width || column_texels < extent.height {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy's buffer layout is {row_texels}x{column_texels} texels, smaller than the \
             {}x{} region it must hold",
            extent.width, extent.height
        )));
    }
    let row_pitch = row_texels
        .div_ceil(block_width)
        .checked_mul(texel_size)
        .ok_or_else(|| HalError::InvalidDescriptor("a copy's row pitch overflows".to_string()))?;
    if row_pitch % D3D12_TEXTURE_DATA_PITCH_ALIGNMENT != 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy's row pitch is {row_pitch} bytes, and D3D12 requires a multiple of \
             {D3D12_TEXTURE_DATA_PITCH_ALIGNMENT}: set BufferImageCopy::buffer_row_length to a \
             width whose rows are that wide"
        )));
    }
    let rows = column_texels.div_ceil(block_height);
    let slice_bytes = u64::from(row_pitch)
        .checked_mul(u64::from(rows))
        .and_then(|bytes| bytes.checked_mul(u64::from(depth)))
        .ok_or_else(|| {
            HalError::InvalidDescriptor("a copy's per-layer size overflows".to_string())
        })?;
    Ok(BufferLayout {
        row_texels,
        column_texels,
        row_pitch,
        slice_bytes,
    })
}

/// Turns a seam buffer↔image copy into the `CopyTextureRegion` calls it is.
///
/// # What D3D12 requires that the seam does not say
///
/// A placed footprint's row pitch must be a multiple of
/// [`D3D12_TEXTURE_DATA_PITCH_ALIGNMENT`] and its offset a multiple of
/// [`D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT`]. Neither is expressible in
/// [`BufferImageCopy`], and both are refused by name rather than rounded:
/// rounding the pitch would move every row of the caller's data.
///
/// A footprint also needs a **format**, and the image's own is not always one a
/// footprint can take: a sampled depth image is stored typeless and a
/// depth-stencil format describes two planes at once, where a footprint
/// describes rows of one plane's texels. That is
/// [`conv::copy_footprint_format`]'s fourth column, and the pitch is sized from
/// the plane's own texel — [`ImageRegion::texel_size`], which for a combined
/// depth-stencil format is narrower than the format's element — rather than
/// from the format as a whole.
///
/// Pure, and separate from the encoder, so the arithmetic is readable on its
/// own — it is the part of a copy that is wrong *silently*, producing an image
/// that is sheared rather than absent.
fn plan_copy(
    image: &ImageRef,
    buffer: &BufferRef,
    copy: &BufferImageCopy,
) -> Result<Vec<CopyRegion>, HalError> {
    let format = image.format;
    let region = plan_region(
        image,
        copy.image_subresource,
        copy.image_offset,
        copy.image_extent,
        "a copy",
    )?;
    let ImageRegion {
        plane,
        texel_size,
        mip,
        base_layer,
        layers,
        offset: (offset_x, offset_y, offset_z),
        size: (_, _, depth),
    } = region;
    // `plan_region` has established the aspect names exactly one plane this
    // format has, so the only pair left without a footprint is the one
    // `NO_D24_DEPTH_FOOTPRINT` names. `Unsupported`, not `InvalidDescriptor`:
    // no field of `BufferImageCopy` makes this copy legal, so the variant a
    // caller matches on to pick a fallback is the one that has to arrive.
    let Some(footprint_format) = conv::copy_footprint_format(format, copy.image_subresource.aspect)
    else {
        return Err(HalError::Unsupported {
            backend: BackendKind::Dx12,
            what: NO_D24_DEPTH_FOOTPRINT,
        });
    };
    let extent = copy.image_extent;
    let layout = plan_buffer_layout(format, texel_size, copy, depth)?;

    let mut regions = Vec::with_capacity(layers as usize);
    for layer in 0..layers {
        let buffer_offset = layout
            .slice_bytes
            .checked_mul(u64::from(layer))
            .and_then(|skip| copy.buffer_offset.checked_add(skip))
            .ok_or_else(|| {
                HalError::InvalidDescriptor("a copy's buffer offset overflows".to_string())
            })?;
        if buffer_offset % u64::from(D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT) != 0 {
            return Err(HalError::InvalidDescriptor(format!(
                "a copy places layer {layer} at buffer offset {buffer_offset}, and D3D12 requires \
                 a multiple of {D3D12_TEXTURE_DATA_PLACEMENT_ALIGNMENT}"
            )));
        }
        let end = buffer_offset
            .checked_add(layout.slice_bytes)
            .ok_or_else(|| {
                HalError::InvalidDescriptor("a copy's buffer range overflows".to_string())
            })?;
        if end > buffer.size {
            return Err(HalError::InvalidDescriptor(format!(
                "a copy needs bytes {buffer_offset}..{end} of a {}-byte buffer",
                buffer.size
            )));
        }
        regions.push(CopyRegion {
            // The plane the subresource's aspect names — zero for a colour
            // format and for a depth one, one for a stencil plane.
            subresource: image.subresource_in_plane(mip, base_layer + layer, plane),
            footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
                Offset: buffer_offset,
                Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                    // The plane's own spelling, never a view's: a copy moves
                    // bytes and a reinterpretation would move them wrongly. For
                    // a colour format that is the image's format itself.
                    Format: footprint_format,
                    Width: layout.row_texels,
                    Height: layout.column_texels,
                    Depth: depth,
                    RowPitch: layout.row_pitch,
                },
            },
            image_offset: (offset_x, offset_y, offset_z),
            size: (extent.width, extent.height, depth),
        });
    }
    Ok(regions)
}

/// The `CopyTextureRegion` calls one seam image-to-image copy expands into.
///
/// Both sides are `D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX` locations, so the
/// only thing that varies across an array range is the pair of indices — the box
/// and the destination origin are the same for every layer, which is why they
/// are held once here rather than repeated per region the way [`CopyRegion`]'s
/// footprint has to be.
#[derive(Debug)]
struct ImageCopyPlan {
    /// Source and destination subresource index, one pair per array layer.
    subresources: Vec<(u32, u32)>,
    /// The region of the source subresource, in that subresource's texels.
    source_box: D3D12_BOX,
    /// Where in the destination subresource it lands, in texels.
    destination_origin: (u32, u32, u32),
}

/// Turns a seam image-to-image copy into the `CopyTextureRegion` calls it is.
///
/// # What D3D12 requires that the seam does not say
///
/// `CopyTextureRegion` between two textures moves bytes between two
/// subresources, so the two resources must be **copy-compatible**: the same
/// DXGI format, or two spellings within one typeless group. Nothing in
/// [`ImageCopy`] carries a format at all, so this holds the two images to the
/// same seam [`Format`], which is the only compatibility this backend can vouch
/// for — a colour image is created with its own fully typed format (see
/// `Dx12Device::create_image_view` for why), so two different seam formats are
/// two different DXGI formats here even where D3D12 would have accepted the
/// pair. Refused by name rather than reinterpreted: a copy between formats of
/// the same size that D3D12 *did* accept would move the caller's texels and
/// change what they mean.
///
/// Sample count is the same kind of rule. A copy between resources of differing
/// sample counts is `ResolveSubresource`, a different call and a different
/// capability — [`MsaaResolveAttachment`](crcbl_hal::Capability::MsaaResolveAttachment),
/// which a render pass's resolve view records and [`crate::resolve`] plans — so
/// a mismatch here is refused rather than resolved.
///
/// # The same resource on both sides
///
/// D3D12 leaves a copy whose source and destination name one subresource
/// undefined, and this refuses every such pair: the aspects and formats match by
/// the checks above, so an overlap is exactly a shared subresource index. That
/// is `wgpu-core`'s rule in `validate_copy_within_same_texture` — different mip,
/// different layer range or different aspect is fine, and the same one is not —
/// arrived at from the same restriction.
fn plan_image_copy(
    src: &ImageRef,
    dst: &ImageRef,
    copy: &ImageCopy,
) -> Result<ImageCopyPlan, HalError> {
    if src.format != dst.format {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy moves a {:?} image into a {:?} one; D3D12 copies between two resources of the \
             same format, and this backend stores every image with its own",
            src.format, dst.format
        )));
    }
    if src.image_type != dst.image_type {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy moves a {:?} image into a {:?} one; a volume's slices are a copy box and an \
             array's layers are subresources, so the two are not the same region",
            src.image_type, dst.image_type
        )));
    }
    if src.samples != dst.samples {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy moves a {}-sample image into a {}-sample one; that is ResolveSubresource, \
             which this backend does not record",
            src.samples, dst.samples
        )));
    }
    let source = plan_region(
        src,
        copy.src_subresource,
        copy.src_offset,
        copy.extent,
        "a copy's source",
    )?;
    let destination = plan_region(
        dst,
        copy.dst_subresource,
        copy.dst_offset,
        copy.extent,
        "a copy's destination",
    )?;
    if source.plane != destination.plane {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy reads {:?} and writes {:?}; the two planes of a depth-stencil format hold \
             different elements, and D3D12 copies a plane into the same plane",
            copy.src_subresource.aspect, copy.dst_subresource.aspect
        )));
    }
    if source.layers != destination.layers {
        return Err(HalError::InvalidDescriptor(format!(
            "a copy reads {} array layers and writes {}; each layer is a subresource of its own \
             and needs one on the other side",
            source.layers, destination.layers
        )));
    }
    let same_resource = src.raw.as_raw() == dst.raw.as_raw();
    let mut subresources = Vec::with_capacity(source.layers as usize);
    for layer in 0..source.layers {
        let from = src.subresource_in_plane(source.mip, source.base_layer + layer, source.plane);
        let to = dst.subresource_in_plane(
            destination.mip,
            destination.base_layer + layer,
            destination.plane,
        );
        if same_resource && from == to {
            return Err(HalError::InvalidDescriptor(format!(
                "a copy reads and writes subresource {from} of one image; D3D12 leaves a copy \
                 whose two sides are the same subresource undefined"
            )));
        }
        subresources.push((from, to));
    }
    let (left, top, front) = source.offset;
    let (width, height, depth) = source.size;
    Ok(ImageCopyPlan {
        subresources,
        // Always the *source's* region in the source's own coordinates, which is
        // what `CopyTextureRegion` takes; the destination contributes only an
        // origin. Every addition here is inside the mip `plan_region` bounded
        // the region against.
        source_box: D3D12_BOX {
            left,
            top,
            front,
            right: left + width,
            bottom: top + height,
            back: front + depth,
        },
        destination_origin: destination.offset,
    })
}

impl Dx12CommandEncoder {
    pub(super) fn copy_buffer_to_buffer_impl(&mut self, copy: &BufferCopy) {
        if self.list().is_none() || !self.outside_a_pass("a buffer copy") {
            return;
        }
        let Some(src) = self.buffer(copy.src) else {
            return;
        };
        let Some(dst) = self.buffer(copy.dst) else {
            return;
        };
        if copy.size == 0 {
            return;
        }
        if src.raw.as_raw() == dst.raw.as_raw() {
            self.fail(HalError::InvalidDescriptor(
                "a buffer copy whose source and destination are the same resource is not a D3D12 \
                 copy; CopyBufferRegion requires two resources"
                    .to_string(),
            ));
            return;
        }
        let ends = |offset: u64, size: u64| offset.checked_add(size);
        let (Some(src_end), Some(dst_end)) = (
            ends(copy.src_offset, copy.size),
            ends(copy.dst_offset, copy.size),
        ) else {
            self.fail(HalError::InvalidDescriptor(
                "a buffer copy's range overflows".to_string(),
            ));
            return;
        };
        if src_end > src.size || dst_end > dst.size {
            self.fail(HalError::InvalidDescriptor(format!(
                "a copy of {} bytes reads {}..{src_end} of a {}-byte buffer and writes \
                 {}..{dst_end} of a {}-byte one",
                copy.size, copy.src_offset, src.size, copy.dst_offset, dst.size
            )));
            return;
        }
        let Some(list) = self.list() else { return };
        // SAFETY: both resources are live buffers this device created, held by
        // `self.retained` for the encoder's lifetime and by the retire queue for
        // the submission's. Every byte of both ranges was bounds-checked above.
        unsafe {
            list.CopyBufferRegion(
                &dst.raw,
                copy.dst_offset,
                &src.raw,
                copy.src_offset,
                copy.size,
            );
        }
    }

    pub(super) fn copy_buffer_to_image_impl(&mut self, copy: &BufferImageCopy) {
        self.record_texture_copy(copy, true);
    }

    pub(super) fn copy_image_to_buffer_impl(&mut self, copy: &BufferImageCopy) {
        self.record_texture_copy(copy, false);
    }

    /// Image-to-image copy: one `CopyTextureRegion` per array layer, both sides
    /// a subresource index.
    ///
    /// A copy of several layers is several calls for the reason a buffer↔image
    /// copy of several layers is — a D3D12 texture copy names exactly one
    /// subresource — and [`plan_image_copy`] is where every check that decides
    /// whether the call is legal lives.
    pub(super) fn copy_image_to_image_impl(&mut self, copy: &ImageCopy) {
        if self.list().is_none() || !self.outside_a_pass("an image-to-image copy") {
            return;
        }
        let Some(src) = self.image(copy.src) else {
            return;
        };
        let Some(dst) = self.image(copy.dst) else {
            return;
        };
        let plan = match plan_image_copy(&src, &dst, copy) {
            Ok(plan) => plan,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(list) = self.list() else { return };
        let (x, y, z) = plan.destination_origin;
        for (from, to) in plan.subresources {
            let mut source = texture_location(&src.raw, from);
            let mut destination = texture_location(&dst.raw, to);
            // SAFETY: both locations are live, fully initialised structs holding
            // references to resources this encoder retains, borrowed for the
            // duration of the call, and `plan.source_box` is a live local.
            // `plan_image_copy` bounds-checked each side's region against that
            // image's mip extent, held the two formats and sample counts to each
            // other, and refused a pair that names one subresource twice.
            unsafe {
                list.CopyTextureRegion(
                    core::ptr::from_ref(&destination),
                    x,
                    y,
                    z,
                    core::ptr::from_ref(&source),
                    Some(core::ptr::from_ref(&plan.source_box)),
                );
            }
            release_location(&mut source);
            release_location(&mut destination);
        }
    }

    /// Zeroes a buffer range, as a copy out of the device's zeroed resource.
    ///
    /// D3D12 has no `vkCmdFillBuffer`. Its valued fill is
    /// `ClearUnorderedAccessViewUint`, which needs a shader-visible UAV of the
    /// destination — either `ALLOW_UNORDERED_ACCESS` on every device-local
    /// buffer this backend allocates, or a clear that works only on `STORAGE`
    /// ones — and the seam's verb writes zero, which needs no view at all. So
    /// the clear is a `CopyBufferRegion` out of [`DeviceInner::zero`] in a loop
    /// of [`ZERO_SOURCE_BYTES`] chunks, which is what `wgpu-hal`'s dx12 backend
    /// does for `clear_buffer`. Zero is what
    /// `crcbl_hal::Capability::BufferFillZero` says the call is *for*: an
    /// indirect count buffer at the top of a frame.
    ///
    /// **`crcbl-render` still zeroes its draw-generation counters with a clear
    /// dispatch, and this does not change that.** A clear is legal only outside
    /// a pass while a render-graph frame is passes end to end, and that holds
    /// on every backend, where a dispatch runs anywhere that can dispatch.
    ///
    /// # The refusal
    ///
    /// A range that is not a whole number of `u32`s, or that runs past the end
    /// of the buffer, is the caller's arithmetic and is
    /// [`HalError::InvalidDescriptor`] naming it — the same answers `crcbl-vk`
    /// and `crcbl-mtl` give for the same two mistakes.
    pub(super) fn clear_buffer_impl(&mut self, buffer: BufferHandle, offset: u64, size: u64) {
        if self.list().is_none() || !self.outside_a_pass("a buffer clear") {
            return;
        }
        // **The refusal that used to open this function is gone with the seam's
        // `value`.** D3D12's valued fill is `ClearUnorderedAccessViewUint`,
        // which needs a shader-visible UAV of the destination — so this backend
        // refused every non-zero value, and those two `Declined` rows were the
        // last ones `DivergenceKind::Declined` had. A clear writes zero, which
        // the copy below has always been able to do.
        //
        // The seam's clear writes `u32`s, so a range that is not a whole number
        // of them describes no fill at all. `crcbl-vk` refuses the same pair
        // because `vkCmdFillBuffer` requires it, and the copies underneath this
        // one would happily write a partial word.
        if !offset.is_multiple_of(4) || !size.is_multiple_of(4) {
            self.fail(HalError::InvalidDescriptor(format!(
                "clear_buffer offset {offset} and size {size} must both be multiples of 4"
            )));
            return;
        }
        let Some(target) = self.buffer(buffer) else {
            return;
        };
        if size == 0 {
            return;
        }
        if offset.checked_add(size).is_none_or(|end| end > target.size) {
            self.fail(HalError::InvalidDescriptor(format!(
                "clear_buffer range {offset}..{} exceeds the buffer's {} bytes",
                offset.saturating_add(size),
                target.size
            )));
            return;
        }
        // Retained like every resource a recorded command names, for the reason
        // the encoder's module docs give: a D3D12 command list holds no reference of its
        // own. The device's reference would outlive the submission anyway —
        // `DeviceInner::drop` waits for the queue first — so this is the crate's
        // one invariant kept literally rather than a second guarantee.
        let zero = self.device.zero.clone();
        self.retain(&zero);
        let Some(list) = self.list() else { return };
        let mut written = 0;
        while written < size {
            let chunk = ZERO_SOURCE_BYTES.min(size - written);
            // SAFETY: `list` is live and recording. `target.raw` is a live
            // buffer this device created, held by `self.retained` for the
            // encoder's lifetime and by the retire queue for the submission's,
            // and `zero` is the device's own zeroed resource retained the same
            // way. Both are buffers, which D3D12 promotes out of `COMMON` into
            // the copy states implicitly, so neither needs a barrier this
            // encoder would have to invent. The destination range was
            // bounds-checked above and every chunk lies inside it; the source
            // range is `0..chunk`, and `chunk` is capped at the source's own
            // length.
            unsafe {
                list.CopyBufferRegion(&target.raw, offset + written, &zero, 0, chunk);
            }
            written += chunk;
        }
    }

    /// The body of both buffer↔image copies, which differ only in which side is
    /// the placed footprint.
    fn record_texture_copy(&mut self, copy: &BufferImageCopy, buffer_is_source: bool) {
        let what = if buffer_is_source {
            "a buffer-to-image copy"
        } else {
            "an image-to-buffer copy"
        };
        if self.list().is_none() || !self.outside_a_pass(what) {
            return;
        }
        let Some(buffer) = self.buffer(copy.buffer) else {
            return;
        };
        let Some(image) = self.image(copy.image) else {
            return;
        };
        let regions = match plan_copy(&image, &buffer, copy) {
            Ok(regions) => regions,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(list) = self.list() else { return };
        for region in regions {
            let (offset_x, offset_y, offset_z) = region.image_offset;
            let (width, height, depth) = region.size;
            // The box is always the *source's* region, in the source's own
            // coordinates: texels of the image's subresource when the image is
            // the source, and texels of the footprint — which starts at its own
            // origin, because the buffer offset is inside the footprint — when
            // the buffer is. The destination origin is the other side's.
            let (source_box, (x, y, z)) = if buffer_is_source {
                (
                    D3D12_BOX {
                        left: 0,
                        top: 0,
                        front: 0,
                        right: width,
                        bottom: height,
                        back: depth,
                    },
                    (offset_x, offset_y, offset_z),
                )
            } else {
                (
                    D3D12_BOX {
                        left: offset_x,
                        top: offset_y,
                        front: offset_z,
                        right: offset_x + width,
                        bottom: offset_y + height,
                        back: offset_z + depth,
                    },
                    (0, 0, 0),
                )
            };
            let mut texture = texture_location(&image.raw, region.subresource);
            let mut placed = buffer_location(&buffer.raw, region.footprint);
            let (dst, src) = if buffer_is_source {
                (core::ptr::from_ref(&texture), core::ptr::from_ref(&placed))
            } else {
                (core::ptr::from_ref(&placed), core::ptr::from_ref(&texture))
            };
            // SAFETY: both locations are live, fully initialised structs holding
            // references to resources this encoder retains, borrowed for the
            // duration of the call, and `source_box` is a live local. `plan_copy`
            // bounds-checked the region against the image's mip extent and the
            // footprint against the buffer's size, and checked D3D12's pitch and
            // placement alignments; the footprint-space box is inside the
            // footprint because the layout was checked to be at least the
            // region's size.
            unsafe {
                list.CopyTextureRegion(dst, x, y, z, src, Some(core::ptr::from_ref(&source_box)));
            }
            release_location(&mut texture);
            release_location(&mut placed);
        }
    }
}
