//! Bind-group layouts, descriptor bindings, and pipeline layouts.

use crate::{
    BackendKind,
    DeviceCaps,
    Features,
    Format,
    HalError,
    ImageViewHandle,
    ImageViewType,
    Limits,
    SamplerHandle,
    ShaderStages,
    resource::BufferHandle,
};

use super::BindGroupLayoutHandle;
#[cfg(doc)]
use super::ComputePipelineDesc;

/// What a sampled image's texels mean to the shader that reads them.
///
/// Carried on [`BindingKind::SampledImage`] for the same reason
/// [`view_type`](BindingKind::SampledImage::view_type) is: WebGPU puts it in the
/// *layout*. `wgpu::BindingType::Texture` has a `sample_type`, a depth-format
/// texture is only bindable as [`Depth`](SampleType::Depth), and a layout that
/// says otherwise is refused at pipeline creation. Vulkan, Metal and D3D12 take
/// the interpretation off the view's format and ignore this — each backend's
/// conversion says where it drops it.
///
/// Three variants and not five: integer and multisampled sampled images are
/// things no shader in this engine declares, and a variant nothing constructs is
/// a variant no backend's mapping was ever checked against.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SampleType {
    /// Ordinary filterable colour texels — a `Texture2D<float4>`.
    #[default]
    Float,
    /// Float texels a hardware filter cannot blend: WebGPU's
    /// `'unfilterable-float'`.
    ///
    /// **A format's filterability is not the shader's choice, and WebGPU checks
    /// it at bind time.** `r32float`, `rg32float` and `rgba32float` are
    /// unfilterable without the `float32-filterable` feature, and a view of one
    /// handed to a slot declaring [`Float`](SampleType::Float) is refused —
    /// "None of the supported sample types (UnfilterableFloat) ... match the
    /// expected sample types (Float)" — however the shader goes on to read it.
    /// A slot of this kind may be read by `Load`/`textureLoad` and by a
    /// non-filtering sampler, and by nothing else.
    ///
    /// The other three backends take the interpretation off the view's format
    /// and ignore this exactly as they ignore [`Float`](SampleType::Float).
    UnfilterableFloat,
    /// A depth texture: HLSL's `Texture2D<float>`, WGSL's `texture_depth_2d`.
    /// WebGPU binds a depth-format view through nothing else, so this is the
    /// slot for every depth read, however the shader goes on to read it.
    ///
    /// **Fetched, with no sampler at all** — `Load`/`textureLoad`, as the SSAO
    /// pass reads its depth. Nothing else is owed; the layout carries no
    /// sampler beside it.
    ///
    /// **Through a comparison sampler** — beside a `SamplerComparisonState`,
    /// as a shadow lookup reads it. Then the [`BindingKind::Sampler`] filtering
    /// it must set its `comparison` flag, and the sampler object bound into
    /// that slot must carry a
    /// [`SamplerDesc::compare`](crate::SamplerDesc::compare) — the layout says
    /// what the shader declared, the descriptor says what the hardware does, and
    /// WebGPU checks the pair.
    Depth,
}

/// What kind of resource a binding slot holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BindingKind {
    /// A uniform buffer.
    UniformBuffer {
        /// Whether the binding takes a dynamic offset at bind time.
        ///
        /// The substitute for push constants where there are none: WebGPU has
        /// no root
        /// constants, so per-draw data becomes a dynamic offset into one large
        /// uniform buffer.
        dynamic: bool,
    },
    /// A storage buffer.
    StorageBuffer {
        /// Whether the shader only reads it. Read-only lets a backend place it
        /// more cheaply and lets the graph merge more barriers.
        ///
        /// `false` also constrains which buffers may fill the slot: every one
        /// must be in
        /// [`MemoryLocation::DeviceLocal`](crate::MemoryLocation::DeviceLocal),
        /// because D3D12 has no unordered access view of a host-visible
        /// resource. [`MemoryLocation`](crate::MemoryLocation) states the rule
        /// and the mechanism; `create_bind_group` is where it is enforced.
        read_only: bool,
        /// Whether the binding takes a dynamic offset at bind time.
        dynamic: bool,
        /// Bytes per element of the array the shader declares — `sizeof(T)`
        /// for a `StructuredBuffer<T>`, SPIR-V's `ArrayStride` on the runtime
        /// array inside the block.
        ///
        /// **D3D12 is the backend that needs it**: a structured buffer's
        /// shader resource and unordered access views carry
        /// `StructureByteStride`, and a driver addresses elements by it — a
        /// view without it aliases every element onto the first on hardware.
        /// Vulkan, Metal and WebGPU address a storage buffer by the shader's
        /// own layout and do not consume the figure.
        ///
        /// It is **checked** wherever a backend compiles an artifact that
        /// states it, so a wrong number is a refused pipeline rather than a
        /// wrong picture on one GPU: `crcbl-vk` against the SPIR-V's
        /// `ArrayStride`, `crcbl-dx12` against the DXIL's structured-buffer
        /// metadata. That is
        /// [`ComputePipelineDesc::workgroup_size`]'s arrangement turned round —
        /// a number one backend needs, carried by the seam, and held to the
        /// shader by the backends that can read it.
        ///
        /// It is also a fact about the bytes a caller writes, which the engine
        /// writes once for every backend: two targets disagreeing about it
        /// would already be wrong data on one of them.
        ///
        /// Never zero; `BindGroupLayoutDesc::check_entries` refuses it.
        stride: u32,
    },
    /// A sampled image.
    SampledImage {
        /// Dimensionality the shader declares for it — the `D2` of a
        /// `Texture2D`, the `D2Array` of a `Texture2DArray`.
        ///
        /// Carried here rather than read off the bound view because WebGPU puts
        /// it in the *layout*: `wgpu::BindingType::Texture` has a
        /// `view_dimension`, and a layout that says `D2` while the view is
        /// `D2Array` is refused at pipeline creation, not at bind time. Vulkan,
        /// Metal and D3D12 all take it from the view instead and ignore this,
        /// which each backend's conversion says where it drops it.
        ///
        /// It must match the view every [`BindingResource::ImageView`] filling
        /// this slot was created with — see
        /// [`ImageViewDesc::view_type`](crate::ImageViewDesc::view_type).
        view_type: ImageViewType,
        /// How the shader reads the texels — see [`SampleType`].
        ///
        /// It must match the format every [`BindingResource::ImageView`] filling
        /// this slot was created with: [`SampleType::Depth`] takes a depth
        /// format and nothing else.
        sample_type: SampleType,
    },
    /// A read/write storage image.
    StorageImage {
        /// Whether the shader only reads it.
        read_only: bool,
        /// Dimensionality the shader declares for it — the `D2` of a
        /// `RWTexture2D`, the `D2Array` of a `RWTexture2DArray`.
        ///
        /// Carried here rather than read off the bound view because WebGPU puts
        /// it in the *layout*: `GPUStorageTextureBindingLayout` has a
        /// `viewDimension`, and a layout that says `D2` while the view is
        /// `D2Array` is refused at pipeline creation, not at bind time. Vulkan,
        /// Metal and D3D12 all take it from the view instead and ignore this,
        /// which each backend's conversion says where it drops it.
        ///
        /// It must match the view every [`BindingResource::ImageView`] filling
        /// this slot was created with — see
        /// [`ImageViewDesc::view_type`](crate::ImageViewDesc::view_type).
        view_type: ImageViewType,
        /// Texel format the shader declares for it — the `float4` of an
        /// `RWTexture2D<float4>` narrowed to the one format it writes.
        ///
        /// Here for the same reason, and it is the field the capability turned
        /// on: `GPUStorageTextureBindingLayout.format` is a **required** member
        /// with no default, so without it there is no storage-texture layout
        /// WebGPU can be asked for at all. Vulkan, Metal and D3D12 take the
        /// format off the bound view's own descriptor and ignore this, each
        /// saying so at the arm that drops it.
        ///
        /// It must match the format every [`BindingResource::ImageView`] filling
        /// this slot was created with — see
        /// [`ImageViewDesc::format`](crate::ImageViewDesc::format).
        ///
        /// **Not every [`Format`] is legal here on every backend.** WebGPU's
        /// storage-texture format list is a short one — no sRGB encoding, no
        /// depth or stencil format, no block-compressed format — so
        /// `crcbl-webgpu` refuses the rest by name at layout creation rather
        /// than letting the browser raise a validation error against a handle
        /// that already exists.
        format: Format,
    },
    /// A sampler, separate from the image it filters.
    ///
    /// Separate samplers rather than combined image-samplers: the bindless
    /// model wants one big image array and a handful of samplers, not a
    /// combinatorial product of the two, and DX12/WebGPU have no combined type
    /// at all.
    Sampler {
        /// Whether the shader declared it as a comparison sampler — HLSL's
        /// `SamplerComparisonState`, WGSL's `sampler_comparison` — rather than
        /// an ordinary filtering one.
        ///
        /// Here for the same reason [`SampleType`] is: WebGPU puts it in the
        /// layout, as `wgpu::SamplerBindingType::Comparison`, and refuses a
        /// comparison sampler bound through a `Filtering` slot. The other three
        /// backends take it off the sampler object — which carries
        /// [`SamplerDesc::compare`](crate::SamplerDesc::compare) — and ignore
        /// this, saying so at the arm that drops it.
        ///
        /// The two must agree: a `true` here filtering a sampler created with
        /// `compare: None` is a layout describing a sampler that does not exist.
        comparison: bool,
    },
}

bitflags::bitflags! {
    /// Descriptor-indexing behaviour for one binding.
    ///
    /// All three require [`Features::DESCRIPTOR_INDEXING`](crate::Features::DESCRIPTOR_INDEXING).
    /// A backend without it must reject a layout that sets any of them rather than
    /// silently ignoring it — a bindless array quietly downgraded to a fixed
    /// one reads garbage at index 4097.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct BindingFlags: u32 {
        /// Not every descriptor in the array has to be written before use, as
        /// long as the shader does not read the unwritten ones.
        const PARTIALLY_BOUND = 1 << 0;
        /// Descriptors may be written while command buffers referencing the set
        /// are pending — the flag that removes per-object descriptor updates
        /// from the frame loop.
        const UPDATE_AFTER_BIND = 1 << 1;
        /// The array's length is chosen when the bind group is created, up to
        /// the layout's `count`. Only legal on the last binding of a layout.
        const VARIABLE_COUNT = 1 << 2;
    }
}

/// One binding slot in a bind-group layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindGroupLayoutEntry {
    /// Binding number, matching the shader's `[[binding(n)]]`.
    pub binding: u32,
    /// Stages that may access it.
    pub visibility: ShaderStages,
    /// What it holds.
    pub kind: BindingKind,
    /// Array length. `1` for a scalar binding; larger for an array; combined
    /// with [`BindingFlags::VARIABLE_COUNT`] for a bindless array, where it is
    /// the upper bound. Zero is rejected: a binding holding no descriptors is
    /// one no shader can index.
    ///
    /// [`u32::MAX`] is the sentinel for **"as many as this device can"**, not a
    /// request for 4 294 967 295 descriptors — it is the number the portable
    /// bindless declaration is written with, because the caller cannot know a
    /// device's ceiling before it opens one. Every backend resolves it through
    /// [`resolved_count`](BindGroupLayoutEntry::resolved_count), and it is the
    /// one value exempt from the
    /// [`max_bindless_descriptors`](Limits::max_bindless_descriptors) check in
    /// [`BindGroupLayoutDesc::check_entries`].
    pub count: u32,
    /// Descriptor-indexing behaviour.
    pub flags: BindingFlags,
}

impl BindGroupLayoutEntry {
    /// The descriptor count this binding is actually created with.
    ///
    /// Resolves the [`count`](Self::count) sentinel: [`u32::MAX`] becomes the
    /// device's own
    /// [`max_bindless_descriptors`](Limits::max_bindless_descriptors), and any
    /// other count is left alone. The floor of one is what keeps a device
    /// reporting no bindless descriptors at all from turning the sentinel into
    /// a zero-length array, which is a layout no backend will create.
    #[must_use]
    pub fn resolved_count(&self, limits: &Limits) -> u32 {
        if self.count == u32::MAX {
            limits.max_bindless_descriptors.max(1)
        } else {
            self.count
        }
    }
}

/// Creation parameters for a bind-group layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindGroupLayoutDesc<'a> {
    /// Debug name; see [`BufferDesc::label`](crate::BufferDesc::label).
    pub label: Option<&'a str>,
    /// Binding slots.
    ///
    /// Order is free **except** for a slot carrying
    /// [`BindingFlags::VARIABLE_COUNT`], which must be both the last element of
    /// this slice *and* the highest [`binding`](BindGroupLayoutEntry::binding)
    /// number in it. Vulkan's rule is the second half — a runtime-sized array
    /// is only legal on the highest-numbered binding of a set — and backends
    /// check the first half too, because a `VARIABLE_COUNT` entry that is
    /// highest-numbered but not last would make every "the variable binding is
    /// `entries.last()`" reading in a backend silently wrong. Violating either
    /// is [`HalError::InvalidDescriptor`].
    ///
    /// Duplicate binding numbers are rejected.
    ///
    /// [`check_entries`](BindGroupLayoutDesc::check_entries) is where all of
    /// that is enforced, once, for every backend.
    pub entries: &'a [BindGroupLayoutEntry],
}

impl BindGroupLayoutDesc<'_> {
    /// Checks [`entries`](Self::entries) against the rules that field states
    /// and against what the device can actually express.
    ///
    /// **Every backend calls this**, and none of them states the rules again.
    /// Each used to write them out for itself, and they drifted apart on which
    /// rules were present at all and on what the refusal said — so a layout
    /// that failed by name on one backend was silently built on another. That
    /// is duplicated *knowledge*: one change to the rule has to alter every
    /// enforcement of it, which is what makes this a seam function rather than
    /// a helper.
    ///
    /// A backend still refuses what only *it* cannot express, and those checks
    /// stay where they are: D3D12's root descriptors take one GPU address, so
    /// an array of dynamic-offset buffers is refused in `crcbl-dx12`; Metal
    /// binds flat argument tables of a fixed size, so `crcbl-mtl` bounds a
    /// layout by them and refuses every [`BindingFlags`] outright.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`], naming the binding, for a
    /// [`count`](BindGroupLayoutEntry::count) of zero, a binding number
    /// declared twice, a [`BindingFlags::VARIABLE_COUNT`] entry that is not
    /// both last and highest-numbered, or an explicit count above
    /// [`Limits::max_bindless_descriptors`] — which the `u32::MAX` sentinel is
    /// exempt from, being a request to clamp rather than an over-large one.
    ///
    /// [`HalError::Unsupported`] when the device lacks
    /// [`Features::DESCRIPTOR_INDEXING`] and an entry sets any
    /// [`BindingFlags`], or when an entry's
    /// [`visibility`](BindGroupLayoutEntry::visibility) names a stage the
    /// device does not report — see
    /// [`ShaderStages::check_supported`](crate::ShaderStages::check_supported).
    pub fn check_entries(&self, caps: &DeviceCaps, backend: BackendKind) -> Result<(), HalError> {
        let indexing = caps.features.contains(Features::DESCRIPTOR_INDEXING);
        for (index, entry) in self.entries.iter().enumerate() {
            // Before the driver sees it. `VK_SHADER_STAGE_MESH_BIT_EXT` in a
            // set layout on a device without `meshShader` is a validation error
            // that arrives from `vkCreateDescriptorSetLayout` naming neither
            // the binding it came from nor the capability that is missing.
            entry.visibility.check_supported(caps.features, backend)?;
            if entry.count == 0 {
                return Err(HalError::InvalidDescriptor(format!(
                    "binding {} has count 0; a binding must hold at least one descriptor",
                    entry.binding
                )));
            }
            if matches!(entry.kind, BindingKind::StorageBuffer { stride: 0, .. }) {
                return Err(HalError::InvalidDescriptor(format!(
                    "binding {} is a storage buffer with a stride of 0; a storage buffer's \
                     stride is the byte size of one element of the array the shader declares",
                    entry.binding
                )));
            }
            if self.entries[..index]
                .iter()
                .any(|earlier| earlier.binding == entry.binding)
            {
                return Err(HalError::InvalidDescriptor(format!(
                    "binding {} is declared twice in one bind group layout",
                    entry.binding
                )));
            }
            if !entry.flags.is_empty() && !indexing {
                // [`BindingFlags`] is explicit that this must be loud: "a
                // bindless array quietly downgraded to a fixed one reads
                // garbage at index 4097."
                return Err(HalError::Unsupported {
                    backend,
                    what: "descriptor-indexing flags on a device without DESCRIPTOR_INDEXING",
                });
            }
            if entry.flags.contains(BindingFlags::VARIABLE_COUNT) {
                // Both halves, and each says which one it is: a layout that
                // breaks one is not the same caller bug as one that breaks the
                // other, and the reader has to know which to move.
                if index + 1 != self.entries.len() {
                    return Err(HalError::InvalidDescriptor(format!(
                        "binding {} sets VARIABLE_COUNT but is not the last entry of its layout; \
                         every \"the variable binding is `entries.last()`\" reading in a backend \
                         depends on it being last",
                        entry.binding
                    )));
                }
                if self
                    .entries
                    .iter()
                    .any(|other| other.binding > entry.binding)
                {
                    return Err(HalError::InvalidDescriptor(format!(
                        "binding {} sets VARIABLE_COUNT but is not the highest-numbered binding of \
                         its layout; a runtime-sized array is only legal on the highest-numbered \
                         binding of a set",
                        entry.binding
                    )));
                }
            }
            // `u32::MAX` is exempt: it is a request to clamp, not a request for
            // four billion descriptors, and checking it here rejected the one
            // shape the bindless model is written in — found by `crcbl-vk`'s
            // e2e suite on radv, where the ceiling is 8 388 606 and the
            // sentinel is larger. See `BindGroupLayoutEntry::resolved_count`.
            if indexing
                && entry.count != u32::MAX
                && entry.count > 1
                && entry.count > caps.limits.max_bindless_descriptors.max(1)
            {
                return Err(HalError::InvalidDescriptor(format!(
                    "binding {} asks for {} descriptors but max_bindless_descriptors is {}",
                    entry.binding, entry.count, caps.limits.max_bindless_descriptors
                )));
            }
        }
        Ok(())
    }
}

/// Storage-buffer bindings one shader stage may use on the **least capable**
/// target this engine ships to.
///
/// WebGPU's default limits fix `maxStorageBuffersPerShaderStage` at 8, and a
/// browser is entitled to offer no more. Real implementations at or near the
/// floor are ordinary rather than exotic: SwiftShader — which is what every CI
/// runner without a GPU runs — reports 10, and a desktop RDNA-3 reports 16, so a
/// pass written against the hardware in front of the author compiles there and
/// is refused everywhere it matters.
///
/// **The limit is per stage and per pipeline layout, not per bind group.** It is
/// validated at `createPipelineLayout` as a sum over every bind group layout in
/// the layout, so splitting an over-budget set across two groups does not help —
/// tried, and refused with the identical message. What has to come down is the
/// number of bindings, which is why the GPU-driven passes pack several tables
/// into one buffer.
///
/// [`check_portable_storage_buffers`] is the check; this is the number it checks
/// against.
pub const PORTABLE_STORAGE_BUFFERS_PER_STAGE: u32 = 8;

/// Refuses a pipeline layout that would use more than
/// [`PORTABLE_STORAGE_BUFFERS_PER_STAGE`] storage buffers in any one stage.
///
/// **Nothing below the seam notices this until a device does.**
/// [`BindGroupLayoutDesc::check_entries`] counts nothing per stage and
/// [`Limits`] has no such field, so before this existed the first thing that
/// objected was a backend refusing a pipeline layout at runtime — on a browser,
/// or on a software adapter, which is to say on somebody else's machine. This
/// turns that into a failure where the layout is written.
///
/// `layouts` is every bind group layout of one pipeline layout, in set order,
/// because the limit sums across them.
///
/// # What is counted, and what is not
///
/// Only [`ShaderStages::ALL`] — vertex, fragment and compute — because those are
/// the stages WebGPU has. A binding visible only to
/// [`ShaderStages::MESH`](crate::ShaderStages::MESH) or
/// [`TASK`](crate::ShaderStages::TASK) is on a pipeline that needs
/// [`Features::MESH_SHADER`](crate::Features::MESH_SHADER), which no WebGPU
/// device reports, so it is not measured against a WebGPU limit. That is the
/// whole of the exemption: a binding those stages share with the fragment stage
/// still counts in the fragment stage.
///
/// [`BindGroupLayoutEntry::count`] is counted, not the number of entries: an
/// array of `n` storage buffers takes `n` of the budget, and the
/// [`u32::MAX`](u32::MAX) bindless sentinel therefore fails here — which is
/// correct, since a bindless storage array is not something the guaranteed limit
/// can hold.
///
/// # Errors
///
/// [`HalError::InvalidDescriptor`], naming the layout, the stage and both
/// numbers.
pub fn check_portable_storage_buffers(
    label: Option<&str>,
    layouts: &[&BindGroupLayoutDesc<'_>],
) -> Result<(), HalError> {
    for (stage, name) in [
        (ShaderStages::VERTEX, "vertex"),
        (ShaderStages::FRAGMENT, "fragment"),
        (ShaderStages::COMPUTE, "compute"),
    ] {
        let used = layouts
            .iter()
            .flat_map(|layout| layout.entries.iter())
            .filter(|entry| {
                matches!(entry.kind, BindingKind::StorageBuffer { .. })
                    && entry.visibility.contains(stage)
            })
            .fold(0u32, |total, entry| total.saturating_add(entry.count));
        if used > PORTABLE_STORAGE_BUFFERS_PER_STAGE {
            return Err(HalError::InvalidDescriptor(format!(
                "pipeline layout {} binds {used} storage buffers in the {name} stage, and a \
                 WebGPU device guarantees only {PORTABLE_STORAGE_BUFFERS_PER_STAGE}; the limit is \
                 a sum over every bind group layout in one pipeline layout, so splitting them \
                 across groups does not help — pack the data into fewer buffers instead",
                label.unwrap_or("<unlabelled>"),
            )));
        }
    }
    Ok(())
}

/// A resource being bound into a slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingResource {
    /// A buffer range.
    Buffer {
        /// Buffer to bind.
        buffer: BufferHandle,
        /// Offset in bytes, respecting the relevant
        /// `min_*_buffer_offset_alignment` limit.
        offset: u64,
        /// Length in bytes. [`u64::MAX`] means "to the end of the buffer".
        size: u64,
    },
    /// An image view. The view's layout at use time is the graph's
    /// responsibility, not the bind group's.
    ImageView(ImageViewHandle),
    /// A sampler.
    Sampler(SamplerHandle),
}

impl BindingResource {
    /// Sentinel for [`BindingResource::Buffer::size`] meaning "to the end".
    pub const WHOLE_BUFFER: u64 = u64::MAX;

    /// Binds a whole buffer.
    #[must_use]
    pub const fn whole_buffer(buffer: BufferHandle) -> Self {
        Self::Buffer {
            buffer,
            offset: 0,
            size: Self::WHOLE_BUFFER,
        }
    }
}

/// One resource assignment in a bind group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindGroupEntry {
    /// Binding number this fills.
    pub binding: u32,
    /// Index within the binding's array; `0` for a scalar binding. This is the
    /// bindless write path: one entry per texture slot updated.
    pub array_index: u32,
    /// What to bind.
    pub resource: BindingResource,
}

/// Creation parameters for a bind group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BindGroupDesc<'a> {
    /// Debug name; see [`BufferDesc::label`](crate::BufferDesc::label).
    pub label: Option<&'a str>,
    /// Layout this group conforms to.
    pub layout: BindGroupLayoutHandle,
    /// Assignments. With [`BindingFlags::PARTIALLY_BOUND`] this may cover only
    /// part of an array.
    pub entries: &'a [BindGroupEntry],
    /// Variable descriptor count. Required when the layout includes a
    /// binding with [`BindingFlags::VARIABLE_COUNT`]; tells the backend how
    /// many array elements the caller is *using* (which cannot exceed the
    /// layout's [`BindGroupLayoutEntry::count`] ceiling). `None` means
    /// "infer from entries", which matches the behaviour before this field
    /// existed and is safe for fixed-size arrays.
    pub variable_count: Option<u32>,
}

/// Checks one buffer binding's own offset against the alignment the slot it
/// fills requires.
///
/// **Every backend calls this**, for
/// [`BindGroupLayoutDesc::check_entries`]'s reason. The rule is the seam's:
/// [`Limits`] says outright that
/// [`min_uniform_buffer_offset_alignment`](Limits::min_uniform_buffer_offset_alignment)
/// and
/// [`min_storage_buffer_offset_alignment`](Limits::min_storage_buffer_offset_alignment)
/// are "alignments a binding offset must be a multiple of" rather than
/// ceilings, and a rule stated at the seam and enforced in one backend is a
/// rule that holds on one backend. Before this lived here, a misaligned offset
/// reached the driver as `VUID-VkWriteDescriptorSet-descriptorType-00327` — a
/// validation message naming a descriptor type rather than the caller's
/// binding, and only with the layers loaded.
///
/// An alignment of `1` accepts every offset, which is what a device reporting
/// no requirement means.
///
/// # A slot holding no buffer carries no rule
///
/// Sampled images, storage images and samplers take no offset, so they are
/// accepted. Callers reach here only for a [`BindingResource::Buffer`] that has
/// already been held to a buffer slot, so that arm is a default rather than a
/// decision. [`check_dynamic_offsets`] falls back the other way and says why.
///
/// # Errors
///
/// [`HalError::InvalidDescriptor`], naming the binding, the offset, the
/// alignment and the kind of slot it came from.
pub fn check_binding_offset_alignment(
    limits: &Limits,
    kind: BindingKind,
    binding: u32,
    offset: u64,
) -> Result<(), HalError> {
    let alignment = match kind {
        BindingKind::UniformBuffer { .. } => limits.min_uniform_buffer_offset_alignment,
        BindingKind::StorageBuffer { .. } => limits.min_storage_buffer_offset_alignment,
        _ => 1,
    };
    if alignment > 1 && !offset.is_multiple_of(alignment) {
        return Err(HalError::InvalidDescriptor(format!(
            "binding {binding}'s buffer offset {offset} is not a multiple of this device's \
             {alignment}-byte alignment for {kind:?}"
        )));
    }
    Ok(())
}

/// Checks the dynamic offsets a bind names against the layout that declared the
/// slots they fill.
///
/// The other half of [`check_binding_offset_alignment`]: a dynamic offset is
/// added to the descriptor's own offset before the shader sees it, so it has to
/// satisfy the same alignment, and it arrives at
/// [`bind_group`](crate::CommandEncoder::bind_group) rather than at bind-group
/// creation. Vulkan reports a violation as
/// `VUID-vkCmdBindDescriptorSets-pDynamicOffsets-01971`, which is the same
/// diagnostic problem the static rule has.
///
/// `dynamic` is the layout's **own** dynamic-offset bindings — those declaring
/// [`BindingKind::UniformBuffer`] or [`BindingKind::StorageBuffer`] with
/// `dynamic: true` — sorted by binding number, because
/// [`bind_group`](crate::CommandEncoder::bind_group) states that
/// `dynamic_offsets` is positional and in binding order. Pure, so the alignment
/// policy has a unit test rather than a GPU.
///
/// # Why the fallback arm differs from the static check's
///
/// A slot in `dynamic` is a buffer slot by construction: the caller filtered it
/// out of the layout on exactly that predicate. So the arm that is not uniform
/// is a storage buffer, and it takes the storage alignment — where
/// [`check_binding_offset_alignment`] walks a slice that legitimately holds
/// image and sampler slots and treats an unknown kind as carrying no rule. An
/// entry of some other kind reaching here is a caller that filtered wrong, and
/// checking it against an alignment is a stricter answer than waving it
/// through.
///
/// # Errors
///
/// [`HalError::InvalidDescriptor`] when the number of offsets does not match
/// the number of dynamic-offset bindings — the count is what makes the
/// positional mapping meaningful, and one too few silently shifts every later
/// offset onto the wrong slot — or when an offset is not a multiple of its
/// binding's alignment.
pub fn check_dynamic_offsets(
    limits: &Limits,
    dynamic: &[BindGroupLayoutEntry],
    offsets: &[u32],
) -> Result<(), HalError> {
    if offsets.len() != dynamic.len() {
        return Err(HalError::InvalidDescriptor(format!(
            "bind_group was given {} dynamic offset(s) but the layout declares {} \
             dynamic-offset binding(s)",
            offsets.len(),
            dynamic.len()
        )));
    }
    for (entry, offset) in dynamic.iter().zip(offsets) {
        let alignment = match entry.kind {
            BindingKind::UniformBuffer { .. } => limits.min_uniform_buffer_offset_alignment,
            _ => limits.min_storage_buffer_offset_alignment,
        };
        if alignment > 1 && !u64::from(*offset).is_multiple_of(alignment) {
            return Err(HalError::InvalidDescriptor(format!(
                "dynamic offset {offset} for binding {} is not a multiple of this device's \
                 {alignment}-byte alignment",
                entry.binding
            )));
        }
    }
    Ok(())
}

/// A push-constant / root-constant range.
///
/// Requires [`Features::PUSH_CONSTANTS`](crate::Features::PUSH_CONSTANTS).
///
/// # WebGPU has none — an obligation, not a footnote
///
/// WebGPU has no push constants at all, so a backend on it **must** report
/// [`Features::PUSH_CONSTANTS`](crate::Features::PUSH_CONSTANTS) absent and
/// `max_push_constant_size` as `0`, and **must** fail
/// [`PipelineLayoutDesc::push_constants`] loudly at layout creation rather than
/// accepting the layout and dropping every
/// [`CommandEncoder::push_constants`](crate::CommandEncoder::push_constants)
/// silently. The renderer's substitute is a dynamic-offset uniform buffer — see
/// [`BindingKind::UniformBuffer`] — which is a *data-layout* decision the
/// renderer makes up front, not something a backend can paper over per draw.
/// That is why push constants are deliberately not part of
/// [`Features::GPU_DRIVEN`](crate::Features::GPU_DRIVEN).
///
/// # Decision: the name stays
///
/// The seam's design review flagged "push constant" as Vulkan vocabulary. It is
/// also DX12's concept under the name *root constants* and Metal's under
/// `setBytes`, so it is the common cross-API term rather than a vk-only one —
/// and renaming it would not close the real gap, which is that WebGPU lacks the
/// feature entirely. That gap is a **capability fact**, and it belongs in
/// [`DeviceCaps`] where a backend declares it and a caller
/// branches on it, not in the name of a type that three of four backends
/// implement natively.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PushConstantRange {
    /// Stages that read it.
    pub stages: ShaderStages,
    /// Byte offset within the push-constant block.
    pub offset: u32,
    /// Byte size, bounded by
    /// [`Limits::max_push_constant_size`].
    pub size: u32,
}

/// Creation parameters for a pipeline layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PipelineLayoutDesc<'a> {
    /// Debug name; see [`BufferDesc::label`](crate::BufferDesc::label).
    pub label: Option<&'a str>,
    /// Bind-group layouts, in set order.
    pub bind_group_layouts: &'a [BindGroupLayoutHandle],
    /// Push-constant range, if any.
    pub push_constants: Option<PushConstantRange>,
}
