//! Buffers, images, image views and samplers.

use crcbl_hal::{
    BufferDesc,
    BufferHandle,
    BufferUsage,
    Features,
    Format,
    HalError,
    ImageDesc,
    ImageHandle,
    ImageType,
    ImageViewDesc,
    ImageViewHandle,
    MemoryLocation,
    SamplerDesc,
    SamplerHandle,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{
    NSRange,
    NSString,
    NSUInteger,
};
use objc2_metal::{
    MTLArgumentBuffersTier,
    MTLBuffer,
    MTLDevice,
    MTLResource,
    MTLSamplerDescriptor,
    MTLSamplerState,
    MTLTexture,
    MTLTextureDescriptor,
};

#[cfg(doc)]
use std::sync::Mutex;

use crate::conv;
use crate::handle::{
    local_handle,
    lookup,
    take_owned,
};

use super::{
    BufferEntry,
    DeviceInner,
    DeviceState,
    ImageEntry,
    MAX_SAMPLER_ANISOTROPY,
    MetalDevice,
    ResolvedBuffer,
    ResolvedImage,
    SamplerEntry,
    ViewEntry,
    resolve_count,
    to_ns,
    unsupported,
};

impl DeviceInner {
    /// The `MTLBuffer` a handle names, cloned so the lock can be released
    /// before the object is used.
    ///
    /// The clone is a retain, not a copy of the allocation, and it is what lets
    /// the command encoder resolve handles under the lock and then encode
    /// without holding it — which matters because encoding is the slow part and
    /// `&self` on this trait means the lock is shared with every other thread's
    /// resource creation.
    pub(crate) fn buffer_raw(
        &self,
        handle: BufferHandle,
    ) -> Result<Retained<ProtocolObject<dyn MTLBuffer>>, HalError> {
        Ok(self.buffer_raw_locked(&self.state(), handle)?.raw)
    }

    /// [`buffer_raw`](Self::buffer_raw) for a caller that already holds the
    /// lock, with the allocation's size and memory location beside the object.
    ///
    /// The `_locked` pair exists because [`Mutex`] is not reentrant: binding
    /// resolves a whole bind group's worth of handles under one guard, and
    /// calling the self-locking form from inside that would deadlock rather
    /// than block. The size and location come back too because binding
    /// bounds-checks a range against the size and refuses a host-visible buffer
    /// in a writable storage slot.
    pub(crate) fn buffer_raw_locked(
        &self,
        state: &DeviceState,
        handle: BufferHandle,
    ) -> Result<ResolvedBuffer, HalError> {
        let entry = lookup(&state.buffers, "buffer", handle, self)?;
        Ok(ResolvedBuffer {
            raw: entry.raw.clone(),
            size: entry.size,
            location: entry.location,
        })
    }

    /// The `MTLTexture` an image-view handle names. See
    /// [`buffer_raw_locked`](Self::buffer_raw_locked) for why the `_locked`
    /// pair exists.
    pub(crate) fn view_raw_locked(
        &self,
        state: &DeviceState,
        handle: ImageViewHandle,
    ) -> Result<Retained<ProtocolObject<dyn MTLTexture>>, HalError> {
        Ok(lookup(&state.views, "image view", handle, self)?
            .raw
            .clone())
    }

    /// The `MTLSamplerState` a handle names. See
    /// [`buffer_raw_locked`](Self::buffer_raw_locked).
    pub(crate) fn sampler_raw_locked(
        &self,
        state: &DeviceState,
        handle: SamplerHandle,
    ) -> Result<Retained<ProtocolObject<dyn MTLSamplerState>>, HalError> {
        Ok(lookup(&state.samplers, "sampler", handle, self)?
            .raw
            .clone())
    }

    /// The `MTLTexture` a handle names, with the two seam facts the object
    /// cannot answer. See [`ImageEntry`].
    pub(crate) fn image_raw(&self, handle: ImageHandle) -> Result<ResolvedImage, HalError> {
        let state = self.state();
        let entry = lookup(&state.images, "image", handle, self)?;
        Ok(ResolvedImage {
            raw: entry.raw.clone(),
            format: entry.format,
            image_type: entry.image_type,
        })
    }

    /// The `MTLTexture` an image-view handle names, and the format it
    /// reinterprets its image as.
    pub(crate) fn view_raw(
        &self,
        handle: ImageViewHandle,
    ) -> Result<(Retained<ProtocolObject<dyn MTLTexture>>, Format), HalError> {
        let state = self.state();
        let entry = lookup(&state.views, "image view", handle, self)?;
        Ok((entry.raw.clone(), entry.format))
    }
}

impl MetalDevice {
    pub(super) fn create_buffer_impl(
        &self,
        desc: &BufferDesc<'_>,
    ) -> Result<BufferHandle, HalError> {
        if desc.size == 0 {
            return Err(HalError::InvalidDescriptor(
                "BufferDesc::size must be non-zero".to_string(),
            ));
        }
        let ceiling = self.inner.caps.limits.max_storage_buffer_range;
        if desc.size > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "BufferDesc::size {} exceeds this device's maxBufferLength of {ceiling}",
                desc.size
            )));
        }
        // Metal has no buffer usage flags — every `MTLBuffer` can be bound
        // anywhere — with one exception the seam already models: taking a
        // buffer's GPU address is `MTLBuffer::gpuAddress`, a Metal 3 call, and
        // `BufferUsage::DEVICE_ADDRESS` is documented as requiring the feature
        // that reports it. Refusing here is what stops a Tier B caller getting
        // a buffer whose address it cannot take.
        if desc.usage.contains(BufferUsage::DEVICE_ADDRESS)
            && !self
                .inner
                .caps
                .features
                .contains(Features::BUFFER_DEVICE_ADDRESS)
        {
            return Err(HalError::InvalidDescriptor(
                "BufferUsage::DEVICE_ADDRESS needs Features::BUFFER_DEVICE_ADDRESS, which this \
                 device does not report"
                    .to_string(),
            ));
        }

        let Some(raw) = self
            .inner
            .raw
            .newBufferWithLength_options(to_ns(desc.size), conv::resource_options(desc.memory))
        else {
            // `newBufferWithLength:options:` returns nil when the allocation
            // fails, which is the one failure the seam has a name for here.
            return Err(HalError::OutOfDeviceMemory);
        };
        if let Some(label) = desc.label {
            raw.setLabel(Some(&NSString::from_str(label)));
        }
        let handle = self.state().buffers.insert(BufferEntry {
            owner: self.inner.id,
            raw,
            size: desc.size,
            location: desc.memory,
        });
        Ok(self.stamp(handle))
    }

    pub(super) fn destroy_buffer_impl(&self, buffer: BufferHandle) {
        let mut state = self.state();
        take_owned(&mut state.buffers, buffer, &*self.inner);
    }

    pub(super) fn create_image_impl(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        let limits = self.inner.caps.limits;
        let extent = desc.extent;
        if extent.width == 0 || extent.height == 0 || extent.depth_or_layers == 0 {
            return Err(HalError::InvalidDescriptor(format!(
                "ImageDesc::extent has a zero dimension: {extent:?}"
            )));
        }
        if desc.usage.is_empty() {
            return Err(HalError::InvalidDescriptor(
                "ImageDesc::usage is empty, so the image could never be used".to_string(),
            ));
        }
        if !desc.samples.is_power_of_two() || desc.samples > limits.max_sample_count {
            return Err(HalError::InvalidDescriptor(format!(
                "ImageDesc::samples is {} but this device supports powers of two up to {}",
                desc.samples, limits.max_sample_count
            )));
        }
        // Two rules `MTLTextureDescriptor` states in its own headers, checked
        // here because Metal enforces them by *raising* rather than by
        // returning nil — and an Objective-C exception crossing back into Rust
        // aborts the process, which is a far worse answer than an `Err` for
        // what is a caller's descriptor bug either way.
        if desc.samples > 1 && desc.mip_levels > 1 {
            return Err(HalError::InvalidDescriptor(format!(
                "a multisampled image has one mip level, not {}",
                desc.mip_levels
            )));
        }
        if matches!(desc.image_type, ImageType::D1) && extent.height != 1 {
            return Err(HalError::InvalidDescriptor(format!(
                "ImageType::D1 requires a height of 1, not {}",
                extent.height
            )));
        }
        let is_3d = matches!(desc.image_type, ImageType::D3);
        let ceiling = if is_3d {
            limits.max_image_3d
        } else {
            limits.max_image_2d
        };
        if extent.width > ceiling || extent.height > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "ImageDesc::extent {extent:?} exceeds this device's {ceiling}-texel limit"
            )));
        }
        if is_3d && extent.depth_or_layers > limits.max_image_3d {
            return Err(HalError::InvalidDescriptor(format!(
                "a volume's depth {} exceeds this device's {} limit",
                extent.depth_or_layers, limits.max_image_3d
            )));
        }
        if !is_3d && extent.depth_or_layers > limits.max_image_array_layers {
            return Err(HalError::InvalidDescriptor(format!(
                "{} array layers exceed this device's {} limit",
                extent.depth_or_layers, limits.max_image_array_layers
            )));
        }
        // Two format questions Metal answers per device rather than per API,
        // and both would otherwise raise rather than return nil.
        if desc.format == Format::D24UnormS8Uint
            && !self.inner.raw.isDepth24Stencil8PixelFormatSupported()
        {
            return Err(HalError::InvalidDescriptor(
                "Format::D24UnormS8Uint is not supported by this device — Apple silicon reports \
                 no; use Format::D32Float, which the seam already prefers"
                    .to_string(),
            ));
        }
        if desc.format.is_compressed()
            && !self
                .inner
                .caps
                .features
                .contains(Features::TEXTURE_COMPRESSION_BC)
        {
            return Err(HalError::InvalidDescriptor(format!(
                "{:?} needs Features::TEXTURE_COMPRESSION_BC, which this device does not report",
                desc.format
            )));
        }

        let mip_levels = desc.mip_levels.max(1);
        let layers = if is_3d { 1 } else { extent.depth_or_layers };
        let descriptor = MTLTextureDescriptor::new();
        descriptor.setTextureType(conv::texture_type(desc.image_type, layers, desc.samples));
        descriptor.setPixelFormat(conv::pixel_format(desc.format));
        descriptor.setUsage(conv::texture_usage(desc.usage));
        // An image is device-local — `MTLStorageMode::Private` — and
        // `ImageDesc` has no field that could say otherwise; see
        // `MemoryLocation`. Metal ignores a `Private` texture's cache mode, so
        // the mapping's neutral value is the one to hand it.
        descriptor.setStorageMode(conv::storage_mode(MemoryLocation::DeviceLocal));
        descriptor.setCpuCacheMode(conv::cpu_cache_mode(MemoryLocation::DeviceLocal));
        // SAFETY: `objc2` marks these setters unsafe because Metal does not
        // bounds-check them and raises on an out-of-range value. Every argument
        // below was checked against this device's `Limits` above — the extent
        // against the dimension ceilings, the layer count against
        // `max_image_array_layers`, the sample count against
        // `max_sample_count` — and `mip_levels` is clamped to at least one, so
        // none of them can be the value Metal objects to.
        unsafe {
            descriptor.setWidth(extent.width as NSUInteger);
            descriptor.setHeight(extent.height as NSUInteger);
            descriptor.setDepth(if is_3d {
                extent.depth_or_layers as NSUInteger
            } else {
                1
            });
            descriptor.setArrayLength(layers as NSUInteger);
            descriptor.setMipmapLevelCount(mip_levels as NSUInteger);
            descriptor.setSampleCount(desc.samples.max(1) as NSUInteger);
        }

        let Some(raw) = self.inner.raw.newTextureWithDescriptor(&descriptor) else {
            return Err(HalError::OutOfDeviceMemory);
        };
        if let Some(label) = desc.label {
            raw.setLabel(Some(&NSString::from_str(label)));
        }
        let handle = self.state().images.insert(ImageEntry {
            owner: self.inner.id,
            raw,
            format: desc.format,
            image_type: desc.image_type,
            // The offscreen ring is built through this call and flips the flag
            // afterwards, so the default here is what a caller's own image is.
            swapchain_owned: false,
        });
        Ok(self.stamp(handle))
    }

    pub(super) fn destroy_image_impl(&self, image: ImageHandle) {
        let mut state = self.state();
        if let Ok(local) = local_handle::<ImageEntry, _>("image", image, &*self.inner)
            && state
                .images
                .get(local)
                .is_some_and(|entry| entry.owner == self.inner.id && entry.swapchain_owned)
        {
            crcbl_core::log::warn!(
                "crcbl-mtl: destroy_image on a swapchain-owned image {image:?}; the swapchain owns \
                 its images and destroys them with itself, so this is ignored"
            );
            return;
        }
        take_owned(&mut state.images, image, &*self.inner);
    }

    pub(super) fn create_image_view_impl(
        &self,
        desc: &ImageViewDesc<'_>,
    ) -> Result<ImageViewHandle, HalError> {
        let mut state = self.state();
        let entry = lookup(&state.images, "image", desc.image, &*self.inner)?;
        // **No reinterpretation at all, not merely none involving depth.** This
        // guard used to fire only when a depth or stencil format was on one
        // side, because a colour texture was created with
        // `MTLTextureUsagePixelFormatView` and Metal really would cut the view
        // — the seam named the capability, so this backend paid for it. It does
        // not any more: `ImageViewDesc::format` must equal the image's, so
        // `conv::texture_usage` stopped asking for the flag and its cost in
        // lossless compression, and a colour reinterpretation would now do what
        // a depth one always did — raise, which is not an error a caller can
        // catch. `ImageViewDesc::format` is where the seam's rule and the cost
        // of offering the capability for real are written.
        if desc.format != entry.format {
            return Err(HalError::InvalidDescriptor(format!(
                "a view of a {:?} image cannot reinterpret it as {:?}: this backend creates \
                 textures without MTLTextureUsagePixelFormatView, so Metal would raise rather \
                 than fail",
                entry.format, desc.format
            )));
        }

        let texture = entry.raw.clone();
        // The texture's own type, not one derived from the descriptor a second
        // time: it is what Metal checks the requested view type against, and
        // `conv::view_texture_type` needs it to tell a multisampled 2D texture
        // from a single-sampled one, which `ImageViewType` cannot say.
        let source_type = texture.textureType();
        let Some(view_type) = conv::view_texture_type(desc.view_type, source_type) else {
            return Err(HalError::InvalidDescriptor(format!(
                "a {:?} view of a multisampled image is not a view Metal can make: the only \
                 texture types compatible with a multisampled texture are 2D multisample and 2D \
                 multisample array",
                desc.view_type
            )));
        };
        let levels = texture.mipmapLevelCount();
        let slices = texture.arrayLength();
        let range = desc.range;
        let base_mip = range.base_mip as NSUInteger;
        let base_layer = range.base_layer as NSUInteger;
        if base_mip >= levels || base_layer >= slices {
            return Err(HalError::InvalidDescriptor(format!(
                "view starts at mip {base_mip} layer {base_layer}, and the image has {levels} \
                 mips and {slices} layers"
            )));
        }
        let mip_count = resolve_count(range.mip_count, base_mip, levels);
        let layer_count = resolve_count(range.layer_count, base_layer, slices);
        if mip_count == 0 || layer_count == 0 {
            return Err(HalError::InvalidDescriptor(
                "an image view covering no mip levels or no layers is not a view".to_string(),
            ));
        }

        // **A view that reinterprets nothing is the texture itself**, the same
        // answer `Device::insert_drawable_rows` gives for a drawable and for
        // the same reason: Metal has no separate view object, so a view whose
        // format, type and ranges all match its texture would be a second
        // `MTLTexture` object describing exactly what the first one already
        // does. `wgpu-hal`'s Metal backend short-circuits the identical case
        // (`create_texture_view` in `wgpu-hal-30.0.0/src/metal/device.rs`),
        // noting that framebuffer-only textures cannot be aliased at all and
        // that it also works around Metal bugs with aliased array textures.
        let view = if desc.format == entry.format
            && view_type == source_type
            && base_mip == 0
            && mip_count == levels
            && base_layer == 0
            && layer_count == slices
        {
            texture
        } else {
            // SAFETY: `objc2` marks this unsafe because Metal does not
            // bounds-check the two ranges. Both were just clamped to the
            // texture's own `mipmapLevelCount` and `arrayLength`, read off the
            // texture above, and both bases were checked to be inside them.
            let view = unsafe {
                texture.newTextureViewWithPixelFormat_textureType_levels_slices(
                    conv::pixel_format(desc.format),
                    view_type,
                    NSRange::new(base_mip, mip_count),
                    NSRange::new(base_layer, layer_count),
                )
            };
            let Some(view) = view else {
                return Err(HalError::Backend(
                    "MTLTexture::newTextureViewWithPixelFormat:textureType:levels:slices: \
                     returned nil"
                        .to_string(),
                ));
            };
            // Only this branch labels. The other one holds the image's own
            // texture, and `setLabel:` on it would rename the *image* in every
            // capture and every Metal diagnostic — a view's debug name is not
            // worth overwriting its image's. Such a view shows up under the
            // image's label, which names the same object anyway.
            if let Some(label) = desc.label {
                view.setLabel(Some(&NSString::from_str(label)));
            }
            view
        };
        let handle = state.views.insert(ViewEntry {
            owner: self.inner.id,
            raw: view,
            format: desc.format,
            swapchain_owned: false,
        });
        Ok(self.stamp(handle))
    }

    pub(super) fn destroy_image_view_impl(&self, view: ImageViewHandle) {
        let mut state = self.state();
        if let Ok(local) = local_handle::<ViewEntry, _>("image view", view, &*self.inner)
            && state
                .views
                .get(local)
                .is_some_and(|entry| entry.owner == self.inner.id && entry.swapchain_owned)
        {
            crcbl_core::log::warn!(
                "crcbl-mtl: destroy_image_view on a swapchain-owned view {view:?}; the swapchain \
                 owns its views and reissues them on every reconfigure, so this is ignored"
            );
            return;
        }
        take_owned(&mut state.views, view, &*self.inner);
    }

    pub(super) fn create_sampler_impl(
        &self,
        desc: &SamplerDesc<'_>,
    ) -> Result<SamplerHandle, HalError> {
        let cap = self.inner.caps.limits.max_sampler_anisotropy;
        if desc.anisotropy < 1.0 {
            return Err(HalError::InvalidDescriptor(format!(
                "anisotropy {} is below 1.0, which is the value that disables it",
                desc.anisotropy
            )));
        }
        // Before the ceiling, which is 1.0 without the feature: a capability
        // refusal is the variant a caller matches on to take the fallback.
        if desc.anisotropy > 1.0
            && !self
                .inner
                .caps
                .features
                .contains(Features::SAMPLER_ANISOTROPY)
        {
            return Err(unsupported(
                "anisotropic sampling on a device without SAMPLER_ANISOTROPY",
            ));
        }
        if desc.anisotropy > cap {
            return Err(HalError::InvalidDescriptor(format!(
                "anisotropy {} exceeds max_sampler_anisotropy {cap}",
                desc.anisotropy
            )));
        }

        let descriptor = MTLSamplerDescriptor::new();
        descriptor.setMinFilter(conv::min_mag_filter(desc.min_filter));
        descriptor.setMagFilter(conv::min_mag_filter(desc.mag_filter));
        descriptor.setMipFilter(conv::mip_filter(desc.mip_filter));
        descriptor.setSAddressMode(conv::address_mode(desc.address_mode[0]));
        descriptor.setTAddressMode(conv::address_mode(desc.address_mode[1]));
        descriptor.setRAddressMode(conv::address_mode(desc.address_mode[2]));
        // Transparent black, which is what the seam's `ClampToBorder`
        // documents and what a shadow atlas needs; opaque black would put a
        // black frame around every clamped sample.
        descriptor.setBorderColor(objc2_metal::MTLSamplerBorderColor::TransparentBlack);
        descriptor.setLodMinClamp(desc.lod_min);
        descriptor.setLodMaxClamp(desc.lod_max);
        // Metal takes an integer here and rejects anything outside 1...16; the
        // seam's `f32` is a Vulkan-shaped spelling of the same knob. Truncating
        // rather than rounding keeps the promise a limit makes: never sample
        // with more taps than the caller asked for.
        let anisotropy = desc.anisotropy.min(MAX_SAMPLER_ANISOTROPY) as NSUInteger;
        descriptor.setMaxAnisotropy(anisotropy.max(1));
        if let Some(compare) = desc.compare {
            descriptor.setCompareFunction(conv::compare_function(compare));
        }
        // A sampler's argument-buffer support is fixed at creation and cannot
        // be retrofitted, so a sampler made now that could not be written into
        // an argument buffer is one that a change putting it in one would have
        // to re-create. `crcbl_mtl::binding` puts no sampler in an argument
        // buffer — a descriptor array of anything but buffers is refused there,
        // because a sampler is reached through an `MTLResourceID` rather than
        // an `MTLBuffer::gpuAddress` — so nothing needs this yet. It is asked
        // for anyway, keyed off the device's own tier query rather than off a
        // reported feature, so that whatever does put one there finds every
        // existing sampler already able to go.
        if self.inner.raw.argumentBuffersSupport() == MTLArgumentBuffersTier::Tier2 {
            descriptor.setSupportArgumentBuffers(true);
        }
        if let Some(label) = desc.label {
            descriptor.setLabel(Some(&NSString::from_str(label)));
        }

        let Some(raw) = self.inner.raw.newSamplerStateWithDescriptor(&descriptor) else {
            return Err(HalError::Backend(
                "MTLDevice::newSamplerStateWithDescriptor: returned nil".to_string(),
            ));
        };
        let handle = self.state().samplers.insert(SamplerEntry {
            owner: self.inner.id,
            raw,
        });
        Ok(self.stamp(handle))
    }

    pub(super) fn destroy_sampler_impl(&self, sampler: SamplerHandle) {
        let mut state = self.state();
        take_owned(&mut state.samplers, sampler, &*self.inner);
    }
}
