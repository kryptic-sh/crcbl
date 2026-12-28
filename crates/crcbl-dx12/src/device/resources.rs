//! Buffers, images, image views and samplers.

use crcbl_hal::{
    BufferDesc,
    BufferHandle,
    HalError,
    ImageDesc,
    ImageHandle,
    ImageViewDesc,
    ImageViewHandle,
    SamplerDesc,
    SamplerHandle,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMPARISON_FUNC_ALWAYS,
    D3D12_HEAP_FLAG_NONE,
    D3D12_HEAP_TYPE,
    D3D12_HEAP_TYPE_DEFAULT,
    D3D12_HEAP_TYPE_GPU_UPLOAD,
    D3D12_HEAP_TYPE_UPLOAD,
    D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_SAMPLER_DESC,
    D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
    D3D12_TEXTURE_LAYOUT_UNKNOWN,
    ID3D12Device,
    ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};

use super::refs::{
    mip_extent,
    subresource_index,
};
use super::{
    BufferEntry,
    DeviceState,
    Dx12Device,
    ImageEntry,
    SamplerEntry,
    ViewDescriptors,
    ViewEntry,
    creation_error,
    heap_properties,
    label_object,
    resolve_count,
};
use crate::descriptor::{
    Kind,
    Slot,
};
use crate::view::Subresource;
use crate::{
    buffer,
    conv,
    grant,
    handle,
    resolve,
    validate,
};

impl ViewDescriptors {
    /// Every slot, so freeing cannot miss one the way a chain of `if let`s can.
    fn slots(&self) -> impl Iterator<Item = Slot> {
        [
            self.shader_resource,
            self.unordered_access,
            self.render_target,
            self.depth_stencil,
            self.depth_stencil_read_only,
        ]
        .into_iter()
        .flatten()
    }
}

/// Reserves every descriptor slot an image view needs, freeing all of them if
/// any heap refuses to grow.
///
/// Kept under the caller's single `DeviceState` lock so the slots are reserved
/// atomically with the image lookup and view insertion.
fn allocate_view_descriptors(
    device: &ID3D12Device,
    state: &mut DeviceState,
    built: &validate::BuiltViews,
) -> Result<ViewDescriptors, HalError> {
    // Every slot is taken before any descriptor is written, so a heap that
    // will not grow leaves nothing half-created — and the ones already taken
    // go back rather than leaking.
    let mut descriptors = ViewDescriptors::default();
    let mut failure = None;
    for (wanted, kind, out) in [
        (
            built.shader_resource.is_some(),
            Kind::ShaderResource,
            &mut descriptors.shader_resource,
        ),
        (
            built.unordered_access.is_some(),
            Kind::ShaderResource,
            &mut descriptors.unordered_access,
        ),
        (
            built.render_target.is_some(),
            Kind::RenderTarget,
            &mut descriptors.render_target,
        ),
        (
            built.depth_stencil.is_some(),
            Kind::DepthStencil,
            &mut descriptors.depth_stencil,
        ),
        (
            built.depth_stencil_read_only.is_some(),
            Kind::DepthStencil,
            &mut descriptors.depth_stencil_read_only,
        ),
    ] {
        if !wanted || failure.is_some() {
            continue;
        }
        match state.descriptors.allocate(device, kind) {
            Ok(slot) => *out = Some(slot),
            Err(error) => failure = Some(error),
        }
    }
    if let Some(error) = failure {
        for slot in descriptors.slots() {
            state.descriptors.free(slot);
        }
        return Err(error);
    }
    Ok(descriptors)
}

/// Writes the built descriptors into `descriptors`'s CPU-visible slots.
///
/// Writing a descriptor cannot fail and cannot report: every one of these
/// D3D12 calls returns `void`, which is why the whole descriptor was validated
/// in `validate::build_views` before any slot was taken.
fn write_view_descriptors(
    device: &ID3D12Device,
    state: &mut DeviceState,
    image: &ID3D12Resource,
    built: validate::BuiltViews,
    descriptors: &ViewDescriptors,
) {
    if let (Some(view_desc), Some(slot)) = (built.shader_resource, descriptors.shader_resource) {
        let at = state.descriptors.cpu_handle(slot);
        // SAFETY: `image` is a live resource this device created, `view_desc`
        // is a fully initialised descriptor borrowed for the call, and `at`
        // is a descriptor this device just allocated out of a
        // `CBV_SRV_UAV` heap — which is the heap type
        // `CreateShaderResourceView` writes into.
        unsafe {
            device.CreateShaderResourceView(image, Some(&view_desc), at);
        }
    }
    if let (Some(view_desc), Some(slot)) = (built.unordered_access, descriptors.unordered_access) {
        let at = state.descriptors.cpu_handle(slot);
        // SAFETY: as above. The counter resource is `None`, which is the
        // only legal value for a texture UAV — append/consume counters are
        // a buffer feature.
        unsafe {
            device.CreateUnorderedAccessView(image, None, Some(&view_desc), at);
        }
    }
    if let (Some(view_desc), Some(slot)) = (built.render_target, descriptors.render_target) {
        let at = state.descriptors.cpu_handle(slot);
        // SAFETY: as above, into an `RTV` heap.
        unsafe {
            device.CreateRenderTargetView(image, Some(&view_desc), at);
        }
    }
    for (view_desc, slot) in [
        (built.depth_stencil, descriptors.depth_stencil),
        (
            built.depth_stencil_read_only,
            descriptors.depth_stencil_read_only,
        ),
    ] {
        let (Some(view_desc), Some(slot)) = (view_desc, slot) else {
            continue;
        };
        let at = state.descriptors.cpu_handle(slot);
        // SAFETY: as above, into a `DSV` heap.
        unsafe {
            device.CreateDepthStencilView(image, Some(&view_desc), at);
        }
    }
}

impl Dx12Device {
    pub(super) fn create_buffer_impl(
        &self,
        desc: &BufferDesc<'_>,
    ) -> Result<BufferHandle, HalError> {
        if desc.size == 0 {
            return Err(HalError::InvalidDescriptor(
                "BufferDesc::size must be non-zero".to_string(),
            ));
        }
        // **The allocation, not the requested size.** A buffer that may be bound
        // as a constant buffer is padded to a whole number of D3D12's
        // 256-byte blocks here, because the view over it has to be one and a
        // view may not run past its resource — see `crate::buffer`, which owns
        // that arithmetic and its tests. The table below keeps `desc.size`, so
        // nothing above the seam can see the difference.
        let allocation = buffer::allocation_size(desc.size, desc.usage)?;
        let resource_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            // Zero means "the default for this resource", which for a buffer is
            // the 64 KiB D3D12 requires.
            Alignment: 0,
            Width: allocation,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            // A buffer is untyped in D3D12; the format belongs to the view.
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            // The only layout a buffer may have.
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: conv::buffer_flags(desc.usage, desc.memory),
        };
        let create = |heap: D3D12_HEAP_TYPE| -> Result<ID3D12Resource, HalError> {
            let properties = heap_properties(heap);
            let mut resource: Option<ID3D12Resource> = None;
            // SAFETY: both descriptors are live, fully initialised locals
            // borrowed for the duration of the call, and `resource` is a live
            // `Option` the call writes through. The initial state is the one
            // D3D12 requires for this heap type — see `conv::initial_state`,
            // which is the only source of it — and no optimised clear value is
            // passed, which is legal for a buffer and required for one.
            unsafe {
                self.inner.raw.CreateCommittedResource(
                    &properties,
                    D3D12_HEAP_FLAG_NONE,
                    &resource_desc,
                    conv::initial_state(heap),
                    None,
                    &mut resource,
                )
            }
            .map_err(|error| {
                creation_error(&self.inner.raw, "CreateCommittedResource (buffer)", &error)
            })?;
            resource.ok_or_else(|| {
                HalError::Backend(
                    "CreateCommittedResource reported success and wrote no buffer".to_string(),
                )
            })
        };
        let heap = conv::heap_type(desc.memory, self.inner.gpu_upload_heap);
        // **Video memory full is not the end of an upload buffer**: the GPU
        // upload heap is video memory, and the upload heap in system memory
        // still has room, as `crcbl-vk` falls back from device-local to plain
        // host-visible memory for the same location.
        let raw = match create(heap) {
            Err(HalError::OutOfDeviceMemory) if heap == D3D12_HEAP_TYPE_GPU_UPLOAD => {
                crcbl_core::log::debug!(
                    "crcbl-dx12: no room on the GPU upload heap for a {allocation}-byte buffer; \
                     placing it on the upload heap"
                );
                create(D3D12_HEAP_TYPE_UPLOAD)?
            }
            created => created?,
        };
        if let Some(label) = desc.label {
            label_object(&raw, label);
        }

        let handle = self.state().buffers.insert(BufferEntry {
            owner: self.inner.owner.id,
            raw,
            size: desc.size,
            allocation,
            location: desc.memory,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn destroy_buffer_impl(&self, buffer: BufferHandle) {
        let mut state = self.state();
        drop(handle::take_owned(
            &mut state.buffers,
            buffer,
            self.inner.owner,
        ));
    }

    pub(super) fn create_image_impl(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        validate::check_image(&self.inner.caps, desc)?;
        let extent = desc.extent;
        let mip_levels = desc.mip_levels.max(1);
        let samples = desc.samples.max(1);
        // One field for two meanings, which is exactly what `depth_or_layers`
        // already is: D3D12 spells a volume's depth and an array's layer count
        // in the same 16-bit `DepthOrArraySize`, so there is nothing to choose
        // between here.
        //
        // `DepthOrArraySize` and `MipLevels` are 16-bit in the resource
        // descriptor. The limit checks above bound both, so this is the
        // conversion those checks make safe rather than a second policy.
        let depth_or_array = u16::try_from(extent.depth_or_layers).map_err(|_| {
            HalError::InvalidDescriptor(format!(
                "{} layers or slices do not fit D3D12's 16-bit DepthOrArraySize",
                extent.depth_or_layers
            ))
        })?;
        let mips = u16::try_from(mip_levels).map_err(|_| {
            HalError::InvalidDescriptor(format!(
                "{mip_levels} mip levels do not fit D3D12's 16-bit MipLevels"
            ))
        })?;

        let resource_desc = D3D12_RESOURCE_DESC {
            Dimension: conv::resource_dimension(desc.image_type),
            Alignment: 0,
            Width: u64::from(extent.width),
            Height: extent.height,
            DepthOrArraySize: depth_or_array,
            MipLevels: mips,
            Format: conv::resource_format(desc.format, desc.usage),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: samples,
                // The default pattern. A non-zero quality names a vendor
                // pattern from `CheckFeatureSupport`, which is a per-format
                // query this backend does not make — and asking for one that
                // does not exist fails resource creation.
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: conv::image_flags(desc.usage),
        };
        // An image is device-local — the default heap — and `ImageDesc` has no
        // field that could say otherwise. D3D12 is the reason: its upload and
        // readback heaps admit `D3D12_RESOURCE_DIMENSION_BUFFER` only.
        let properties = heap_properties(D3D12_HEAP_TYPE_DEFAULT);
        let mut resource: Option<ID3D12Resource> = None;
        // SAFETY: as `create_buffer` — live descriptors borrowed for the call,
        // a live out-parameter, and the initial state D3D12 requires for the
        // default heap. No optimised clear value is passed: it is a hint, and a
        // wrong one costs more than none at all.
        unsafe {
            self.inner.raw.CreateCommittedResource(
                &properties,
                D3D12_HEAP_FLAG_NONE,
                &resource_desc,
                conv::initial_state(D3D12_HEAP_TYPE_DEFAULT),
                None,
                &mut resource,
            )
        }
        .map_err(|error| {
            creation_error(&self.inner.raw, "CreateCommittedResource (image)", &error)
        })?;
        let raw = resource.ok_or_else(|| {
            HalError::Backend(
                "CreateCommittedResource reported success and wrote no image".to_string(),
            )
        })?;
        if let Some(label) = desc.label {
            label_object(&raw, label);
        }

        let handle = self.state().images.insert(ImageEntry {
            owner: self.inner.owner.id,
            raw,
            format: desc.format,
            image_type: desc.image_type,
            usage: desc.usage,
            extent,
            mip_levels,
            slices: extent.depth_or_layers,
            samples,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn destroy_image_impl(&self, image: ImageHandle) {
        let mut state = self.state();
        drop(handle::take_owned(
            &mut state.images,
            image,
            self.inner.owner,
        ));
    }

    pub(super) fn create_image_view_impl(
        &self,
        desc: &ImageViewDesc<'_>,
    ) -> Result<ImageViewHandle, HalError> {
        let mut state = self.state();
        // Everything the view needs is copied out of the entry here, so the
        // borrow of the image table ends before the descriptor heaps — in the
        // same lock — are borrowed mutably below.
        let (image, image_format, image_type, usage, extent, levels, slices, samples) = {
            let entry = handle::lookup(&state.images, "image", desc.image, self.inner.owner)?;
            (
                entry.raw.clone(),
                entry.format,
                entry.image_type,
                entry.usage,
                entry.extent,
                entry.mip_levels,
                entry.slices,
                entry.samples,
            )
        };
        if desc.format != image_format {
            return Err(HalError::InvalidDescriptor(format!(
                "a view of a {image_format:?} image cannot be created as {:?}: D3D12 permits a \
                 differing view format only on a typeless resource, and this backend stores \
                 colour images with their own format so the driver can compress them",
                desc.format
            )));
        }

        validate::check_view_type(image_type, slices, desc)?;

        let range = desc.range;
        if range.base_mip >= levels || range.base_layer >= slices {
            return Err(HalError::InvalidDescriptor(format!(
                "view starts at mip {} layer {}, and the image has {levels} mips and {slices} \
                 layers",
                range.base_mip, range.base_layer
            )));
        }
        let sub = Subresource {
            base_mip: range.base_mip,
            mip_count: resolve_count(range.mip_count, range.base_mip, levels),
            base_layer: range.base_layer,
            layer_count: resolve_count(range.layer_count, range.base_layer, slices),
            samples,
        };
        if sub.mip_count == 0 || sub.layer_count == 0 {
            return Err(HalError::InvalidDescriptor(
                "an image view covering no mip levels or no layers is not a view".to_string(),
            ));
        }
        let built = validate::build_views(image_format, usage, desc, sub)?;

        // What the attachment descriptors below address, worked out here because
        // this is the last place the image's own geometry is in hand. A render
        // target or depth stencil view covers exactly one mip — `Subresource`
        // says so — so `base_mip` is the mip, and `attached_layers` is what
        // decides how many array layers the descriptor reaches rather than how
        // many the caller's range names.
        let attached = resolve::Attachment {
            format: image_format,
            image_type,
            samples,
            subresource: subresource_index(sub.base_mip, sub.base_layer, levels),
            layer_stride: levels,
            layers: resolve::attached_layers(desc.view_type, sub.layer_count),
            extent: mip_extent(extent, image_type, sub.base_mip),
        };

        let descriptors = allocate_view_descriptors(&self.inner.raw, &mut state, &built)?;
        write_view_descriptors(&self.inner.raw, &mut state, &image, built, &descriptors);

        let handle = state.views.insert(ViewEntry {
            owner: self.inner.owner.id,
            descriptors,
            attached,
            image,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn destroy_image_view_impl(&self, view: ImageViewHandle) {
        let mut state = self.state();
        let Some(entry) = handle::take_owned(&mut state.views, view, self.inner.owner) else {
            return;
        };
        for slot in entry.descriptors.slots() {
            state.descriptors.free(slot);
        }
    }

    pub(super) fn create_sampler_impl(
        &self,
        desc: &SamplerDesc<'_>,
    ) -> Result<SamplerHandle, HalError> {
        grant::check_sampler(desc, &self.inner.caps)?;
        let Some(filter) = conv::filter(desc) else {
            return Err(HalError::InvalidDescriptor(format!(
                "anisotropy {} with min {:?} / mag {:?} / mip {:?} is not a D3D12 filter: \
                 D3D12_FILTER_ANISOTROPIC is linear on all three, and leaving MaxAnisotropy set \
                 beside a point filter would sample one tap while claiming {}",
                desc.anisotropy, desc.min_filter, desc.mag_filter, desc.mip_filter, desc.anisotropy
            )));
        };

        // D3D12 takes an integer here; the seam's `f32` is a Vulkan-shaped
        // spelling of the same knob. Truncating rather than rounding keeps the
        // promise a limit makes: never sample with more taps than the caller
        // asked for.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let anisotropy = desc.anisotropy as u32;
        let sampler_desc = D3D12_SAMPLER_DESC {
            Filter: filter,
            AddressU: conv::address_mode(desc.address_mode[0]),
            AddressV: conv::address_mode(desc.address_mode[1]),
            AddressW: conv::address_mode(desc.address_mode[2]),
            // The seam has no LOD bias, and zero is "no bias" rather than a
            // value picked here.
            MipLODBias: 0.0,
            MaxAnisotropy: anisotropy.max(1),
            // A non-comparison sampler ignores this field, and `ALWAYS` is the
            // neutral filler for it. The debug layer says so out loud —
            // `CREATE_SAMPLER_COMPARISON_FUNC_IGNORED`, "This is OK, as the
            // ComparisonFunc will simply be ignored" — which is why that id is
            // in `crate::debug`'s `ALLOWED`, with the argument and with what
            // would retire it.
            ComparisonFunc: desc
                .compare
                .map_or(D3D12_COMPARISON_FUNC_ALWAYS, conv::comparison_func),
            // Transparent black, which is what the seam's `ClampToBorder`
            // documents and what a shadow atlas needs; opaque black would put a
            // black frame around every clamped sample.
            BorderColor: [0.0, 0.0, 0.0, 0.0],
            MinLOD: desc.lod_min,
            MaxLOD: desc.lod_max,
        };

        let mut state = self.state();
        let slot = state.descriptors.allocate(&self.inner.raw, Kind::Sampler)?;
        let at = state.descriptors.cpu_handle(slot);
        // SAFETY: `sampler_desc` is a fully initialised descriptor borrowed for
        // the call, and `at` is a descriptor this device just allocated out of a
        // `SAMPLER` heap — the only heap type `CreateSampler` writes into.
        unsafe { self.inner.raw.CreateSampler(&sampler_desc, at) };

        let handle = state.samplers.insert(SamplerEntry {
            owner: self.inner.owner.id,
            slot,
        });
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn destroy_sampler_impl(&self, sampler: SamplerHandle) {
        let mut state = self.state();
        let Some(entry) = handle::take_owned(&mut state.samplers, sampler, self.inner.owner) else {
            return;
        };
        state.descriptors.free(entry.slot);
    }
}
