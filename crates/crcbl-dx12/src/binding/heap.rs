//! Shader-visible descriptor heaps and per-group block allocation.

#[cfg(doc)]
use crcbl_hal::BindingFlags;
use crcbl_hal::{
    BindGroupDesc,
    HalError,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BUFFER_SRV,
    D3D12_BUFFER_SRV_FLAG_RAW,
    D3D12_CPU_DESCRIPTOR_HANDLE,
    D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
    D3D12_DESCRIPTOR_HEAP_DESC,
    D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
    D3D12_DESCRIPTOR_HEAP_TYPE,
    D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
    D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,
    D3D12_GPU_DESCRIPTOR_HANDLE,
    D3D12_SHADER_RESOURCE_VIEW_DESC,
    D3D12_SHADER_RESOURCE_VIEW_DESC_0,
    D3D12_SRV_DIMENSION_BUFFER,
    ID3D12DescriptorHeap,
    ID3D12Device,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_TYPELESS;

use super::{
    BindGroupLayoutRecord,
    BindGroupRecord,
    Block,
    SAMPLER_DESCRIPTORS,
    VIEW_DESCRIPTORS,
};

/// One shader-visible heap and the blocks handed out of it.
#[derive(Debug)]
pub(super) struct VisibleHeap {
    kind: D3D12_DESCRIPTOR_HEAP_TYPE,
    capacity: u32,
    /// Created on the first allocation, so a device that never makes a bind
    /// group never allocates a heap.
    heap: Option<ID3D12DescriptorHeap>,
    pub(super) stride: usize,
    pub(super) cpu_base: usize,
    pub(super) gpu_base: u64,
    issued: u32,
    /// Freed blocks, reused only at exactly their own size. See [`crate::binding`].
    recycled: Vec<Block>,
}

impl VisibleHeap {
    pub(super) const fn new(kind: D3D12_DESCRIPTOR_HEAP_TYPE, capacity: u32) -> Self {
        Self {
            kind,
            capacity,
            heap: None,
            stride: 0,
            cpu_base: 0,
            gpu_base: 0,
            issued: 0,
            recycled: Vec::new(),
        }
    }

    /// Takes a block of `count` descriptors, creating the heap if this is the
    /// first.
    fn allocate(&mut self, device: &ID3D12Device, count: u32) -> Result<Block, HalError> {
        self.ensure(device)?;
        self.take(count)
    }

    /// The allocation itself, with no device in it.
    ///
    /// Split out so the arithmetic is testable: a block that overlapped a live
    /// one is a descriptor two bind groups share, which D3D12 never reports and
    /// which this backend has no other way to see.
    pub(super) fn take(&mut self, count: u32) -> Result<Block, HalError> {
        if let Some(index) = self.recycled.iter().position(|block| block.count == count) {
            return Ok(self.recycled.swap_remove(index));
        }
        let start = self.issued;
        if count > self.capacity - start {
            return Err(HalError::OutOfDeviceMemory);
        }
        self.issued = start + count;
        Ok(Block { start, count })
    }

    pub(super) fn free(&mut self, block: Block) {
        self.recycled.push(block);
    }

    /// Creates the heap, once.
    fn ensure(&mut self, device: &ID3D12Device) -> Result<(), HalError> {
        if self.heap.is_some() {
            return Ok(());
        }
        let desc = D3D12_DESCRIPTOR_HEAP_DESC {
            Type: self.kind,
            NumDescriptors: self.capacity,
            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
            // Node zero, as everywhere else in this crate: the seam has no
            // multi-adapter vocabulary.
            NodeMask: 0,
        };
        // SAFETY: `desc` is a live, fully initialised descriptor borrowed for
        // the call, and `ID3D12DescriptorHeap` is the IID asked for, so the call
        // either writes that interface or fails.
        let heap: ID3D12DescriptorHeap =
            unsafe { device.CreateDescriptorHeap(&desc) }.map_err(|error| {
                HalError::Backend(format!(
                    "CreateDescriptorHeap({:?}, shader-visible, {} descriptors) failed: {error}",
                    self.kind, self.capacity
                ))
            })?;
        // SAFETY: `heap` is the interface the call just returned and `device` is
        // live. All three report values the driver guarantees are stable for the
        // heap's lifetime, which is what makes caching them sound.
        unsafe {
            self.stride = device.GetDescriptorHandleIncrementSize(self.kind) as usize;
            self.cpu_base = heap.GetCPUDescriptorHandleForHeapStart().ptr;
            self.gpu_base = heap.GetGPUDescriptorHandleForHeapStart().ptr;
        }
        self.heap = Some(heap);
        Ok(())
    }

    /// The CPU address of one descriptor in a block.
    pub(super) fn cpu(&self, block: Block, index: u32) -> D3D12_CPU_DESCRIPTOR_HANDLE {
        D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: self.cpu_base + (block.start + index) as usize * self.stride,
        }
    }

    /// The GPU address a descriptor table is bound at.
    pub(super) fn gpu(&self, block: Block) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: self.gpu_base + u64::from(block.start) * self.stride as u64,
        }
    }
}

/// The shader-visible heaps a device binds.
#[derive(Debug)]
pub struct VisibleHeaps {
    pub(super) views: VisibleHeap,
    pub(super) samplers: VisibleHeap,
}

impl VisibleHeaps {
    pub const fn new() -> Self {
        Self {
            views: VisibleHeap::new(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, VIEW_DESCRIPTORS),
            samplers: VisibleHeap::new(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, SAMPLER_DESCRIPTORS),
        }
    }

    /// Every heap that exists, in the order `SetDescriptorHeaps` takes them.
    ///
    /// A heap that was never created is absent rather than null: the call
    /// rejects a null entry, and a device that has bound no sampler yet has no
    /// sampler heap.
    pub fn bound(&self) -> Vec<Option<ID3D12DescriptorHeap>> {
        [self.views.heap.clone(), self.samplers.heap.clone()]
            .into_iter()
            .flatten()
            .map(Some)
            .collect()
    }

    /// Where a group's view table is bound.
    pub fn gpu_views(&self, block: Block) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        self.views.gpu(block)
    }

    /// Where a group's sampler table is bound.
    pub fn gpu_samplers(&self, block: Block) -> D3D12_GPU_DESCRIPTOR_HANDLE {
        self.samplers.gpu(block)
    }
}

/// Allocates a bind group's blocks, and fills every view descriptor with a null
/// view.
///
/// The pre-fill is what makes [`BindingFlags::PARTIALLY_BOUND`] mean something
/// here: a heap slot is uninitialised memory until something writes it, and the
/// flag is a caller saying it will not write every slot — not a promise that
/// reading one is safe.
///
/// # Errors
///
/// [`HalError::OutOfDeviceMemory`] when a shader-visible heap is full. See
/// [`crate::binding`] for why the heap does not grow.
pub fn allocate_group(
    device: &ID3D12Device,
    heaps: &mut VisibleHeaps,
    layout: &BindGroupLayoutRecord,
    desc: &BindGroupDesc<'_>,
) -> Result<(Option<Block>, Option<Block>), HalError> {
    let extra = variable_count(layout, desc);
    let in_views = layout.variable.is_none_or(|(_, in_views)| in_views);
    let view_count = layout.view_descriptors + if in_views { extra } else { 0 };
    let sampler_count = layout.sampler_descriptors + if in_views { 0 } else { extra };

    let views = match view_count {
        0 => None,
        count => Some(heaps.views.allocate(device, count)?),
    };
    let samplers = match sampler_count {
        0 => None,
        count => match heaps.samplers.allocate(device, count) {
            Ok(block) => Some(block),
            Err(error) => {
                // The view block was already taken, and returning here without
                // it would leak it for the device's lifetime.
                if let Some(block) = views {
                    heaps.views.free(block);
                }
                return Err(error);
            }
        },
    };

    if let Some(block) = views {
        for index in 0..block.count {
            null_view(device, heaps.views.cpu(block, index));
        }
    }
    Ok((views, samplers))
}

/// Returns a group's blocks to their heaps.
pub fn free_group(heaps: &mut VisibleHeaps, record: &BindGroupRecord) {
    if let Some(block) = record.views {
        heaps.views.free(block);
    }
    if let Some(block) = record.samplers {
        heaps.samplers.free(block);
    }
}

/// How many descriptors the layout's unbounded binding gets in this group.
pub(super) fn variable_count(layout: &BindGroupLayoutRecord, desc: &BindGroupDesc<'_>) -> u32 {
    let Some((binding, _)) = layout.variable else {
        return 0;
    };
    if let Some(count) = desc.variable_count {
        return count;
    }
    // "Infer from entries", which the seam documents as the meaning of `None`:
    // one past the highest array index written into the variable binding.
    desc.entries
        .iter()
        .filter(|entry| entry.binding == binding)
        .map(|entry| entry.array_index + 1)
        .max()
        .unwrap_or(0)
}

/// Writes a null shader resource view, which reads as zero.
///
/// D3D12 defines a null view as `CreateShaderResourceView` with no resource and
/// a concrete descriptor. See [`allocate_group`] for why every slot gets one.
fn null_view(device: &ID3D12Device, at: D3D12_CPU_DESCRIPTOR_HANDLE) {
    let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_SRV {
                FirstElement: 0,
                NumElements: 0,
                StructureByteStride: 0,
                Flags: D3D12_BUFFER_SRV_FLAG_RAW,
            },
        },
    };
    // SAFETY: a null resource with a non-null descriptor is exactly what D3D12
    // documents as a null view. `desc` is a live local borrowed for the call
    // whose `Buffer` member is the one its `BUFFER` dimension names, and `at` is
    // a descriptor in this device's own shader-visible CBV/SRV/UAV heap.
    unsafe { device.CreateShaderResourceView(None, Some(&raw const desc), at) };
}
