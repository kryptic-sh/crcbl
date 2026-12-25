//! Bind-group layout entry constructors and element strides.

use crcbl_hal::{
    BindGroupLayoutEntry, BindingFlags, BindingKind, ImageViewType, SampleType, ShaderStages,
};

/// A uniform-buffer layout entry visible to `visibility`.
///
/// `dynamic` marks a block bound with a dynamic offset; it is the layout's
/// statement of what the shader's declaration uses, not a per-frame choice.
pub const fn uniform(
    binding: u32,
    visibility: ShaderStages,
    dynamic: bool,
) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        kind: BindingKind::UniformBuffer { dynamic },
        count: 1,
        flags: BindingFlags::empty(),
    }
}

/// A `uint` element's stride — the element of every counter, index and bitmask
/// buffer these compute passes declare.
pub const UINT_STRIDE: u32 = size_of::<u32>() as u32;

/// A storage-buffer layout entry visible to `visibility`. `read_only` is the
/// shader's own `StructuredBuffer` versus `RWStructuredBuffer`, so it is the
/// truth rather than a hint, and `stride` is the byte size of that buffer's
/// element type — `crcbl-vk` and `crcbl-dx12` both refuse a pipeline whose
/// shader disagrees.
pub const fn storage(
    binding: u32,
    visibility: ShaderStages,
    read_only: bool,
    stride: u32,
) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        kind: BindingKind::StorageBuffer {
            read_only,
            dynamic: false,
            stride,
        },
        count: 1,
        flags: BindingFlags::empty(),
    }
}

/// A 2D sampled-image layout entry of `sample_type` visible to `visibility`.
pub const fn sampled(
    binding: u32,
    visibility: ShaderStages,
    sample_type: SampleType,
) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        kind: BindingKind::SampledImage {
            view_type: ImageViewType::D2,
            sample_type,
        },
        count: 1,
        flags: BindingFlags::empty(),
    }
}

/// A filtering-sampler layout entry visible to `visibility`.
pub const fn sampler(binding: u32, visibility: ShaderStages) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility,
        kind: BindingKind::Sampler { comparison: false },
        count: 1,
        flags: BindingFlags::empty(),
    }
}
