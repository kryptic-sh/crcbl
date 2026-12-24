//! Resource creation probes (surface, buffer, image, view, sampler, bind-group layout,
//! bind group): fixtures, [`Probe`] methods, and wasm exports.

use crcbl_hal::{
    BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc, BindGroupLayoutEntry,
    BindGroupLayoutHandle, BindingFlags, BindingKind, BindingResource, BufferDesc, BufferHandle,
    BufferUsage, CompareOp, Extent3d, FilterMode, Format, ImageDesc, ImageHandle,
    ImageSubresourceRange, ImageType, ImageUsage, ImageViewDesc, ImageViewHandle, ImageViewType,
    MemoryLocation, SampleType, SamplerAddressMode, SamplerDesc, SamplerHandle, ShaderStages,
    SurfaceHandle,
};

use super::{Probe, probe_handle};

/// The surface [`shim::__crcbl_web_gpu_probe_surface`](crate::probe::shim::__crcbl_web_gpu_probe_surface) creates, every time.
///
/// One fixed handle rather than one drawn from a pool, because the probe has no
/// pool to draw from: it is an observation point, and identity on this stream is
/// positional — wasm picks the id, JS files the context under it. Index `0` and
/// generation `1`, the smallest
/// [`Handle::from_bits`](crcbl_core::Handle::from_bits) accepts and all this
/// module needs: nothing here destroys a surface, so the index is never reissued
/// and a generation has nothing to distinguish.
///
/// Asking twice therefore names this same surface twice, and the replayer's
/// table takes the second context in the first's place rather than growing.
pub const PROBE_SURFACE: SurfaceHandle = probe_handle(1 << 32);
/// The buffer [`shim::__crcbl_web_gpu_probe_buffer`](crate::probe::shim::__crcbl_web_gpu_probe_buffer) creates, every time.
///
/// [`PROBE_SURFACE`]'s twin, on its terms and for its reasons — one fixed
/// handle, index `0` and generation `1`, because identity on this stream is
/// positional and this module has no pool to draw from. **Its bits are that
/// surface's bits, deliberately.** A handle carries no kind, so a buffer and a
/// surface may hold the same eight bytes; the opcode is what says which table an
/// id indexes, and a page that files both under the same key would be a replayer
/// with one table where the crate docs require two.
pub const PROBE_BUFFER: BufferHandle = probe_handle(1 << 32);
/// The descriptor [`shim::__crcbl_web_gpu_probe_buffer`](crate::probe::shim::__crcbl_web_gpu_probe_buffer) asks with.
///
/// **Every field is one a browser can be held to**, which is what an
/// observation point is for. `size` is the caller's, so a page passes a number
/// and reads `GPUBuffer.size` back; the label reaches `GPUBuffer.label`; and the
/// usage is two flags that map onto two different `GPUBufferUsage` bits, so a
/// translation that dropped one or or-ed the wrong constant produces a number
/// the page can see is wrong.
///
/// [`MemoryLocation::DeviceLocal`] because it is the location WebGPU expresses
/// by adding *nothing* — the other two add a mapping usage — so what
/// `GPUBuffer.usage` reports is the usage word alone, and the check on it stays
/// about the flags rather than about the location. The locations are held by
/// `web/tools/gpu-replay.mjs`, which drives all three.
#[must_use]
pub const fn probe_buffer_desc(size: u64) -> BufferDesc<'static> {
    BufferDesc {
        label: Some("crcbl-webgpu probe buffer"),
        size,
        usage: BufferUsage::STORAGE.union(BufferUsage::TRANSFER_DST),
        memory: MemoryLocation::DeviceLocal,
    }
}
/// The image [`shim::__crcbl_web_gpu_probe_image`](crate::probe::shim::__crcbl_web_gpu_probe_image) creates, every time.
///
/// [`PROBE_BUFFER`]'s twin on its terms, and its bits are that buffer's and that
/// surface's — deliberately, for the reason stated there: a handle carries no
/// kind, the opcode is what says which table an id indexes, and a page filing
/// three kinds under one key would be a replayer with one table where the crate
/// docs require three.
pub const PROBE_IMAGE: ImageHandle = probe_handle(1 << 32);
/// The view [`shim::__crcbl_web_gpu_probe_image_view`](crate::probe::shim::__crcbl_web_gpu_probe_image_view) creates, every time.
///
/// The same bits again, and here the sharing is the *point* rather than an
/// economy: a view and the image it views are separate objects in separate
/// tables, and these two carry identical eight bytes, so a replayer that filed
/// them together would overwrite the image with its own view.
pub const PROBE_IMAGE_VIEW: ImageViewHandle = probe_handle(1 << 32);
/// The descriptor [`shim::__crcbl_web_gpu_probe_image`](crate::probe::shim::__crcbl_web_gpu_probe_image) asks with.
///
/// **Every field is one a browser can be held to**, which is
/// [`probe_buffer_desc`]'s standard and is easier to meet here: a `GPUTexture`
/// reports its `width`, `height`, `depthOrArrayLayers`, `mipLevelCount`,
/// `sampleCount`, `dimension`, `format`, `usage` and `label`, where a
/// `GPUBuffer` reports three things. The extent and the mip count are the
/// caller's for that reason — a page passes numbers and reads them back off the
/// object the device made, rather than comparing a constant against itself.
///
/// [`Format::Rgba8Unorm`] because it is core WebGPU, which is what makes the
/// check runnable on the software adapter the browser gate uses: the seam's BC
/// formats are gated behind `texture-compression-bc` and its depth-stencil pair
/// behind `depth32float-stencil8`, and a probe that asked for one would be
/// testing whether *this* machine has the feature. Those paths are held by
/// `web/tools/gpu-replay.mjs`, which drives the table format by format.
///
/// The usage is two flags that map onto two different `GPUTextureUsage` bits, so
/// a translation that dropped one or or-ed the wrong constant produces a number
/// the page can see is wrong — [`probe_buffer_desc`]'s argument, unchanged.
#[must_use]
pub const fn probe_image_desc(width: u32, height: u32, mip_levels: u32) -> ImageDesc<'static> {
    ImageDesc {
        label: Some("crcbl-webgpu probe image"),
        image_type: ImageType::D2,
        extent: Extent3d::d2(width, height),
        format: Format::Rgba8Unorm,
        mip_levels,
        samples: 1,
        usage: ImageUsage::SAMPLED.union(ImageUsage::TRANSFER_DST),
    }
}
/// The descriptor [`shim::__crcbl_web_gpu_probe_image_view`](crate::probe::shim::__crcbl_web_gpu_probe_image_view) asks with.
///
/// A `const` rather than a function because it takes nothing: the image is
/// [`PROBE_IMAGE`] and every other field is fixed, and the one field worth
/// choosing is chosen already.
///
/// **THAT FIELD IS THE RANGE, AND IT IS [`ImageSubresourceRange::all`].** Both
/// counts are therefore [`ImageSubresourceRange::ALL`] — `u32::MAX`, which
/// crosses the wire verbatim by the sentinel rule in
/// `docs/browser.md` and which **only the replayer can resolve**.
/// WebGPU spells "the rest" as an absent descriptor member and refuses
/// `4294967295` outright, so a replayer that passed the number on produces a
/// view the browser rejects — and this probe is what puts that path in front of
/// a real browser rather than a stub. The format is the image's own, so the view
/// reinterprets nothing: `ImageDesc` has no `view_formats` for WebGPU's
/// `GPUTextureDescriptor.viewFormats`, so a view that changed format would be
/// refused by the browser for a reason that is the seam's rather than this
/// probe's.
pub const PROBE_IMAGE_VIEW_DESC: ImageViewDesc<'static> = ImageViewDesc {
    label: Some("crcbl-webgpu probe view"),
    image: PROBE_IMAGE,
    view_type: ImageViewType::D2,
    format: Format::Rgba8Unorm,
    range: ImageSubresourceRange::all(Format::Rgba8Unorm),
};
/// The sampler [`shim::__crcbl_web_gpu_probe_sampler`](crate::probe::shim::__crcbl_web_gpu_probe_sampler) creates, every time.
///
/// The same bits a fourth time, on [`PROBE_IMAGE_VIEW`]'s terms: a handle
/// carries no kind, so a page filing four kinds under one key would be a
/// replayer with one table where the crate docs require four.
pub const PROBE_SAMPLER: SamplerHandle = probe_handle(1 << 32);
/// The descriptor [`shim::__crcbl_web_gpu_probe_sampler`](crate::probe::shim::__crcbl_web_gpu_probe_sampler) asks with.
///
/// A `const` rather than a function because there is nothing for a caller to
/// pass: **a `GPUSampler` reports its `label` and nothing else**, so unlike
/// [`probe_image_desc`] there is no number a page could hand in and read back
/// off the object the device made. Every field is chosen here instead, and each
/// is chosen for what a browser can *refuse*.
///
/// **`lod_max` is [`f32::MAX`], which is the sentinel.** It is
/// [`SamplerDesc::default`]'s "no limit"; it crosses the wire verbatim by the
/// rule `docs/browser.md` sets, and the replayer has to hand it to
/// WebGPU as an explicit `lodMaxClamp` — omitting the member substitutes
/// WebGPU's own default, which is a number rather than "the rest". This probe is
/// what puts that in front of a real `createSampler`.
///
/// **The three address modes are three different ones**, so all three
/// `GPUAddressMode` spellings the replayer knows are sent at once and a
/// translation that wrote a string WebGPU does not have is refused by the
/// browser. [`SamplerAddressMode::ClampToBorder`] is deliberately absent: WebGPU
/// has no border colour, so the replayer refuses it, and a probe that asked for
/// it would be testing the refusal rather than the creation.
/// `web/tools/gpu-replay.mjs` drives that path against a stub, through a command
/// the corpus really carries.
///
/// **The filters are all [`FilterMode::Linear`] and the anisotropy is `1.0`.**
/// WebGPU ties a `maxAnisotropy` above `1` to all three filters being `'linear'`
/// — so the pairing here is the one combination that is valid whichever way the
/// replayer's rule for anisotropy falls, which keeps this probe about the
/// sentinel rather than about that rule.
///
/// **`compare` is [`CompareOp::Greater`]**, which makes this a comparison
/// sampler — hardware PCF, and the op the engine's reversed-Z shadow test
/// actually wants. `None` would exercise an absent member; a present one
/// exercises the presence byte, the code table, and the `GPUCompareFunction`
/// spelling all at once, and it is the value a wrong table would silently turn
/// into its opposite.
pub const PROBE_SAMPLER_DESC: SamplerDesc<'static> = SamplerDesc {
    label: Some("crcbl-webgpu probe sampler"),
    mag_filter: FilterMode::Linear,
    min_filter: FilterMode::Linear,
    mip_filter: FilterMode::Linear,
    address_mode: [
        SamplerAddressMode::ClampToEdge,
        SamplerAddressMode::Repeat,
        SamplerAddressMode::MirrorRepeat,
    ],
    lod_min: 0.0,
    lod_max: f32::MAX,
    anisotropy: 1.0,
    compare: Some(CompareOp::Greater),
};
/// The layout [`shim::__crcbl_web_gpu_probe_bind_group_layout`](crate::probe::shim::__crcbl_web_gpu_probe_bind_group_layout) creates, every
/// time.
///
/// The same bits a fifth time, on [`PROBE_SAMPLER`]'s terms: a handle carries no
/// kind, so a page filing five kinds under one key would be a replayer with one
/// table where the crate docs require five.
pub const PROBE_BIND_GROUP_LAYOUT: BindGroupLayoutHandle = probe_handle(1 << 32);
/// The binding slots [`PROBE_BIND_GROUP_LAYOUT_DESC`] declares.
///
/// **Four entries, because one proves nothing about a counted list.** This is
/// the first command on the stream carrying a counted list of *structs*, and a
/// single-entry layout decodes identically whether the reader advances by an
/// entry or by a guess — every field after the first would simply be the end of
/// the command. Four entries means a stride that is wrong by a byte lands inside
/// the next entry and produces a layout the browser refuses.
///
/// **Every one of them is a kind WebGPU can express, and between them they cover
/// four of `GPUBindGroupLayoutEntry`'s five members.** `buffer` twice, with both
/// of its `type`s that this seam can reach and `hasDynamicOffset` both ways;
/// `texture`, whose `sampleType` and `viewDimension` are two more tables;
/// `sampler`, whose `type` is the comparison flag. [`BindingKind::StorageImage`]
/// is deliberately absent, and the reason has changed rather than gone: the
/// seam's variant now carries the `view_type` and `format`
/// `GPUStorageTextureBindingLayout` requires, so a fifth entry here would be
/// expressible — but this probe runs against a real browser and the four above
/// already cover the stride, while a storage texture is the one member whose
/// legality depends on the *format*, which is a table `web/tools/gpu-replay.mjs`
/// drives entry by entry against a stub. Adding it here would move that coverage
/// somewhere it can only be tested one format at a time.
///
/// **Every `count` is `1` and no entry sets a [`BindingFlags`]**, for the same
/// reason turned around: WebGPU has no binding arrays at all — a
/// `GPUBindGroupLayoutEntry` has no `count` member — so anything else here is a
/// layout the replayer must refuse rather than one a browser can accept. The
/// bindless declaration is in the corpus instead, where the refusal is what is
/// being observed.
///
/// **Three different [`ShaderStages`], and one entry naming two at once**, so
/// the `GPUShaderStage` mapping is exercised bit by bit rather than through one
/// value that could stand for any of them.
pub const PROBE_BIND_GROUP_LAYOUT_ENTRIES: [BindGroupLayoutEntry; 4] = [
    // The engine's own geometry binding: vertex pulling reads its streams out of
    // a read-only storage buffer, which is why this is the first slot of the
    // first layout this seam ever builds.
    BindGroupLayoutEntry {
        binding: 0,
        visibility: ShaderStages::VERTEX,
        kind: BindingKind::StorageBuffer {
            read_only: true,
            dynamic: false,
            stride: 4,
        },
        count: 1,
        flags: BindingFlags::empty(),
    },
    // The substitute for push constants, which WebGPU has none of: per-draw data
    // as a dynamic offset into one uniform buffer. `dynamic: true` is therefore
    // the interesting value rather than an arbitrary one.
    BindGroupLayoutEntry {
        binding: 1,
        visibility: ShaderStages::VERTEX.union(ShaderStages::FRAGMENT),
        kind: BindingKind::UniformBuffer { dynamic: true },
        count: 1,
        flags: BindingFlags::empty(),
    },
    BindGroupLayoutEntry {
        binding: 2,
        visibility: ShaderStages::FRAGMENT,
        kind: BindingKind::SampledImage {
            view_type: ImageViewType::D2,
            sample_type: SampleType::Float,
        },
        count: 1,
        flags: BindingFlags::empty(),
    },
    BindGroupLayoutEntry {
        binding: 3,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::Sampler { comparison: false },
        count: 1,
        flags: BindingFlags::empty(),
    },
];
/// The descriptor [`shim::__crcbl_web_gpu_probe_bind_group_layout`](crate::probe::shim::__crcbl_web_gpu_probe_bind_group_layout) asks with.
///
/// A `const` rather than a function for [`PROBE_IMAGE_VIEW_DESC`]'s reason:
/// there is nothing for a caller to pass. **A `GPUBindGroupLayout` reports its
/// `label` and nothing else** — no entries, no bindings, no visibility — so this
/// is [`PROBE_SAMPLER_DESC`]'s situation exactly, and what a browser can be asked
/// is the same two things: that the object is an instance of this browser's own
/// `GPUBindGroupLayout`, and that the device reported nothing about the
/// descriptor afterwards.
///
/// That second half is what the entries are chosen for; see
/// [`PROBE_BIND_GROUP_LAYOUT_ENTRIES`].
pub const PROBE_BIND_GROUP_LAYOUT_DESC: BindGroupLayoutDesc<'static> = BindGroupLayoutDesc {
    label: Some("crcbl-webgpu probe layout"),
    entries: &PROBE_BIND_GROUP_LAYOUT_ENTRIES,
};
/// The bind group [`shim::__crcbl_web_gpu_probe_bind_group`](crate::probe::shim::__crcbl_web_gpu_probe_bind_group) creates, every time.
///
/// The same bits a sixth time, on [`PROBE_BIND_GROUP_LAYOUT`]'s terms: a handle
/// carries no kind, so a page filing six kinds under one key would be a replayer
/// with one table where the crate docs require six — and this is the kind whose
/// entries make the point concrete, since each of them *also* names a handle that
/// only its discriminant says the table for.
pub const PROBE_BIND_GROUP: BindGroupHandle = probe_handle(1 << 32);
/// The binding slots of the layout the probe's bind group is built against.
///
/// **Not [`PROBE_BIND_GROUP_LAYOUT_ENTRIES`]**, and the difference is what the
/// two commands are for. Those four are chosen to exercise the *layout* command's
/// members, and a bind group filling them would need a dynamic-offset uniform
/// buffer and a *filtering* sampler this observation point has no resources for.
/// These three match the three resources the group binds — one of each
/// [`BindingResource`] shape — so the group is a valid one a browser can build
/// rather than one it must refuse. The sampler slot is a *comparison* one because
/// [`PROBE_SAMPLER`] is a comparison sampler ([`PROBE_SAMPLER_DESC`]'s
/// `compare` is [`CompareOp::Greater`]); binding a comparison `GPUSampler` to a
/// comparison slot is what a browser accepts, and the two bindings are validated
/// independently of the float texture beside them.
pub const PROBE_GROUP_LAYOUT_ENTRIES: [BindGroupLayoutEntry; 3] = [
    // binding 0 <- the whole of PROBE_BUFFER, a read-only storage buffer.
    BindGroupLayoutEntry {
        binding: 0,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::StorageBuffer {
            read_only: true,
            dynamic: false,
            stride: 4,
        },
        count: 1,
        flags: BindingFlags::empty(),
    },
    // binding 1 <- PROBE_IMAGE_VIEW, a float 2D sampled image.
    BindGroupLayoutEntry {
        binding: 1,
        visibility: ShaderStages::FRAGMENT,
        kind: BindingKind::SampledImage {
            view_type: ImageViewType::D2,
            sample_type: SampleType::Float,
        },
        count: 1,
        flags: BindingFlags::empty(),
    },
    // binding 2 <- PROBE_SAMPLER, a comparison sampler.
    BindGroupLayoutEntry {
        binding: 2,
        visibility: ShaderStages::FRAGMENT,
        kind: BindingKind::Sampler { comparison: true },
        count: 1,
        flags: BindingFlags::empty(),
    },
];
/// The layout the probe's bind group conforms to.
///
/// Built at [`PROBE_BIND_GROUP_LAYOUT`] in the same frame as the group, just
/// before it — a bind group names a live layout, so the layout has to exist first,
/// which is why this probe records several commands where every other records
/// one. See [`shim::__crcbl_web_gpu_probe_bind_group`](crate::probe::shim::__crcbl_web_gpu_probe_bind_group).
pub const PROBE_GROUP_LAYOUT_DESC: BindGroupLayoutDesc<'static> = BindGroupLayoutDesc {
    label: Some("crcbl-webgpu probe group layout"),
    entries: &PROBE_GROUP_LAYOUT_ENTRIES,
};
/// The assignments [`PROBE_BIND_GROUP_DESC`] carries — one per resource shape.
///
/// **This is what puts all three resource tables in front of a browser at once.**
/// binding 0 is a [`BindingResource::Buffer`] into the buffer table, binding 1 an
/// [`BindingResource::ImageView`] into the image-view table, binding 2 a
/// [`BindingResource::Sampler`] into the sampler table — and every one of the
/// three handles is the same eight bytes as the others, so a replayer that
/// resolved them against one table would bind the wrong kind of object.
///
/// binding 0's `size` is [`BindingResource::WHOLE_BUFFER`], the sentinel: it
/// crosses verbatim and the replayer has to hand WebGPU an *absent*
/// `GPUBufferBinding.size`, which means "to the end". This probe is what puts
/// that resolution in front of a real `createBindGroup`.
pub const PROBE_BIND_GROUP_ENTRIES: [BindGroupEntry; 3] = [
    BindGroupEntry {
        binding: 0,
        array_index: 0,
        resource: BindingResource::whole_buffer(PROBE_BUFFER),
    },
    BindGroupEntry {
        binding: 1,
        array_index: 0,
        resource: BindingResource::ImageView(PROBE_IMAGE_VIEW),
    },
    BindGroupEntry {
        binding: 2,
        array_index: 0,
        resource: BindingResource::Sampler(PROBE_SAMPLER),
    },
];
/// The descriptor [`shim::__crcbl_web_gpu_probe_bind_group`](crate::probe::shim::__crcbl_web_gpu_probe_bind_group) asks with.
///
/// A `const` rather than a function for [`PROBE_IMAGE_VIEW_DESC`]'s reason: there
/// is nothing for a caller to pass. **A `GPUBindGroup` reports its `label` and
/// nothing else** — not its layout, not its entries — so this is
/// [`PROBE_BIND_GROUP_LAYOUT_DESC`]'s situation exactly, and what a browser can be
/// asked is the same two things: that the object is an instance of this browser's
/// own `GPUBindGroup`, and that the device reported nothing about the descriptor
/// afterwards.
///
/// `variable_count` is `None`: a `Some` could only pair with a layout carrying a
/// `VARIABLE_COUNT` binding, which the replayer refuses at layout creation, so it
/// is the refusal case the corpus drives rather than the creation this observes.
pub const PROBE_BIND_GROUP_DESC: BindGroupDesc<'static> = BindGroupDesc {
    label: Some("crcbl-webgpu probe bind group"),
    layout: PROBE_BIND_GROUP_LAYOUT,
    entries: &PROBE_BIND_GROUP_ENTRIES,
    variable_count: None,
};

impl Probe {
    /// Encode one [`CreateSurface`](crate::Command::CreateSurface) against
    /// [`PROBE_SURFACE`], naming the canvas `canvas_id` is the page's key for.
    ///
    /// [`encode`](crate::web::StreamChannel::encode) and never
    /// [`encode_awaited`](crate::web::StreamChannel::encode_awaited): nothing answers this
    /// command, so a registered wait would hold a slot in a bounded set for a
    /// reply that is never coming.
    pub(super) fn request_surface(&mut self, canvas_id: u32) -> bool {
        let Some(channel) = self.channel() else {
            return false;
        };
        channel
            .encode(|stream| stream.create_surface(PROBE_SURFACE, canvas_id))
            .is_some()
    }
    /// Encode one [`CreateBuffer`](crate::Command::CreateBuffer) against
    /// [`PROBE_BUFFER`], of `size` bytes.
    ///
    /// [`encode`](crate::web::StreamChannel::encode) and never
    /// [`encode_awaited`](crate::web::StreamChannel::encode_awaited), for
    /// [`request_surface`](Self::request_surface)'s reason: nothing answers this
    /// command either.
    ///
    /// `false` until a device has opened, which is
    /// [`request_device`](Self::request_device)'s ordering rule one step
    /// further along — `create_buffer` is a device method, and the page has no
    /// device to call it on until the request this probe made has come back.
    pub(super) fn request_buffer(&mut self, size: u32) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        channel
            .encode(|stream| {
                stream.create_buffer(PROBE_BUFFER, &probe_buffer_desc(u64::from(size)))
            })
            .is_some()
    }
    /// Encode one [`CreateImage`](crate::Command::CreateImage) against
    /// [`PROBE_IMAGE`], of `width` by `height` texels with `mip_levels` levels.
    ///
    /// [`request_buffer`](Self::request_buffer)'s twin in every respect,
    /// including the ordering rule: `create_image` is a device method, so this
    /// refuses until the device request this probe made has come back.
    pub(super) fn request_image(&mut self, width: u32, height: u32, mip_levels: u32) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        channel
            .encode(|stream| {
                stream.create_image(PROBE_IMAGE, &probe_image_desc(width, height, mip_levels))
            })
            .is_some()
    }
    /// Encode one [`CreateImageView`](crate::Command::CreateImageView) against
    /// [`PROBE_IMAGE_VIEW`], viewing [`PROBE_IMAGE`].
    ///
    /// **It cannot check that the image is there**, and does not pretend to: the
    /// image lives in the page's replayer and nothing on this side of the seam
    /// holds one. What this can check is the same thing its neighbour checks —
    /// that a device has opened — and the rest is the replayer's, which reports
    /// an unresolvable image handle through `Device::take_error` rather than by
    /// refusing to encode. `web/engine/gpu-replay.js` argues that where it is
    /// made.
    pub(super) fn request_image_view(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        channel
            .encode(|stream| stream.create_image_view(PROBE_IMAGE_VIEW, &PROBE_IMAGE_VIEW_DESC))
            .is_some()
    }
    /// Encode one [`CreateSampler`](crate::Command::CreateSampler) against
    /// [`PROBE_SAMPLER`], with [`PROBE_SAMPLER_DESC`].
    ///
    /// [`request_image_view`](Self::request_image_view)'s twin, minus the one
    /// thing that one cannot check: a sampler names no other resource, so there
    /// is nothing here that has to already exist. The ordering rule is the same
    /// — `create_sampler` is a device method — and so is the reason a wait is
    /// not registered: nothing answers a creation.
    pub(super) fn request_sampler(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        channel
            .encode(|stream| stream.create_sampler(PROBE_SAMPLER, &PROBE_SAMPLER_DESC))
            .is_some()
    }
    /// Encode one [`CreateBindGroupLayout`](crate::Command::CreateBindGroupLayout)
    /// against [`PROBE_BIND_GROUP_LAYOUT`], with
    /// [`PROBE_BIND_GROUP_LAYOUT_DESC`].
    ///
    /// [`request_sampler`](Self::request_sampler)'s twin in every structural
    /// respect — a device method, so it refuses until a device has opened; no
    /// wait registered, because nothing answers a creation; no arguments,
    /// because the descriptor is fixed and a `GPUBindGroupLayout` reports
    /// nothing a page could have chosen.
    ///
    /// **It cannot run [`BindGroupLayoutDesc::check_entries`] and does not
    /// pretend to**: that check needs a [`DeviceCaps`](crcbl_hal::DeviceCaps),
    /// which lives on the far side of this seam. The descriptor above is one it
    /// would pass on any device — no flags, every `count` one, no mesh or task
    /// visibility — so what this probe puts in front of a browser is the
    /// creation rather than the refusal.
    pub(super) fn request_bind_group_layout(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        channel
            .encode(|stream| {
                stream.create_bind_group_layout(
                    PROBE_BIND_GROUP_LAYOUT,
                    &PROBE_BIND_GROUP_LAYOUT_DESC,
                )
            })
            .is_some()
    }
    /// Encode one [`CreateBindGroup`](crate::Command::CreateBindGroup) against
    /// [`PROBE_BIND_GROUP`], with [`PROBE_BIND_GROUP_DESC`].
    ///
    /// **Several commands in one frame, unlike every probe before it.** A bind
    /// group names a live layout and live resources, so this encodes the layout
    /// ([`PROBE_GROUP_LAYOUT_DESC`]), the buffer, the image, its view and the
    /// sampler the group binds, and then the group — six commands, still one
    /// export, because a creation is answered by nothing and there is no reply to
    /// poll for at any step. Reusing [`PROBE_BUFFER`], [`PROBE_IMAGE`],
    /// [`PROBE_IMAGE_VIEW`] and [`PROBE_SAMPLER`] means the frame files each
    /// resource in its own table just before the group resolves it.
    ///
    /// [`encode`](crate::web::StreamChannel::encode) and never
    /// [`encode_awaited`](crate::web::StreamChannel::encode_awaited), for
    /// [`request_sampler`](Self::request_sampler)'s reason: nothing answers a
    /// creation. The ordering rule is the same too — every command in the frame is
    /// a device method — so it refuses until a device has opened.
    ///
    /// **It cannot check that its resources will resolve, and does not pretend
    /// to**: they live in the page's replayer and nothing here holds one. A
    /// descriptor whose handles the browser cannot resolve, or whose entries it
    /// refuses, is reported through `Device::take_error`, exactly as an
    /// image view naming a missing image is. `web/engine/gpu-replay.js` argues
    /// that where it is made.
    pub(super) fn request_bind_group(&mut self) -> bool {
        if self.opened().is_none() {
            return false;
        }
        let Some(channel) = self.channel() else {
            return false;
        };
        channel
            .encode(|stream| {
                stream.create_bind_group_layout(PROBE_BIND_GROUP_LAYOUT, &PROBE_GROUP_LAYOUT_DESC);
                stream.create_buffer(PROBE_BUFFER, &probe_buffer_desc(256));
                stream.create_image(PROBE_IMAGE, &probe_image_desc(4, 4, 1));
                stream.create_image_view(PROBE_IMAGE_VIEW, &PROBE_IMAGE_VIEW_DESC);
                stream.create_sampler(PROBE_SAMPLER, &PROBE_SAMPLER_DESC);
                stream.create_bind_group(PROBE_BIND_GROUP, &PROBE_BIND_GROUP_DESC)
            })
            .is_some()
    }
}

pub(super) mod shim {
    use super::super::PROBE;

    /// Ask the page to make a surface out of one of its canvases.
    ///
    /// `1` when one [`CreateSurface`](crate::Command::CreateSurface) is on the
    /// stream; `0` when the probe is re-entered, or when another channel is
    /// already installed.
    ///
    /// **THE ONE EXPORT HERE WITH NO `state` BESIDE IT.** Its two neighbours ask
    /// a question and poll for the answer; this one only tells. `create_surface`
    /// makes no round trip — see the [module
    /// docs](crate::probe#createsurface-is-one-export-and-that-is-the-commands-shape)
    /// — so `1` says the command was encoded and reached the shim's buffer, and
    /// nothing more. **Whether the page could resolve the canvas is the page's
    /// to report**, and it reports it by throwing out of the replay.
    ///
    /// `canvas_id` is a parameter rather than a constant of this module's
    /// because the value is the page's fact and not wasm's:
    /// [`SurfaceTarget::Web`](crcbl_core::SurfaceTarget) is an integer key into
    /// the shell's JS-side canvas registry, and nothing here knows what the
    /// shell registered.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_surface(canvas_id: u32) -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_surface(canvas_id)),
            Err(_) => 0,
        })
    }
    /// Ask the page to make a buffer of `size` bytes on the device it opened.
    ///
    /// `1` when one [`CreateBuffer`](crate::Command::CreateBuffer) is on the
    /// stream; `0` when no device has opened yet, when the probe is re-entered,
    /// or when another channel is already installed.
    ///
    /// **No `state` beside it**, on
    /// [`__crcbl_web_gpu_probe_surface`]'s terms and for its reason: nothing
    /// answers a creation, because wasm named the handle itself. What the page
    /// got is the page's to report — `crcbl.gpu.replayer.buffers` is the table
    /// the `GPUBuffer` lands in — and what it could *not* do arrives out of band
    /// through `Device::take_error`, which is what
    /// `web/engine/gpu-replay.js` queues it into.
    ///
    /// `size` is a parameter for [`__crcbl_web_gpu_probe_surface`]'s reason
    /// turned around: the canvas id is a number only the page knows, and this is
    /// a number only the page can *check* — a browser reports `GPUBuffer.size`,
    /// so a size chosen here rather than there would be a check comparing a
    /// constant against itself.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_buffer(size: u32) -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_buffer(size)),
            Err(_) => 0,
        })
    }
    /// Ask the page to make a texture of `width` by `height` texels with
    /// `mip_levels` mip levels, on the device it opened.
    ///
    /// `1` when one [`CreateImage`](crate::Command::CreateImage) is on the
    /// stream; `0` when no device has opened yet, when the probe is re-entered,
    /// or when another channel is already installed.
    ///
    /// **No `state` beside it**, on
    /// [`__crcbl_web_gpu_probe_buffer`]'s terms and for its reason: nothing
    /// answers a creation. What the page got is the page's to report —
    /// `crcbl.gpu.replayer.images` is the table the `GPUTexture` lands in — and
    /// what it could *not* do arrives out of band through `Device::take_error`.
    ///
    /// The three numbers are parameters for that export's reason: a browser
    /// reports `GPUTexture.width`, `.height` and `.mipLevelCount` off the object
    /// it made, so numbers chosen here rather than by the page would be a check
    /// comparing a constant against itself.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_image(width: u32, height: u32, mip_levels: u32) -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_image(width, height, mip_levels)),
            Err(_) => 0,
        })
    }
    /// Ask the page to make a view of the texture
    /// [`__crcbl_web_gpu_probe_image`] created.
    ///
    /// `1` when one [`CreateImageView`](crate::Command::CreateImageView) is on
    /// the stream; `0` on that export's three conditions.
    ///
    /// **No arguments, and the descriptor is fixed**, because the one field
    /// worth varying is already the interesting one:
    /// [`PROBE_IMAGE_VIEW_DESC`](super::PROBE_IMAGE_VIEW_DESC)'s range is
    /// [`ImageSubresourceRange::all`](crcbl_hal::ImageSubresourceRange::all), so
    /// both counts cross as the `u32::MAX` sentinel and the replayer is what has
    /// to turn them into WebGPU's absent member.
    /// `crcbl.gpu.replayer.imageViews` is the table the `GPUTextureView` lands
    /// in.
    ///
    /// **The image has to have been created first** and this cannot check it:
    /// the table is the page's, so a view naming an image that is not there is
    /// reported by the replayer through `Device::take_error` rather than
    /// refused here.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_image_view() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_image_view()),
            Err(_) => 0,
        })
    }
    /// Ask the page to make a sampler on the device it opened.
    ///
    /// `1` when one [`CreateSampler`](crate::Command::CreateSampler) is on the
    /// stream; `0` on [`__crcbl_web_gpu_probe_image_view`]'s three conditions.
    ///
    /// **No `state` beside it and no arguments either**, and the second of those
    /// is not the first one's reason. There is nothing to poll for because
    /// nothing answers a creation; there is nothing to pass in because **a
    /// `GPUSampler` reports nothing but its `label`** — no filters, no address
    /// modes, no clamps — so a number chosen by the page could not be read back
    /// off the object anyway. [`PROBE_SAMPLER_DESC`](super::PROBE_SAMPLER_DESC)
    /// is chosen for what a browser can refuse instead, and its `lod_max` is the
    /// [`f32::MAX`] sentinel the replayer has to resolve.
    /// `crcbl.gpu.replayer.samplers` is the table the `GPUSampler` lands in, and
    /// a descriptor the browser would not have is reported through
    /// `Device::take_error`.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_sampler() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_sampler()),
            Err(_) => 0,
        })
    }
    /// Ask the page to make a bind-group layout on the device it opened.
    ///
    /// `1` when one [`CreateBindGroupLayout`](crate::Command::CreateBindGroupLayout)
    /// is on the stream; `0` on [`__crcbl_web_gpu_probe_sampler`]'s three
    /// conditions.
    ///
    /// **No `state` beside it and no arguments either**, exactly as its
    /// neighbour has none and for the same two separate reasons: nothing answers
    /// a creation, and **a `GPUBindGroupLayout` reports its `label` and nothing
    /// else** — not its entries, not their bindings, not their visibility — so a
    /// number chosen by the page could not be read back off the object.
    /// [`PROBE_BIND_GROUP_LAYOUT_DESC`](super::PROBE_BIND_GROUP_LAYOUT_DESC) is
    /// chosen for what a browser can *refuse* instead, and it carries four
    /// entries rather than one because this is the stream's first counted list
    /// of structs. `crcbl.gpu.replayer.bindGroupLayouts` is the table the
    /// `GPUBindGroupLayout` lands in, and a layout the browser would not have is
    /// reported through `Device::take_error`.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bind_group_layout() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_bind_group_layout()),
            Err(_) => 0,
        })
    }
    /// Ask the page to make a bind group on the device it opened.
    ///
    /// `1` when the frame — a layout, the resources it names, and the
    /// [`CreateBindGroup`](crate::Command::CreateBindGroup) itself — is on the
    /// stream; `0` on [`__crcbl_web_gpu_probe_bind_group_layout`]'s three
    /// conditions.
    ///
    /// **No `state` beside it and no arguments either**, exactly as its neighbours
    /// have none and for the same two reasons: nothing answers a creation, and a
    /// `GPUBindGroup` reports its `label` and nothing else — not its layout, not
    /// its entries — so a number chosen by the page could not be read back off the
    /// object. The descriptor is fixed in `crates/crcbl-webgpu/src/probe/resources.rs`.
    ///
    /// **What is new is that it encodes a whole *frame*.** A bind group binds a
    /// layout and resources that have to exist first, so this records six commands
    /// where its neighbours record one — and the last of them binds one handle
    /// into each of three resource tables, which is what puts the
    /// [`BindingResource`](crate::Command::CreateBindGroup) discriminant in front
    /// of a real device. `crcbl.gpu.replayer.bindGroups` is the table the
    /// `GPUBindGroup` lands in, and a descriptor the browser would not have is
    /// reported through `Device::take_error`.
    #[cfg_attr(target_arch = "wasm32", unsafe(no_mangle))]
    pub extern "C" fn __crcbl_web_gpu_probe_bind_group() -> u32 {
        PROBE.with(|probe| match probe.try_borrow_mut() {
            Ok(mut probe) => u32::from(probe.request_bind_group()),
            Err(_) => 0,
        })
    }
}

#[cfg(test)]
mod tests;
