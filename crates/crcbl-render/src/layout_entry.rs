//! Compute-stage bind-group layout entry constructors and element strides.

use crcbl_hal::{BindGroupLayoutEntry, BindingFlags, BindingKind, ShaderStages};

/// A uniform-buffer layout entry for the compute stage.
///
/// Shared with [`crate::light_grid`], which builds a compute pass on exactly
/// these terms: one uniform block of parameters and a handful of storage
/// buffers, in the shader's declaration order.
pub const fn uniform(binding: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::UniformBuffer { dynamic: false },
        count: 1,
        flags: BindingFlags::empty(),
    }
}

/// A `uint` element's stride — the element of every counter, index and bitmask
/// buffer these compute passes declare.
pub const UINT_STRIDE: u32 = size_of::<u32>() as u32;

/// A storage-buffer layout entry for the compute stage. `read_only` is the
/// shader's own `StructuredBuffer` versus `RWStructuredBuffer`, so it is the
/// truth rather than a hint, and `stride` is the byte size of that buffer's
/// element type — `crcbl-vk` and `crcbl-dx12` both refuse a pipeline whose
/// shader disagrees.
pub const fn storage(binding: u32, read_only: bool, stride: u32) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::COMPUTE,
        kind: BindingKind::StorageBuffer {
            read_only,
            dynamic: false,
            stride,
        },
        count: 1,
        flags: BindingFlags::empty(),
    }
}
