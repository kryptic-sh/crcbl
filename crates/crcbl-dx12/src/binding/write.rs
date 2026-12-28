//! Descriptor writes and dynamic root-buffer resolution for bind groups.

use crcbl_hal::{
    BindGroupEntry,
    HalError,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BUFFER_SRV,
    D3D12_BUFFER_SRV_FLAG_NONE,
    D3D12_BUFFER_UAV,
    D3D12_BUFFER_UAV_FLAG_NONE,
    D3D12_CONSTANT_BUFFER_VIEW_DESC,
    D3D12_CPU_DESCRIPTOR_HANDLE,
    D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
    D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
    D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,
    D3D12_DESCRIPTOR_RANGE_TYPE,
    D3D12_DESCRIPTOR_RANGE_TYPE_CBV,
    D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER,
    D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
    D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
    D3D12_ROOT_PARAMETER_TYPE_UAV,
    D3D12_SHADER_RESOURCE_VIEW_DESC,
    D3D12_SHADER_RESOURCE_VIEW_DESC_0,
    D3D12_SRV_DIMENSION_BUFFER,
    D3D12_UAV_DIMENSION_BUFFER,
    D3D12_UNORDERED_ACCESS_VIEW_DESC,
    D3D12_UNORDERED_ACCESS_VIEW_DESC_0,
    ID3D12Device,
    ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN;

use crate::buffer;

use super::heap::VisibleHeaps;
use super::{
    BindGroupLayoutRecord,
    BindGroupRecord,
    BoundBuffer,
    RangePlan,
    Resolved,
    RootPlan,
};

impl BindGroupLayoutRecord {
    /// The plan for a binding number, and whether it lives in the view heap.
    fn plan(&self, binding: u32) -> Option<(&RangePlan, bool)> {
        self.views
            .iter()
            .map(|plan| (plan, true))
            .chain(self.samplers.iter().map(|plan| (plan, false)))
            .find(|(plan, _)| plan.binding == binding)
    }

    /// Where a dynamic binding sits in [`Self::roots`], and so in a group's
    /// addresses and in the layout's root parameter indices.
    fn root(&self, binding: u32) -> Option<(usize, &RootPlan)> {
        self.roots
            .iter()
            .enumerate()
            .find(|(_, plan)| plan.binding == binding)
    }
}

/// Writes one entry's descriptor into a group's block, or resolves it to the
/// address a root descriptor is bound at.
///
/// A dynamic binding has no descriptor to write: it is a root CBV/SRV/UAV, and
/// what the group keeps for it is a GPU virtual address. Returning it rather
/// than storing it is what lets one function serve both `create_bind_group`,
/// which holds the record by value, and `update_bind_group`, which holds it
/// through the pool.
///
/// # Errors
///
/// [`HalError::InvalidDescriptor`] when the entry names a binding the layout
/// does not declare, a slot past the block the group holds, or a resource of the
/// wrong shape for the binding's kind.
pub fn write_entry(
    device: &ID3D12Device,
    heaps: &VisibleHeaps,
    layout: &BindGroupLayoutRecord,
    group: &BindGroupRecord,
    entry: &BindGroupEntry,
    resource: &Resolved,
) -> Result<Option<(usize, BoundBuffer)>, HalError> {
    if let Some((index, plan)) = layout.root(entry.binding) {
        return write_root(plan, entry, resource).map(|bound| Some((index, bound)));
    }
    let Some((plan, in_views)) = layout.plan(entry.binding) else {
        return Err(HalError::InvalidDescriptor(format!(
            "binding {} is not declared by this bind group's layout",
            entry.binding
        )));
    };
    let (block, heap) = if in_views {
        (group.views, &heaps.views)
    } else {
        (group.samplers, &heaps.samplers)
    };
    let Some(block) = block else {
        return Err(HalError::InvalidDescriptor(format!(
            "binding {} names a heap this bind group allocated no block in",
            entry.binding
        )));
    };
    let Some(slot) = plan.offset.checked_add(entry.array_index) else {
        return Err(HalError::InvalidDescriptor(format!(
            "binding {} index {} overflows a descriptor index",
            entry.binding, entry.array_index
        )));
    };
    if slot >= block.count {
        return Err(HalError::InvalidDescriptor(format!(
            "binding {} index {} is past the {} descriptor(s) this bind group holds",
            entry.binding, entry.array_index, block.count
        )));
    }
    resource.write(
        device,
        plan.range_type,
        heap.cpu(block, slot),
        entry.binding,
        plan.stride,
    )?;
    Ok(None)
}

/// Resolves a dynamic binding's entry to the address its root descriptor takes.
///
/// # Errors
///
/// [`HalError::InvalidDescriptor`] when the entry names an array element a root
/// descriptor does not have, or a resource that is not a buffer — a root
/// CBV/SRV/UAV is an address into one, and there is no image or sampler form.
fn write_root(
    plan: &RootPlan,
    entry: &BindGroupEntry,
    resource: &Resolved,
) -> Result<BoundBuffer, HalError> {
    if entry.array_index != 0 {
        return Err(HalError::InvalidDescriptor(format!(
            "binding {} index {} was written, and a dynamic binding is one root descriptor with \
             no array to index",
            entry.binding, entry.array_index
        )));
    }
    let Resolved::Buffer {
        address,
        offset,
        size,
        capacity,
        location,
        ..
    } = resource
    else {
        return Err(HalError::InvalidDescriptor(format!(
            "binding {} takes a dynamic offset and was given a {}; a root {:?} is an address \
             into a buffer",
            entry.binding,
            resource.what(),
            plan.parameter_type(),
        )));
    };
    // A root unordered access view is subject to D3D12's heap rule exactly as a
    // descriptor-table one is: the address it takes has to be a resource created
    // for unordered access, which no host-visible heap can be.
    if plan.parameter_type() == D3D12_ROOT_PARAMETER_TYPE_UAV {
        buffer::check_unordered_access(*location, entry.binding)?;
    }
    Ok(BoundBuffer {
        // The buffer's **base**, not the bound range's start: `crate::root`
        // adds the entry's offset and the dynamic one together, because it is
        // their sum that has to satisfy D3D12's address alignment.
        address: Some(*address),
        offset: *offset,
        size: *size,
        capacity: *capacity,
    })
}

impl Resolved {
    /// The resource a descriptor written from this points into, if any.
    pub fn resource(&self) -> Option<&ID3D12Resource> {
        match self {
            Self::Buffer { raw, .. } | Self::View { raw, .. } => Some(raw),
            Self::Sampler { .. } => None,
        }
    }

    fn write(
        &self,
        device: &ID3D12Device,
        range_type: D3D12_DESCRIPTOR_RANGE_TYPE,
        at: D3D12_CPU_DESCRIPTOR_HANDLE,
        binding: u32,
        stride: u32,
    ) -> Result<(), HalError> {
        match self {
            Self::Buffer {
                address,
                offset,
                size,
                allocation,
                ..
            } if range_type == D3D12_DESCRIPTOR_RANGE_TYPE_CBV => {
                // Rounded **up** to D3D12's block, which is legal only because
                // `create_buffer` padded the allocation to the same block —
                // `crate::buffer` owns both halves of that rule and checks this
                // one against the allocation rather than assuming it.
                let bytes = buffer::constant_view_size(*offset, *size, *allocation, binding)?;
                let desc = D3D12_CONSTANT_BUFFER_VIEW_DESC {
                    BufferLocation: address + offset,
                    SizeInBytes: bytes,
                };
                // SAFETY: `desc` is a live local borrowed for the call, and `at`
                // is a descriptor inside this device's own shader-visible
                // CBV/SRV/UAV heap, which is the heap type this call writes.
                unsafe { device.CreateConstantBufferView(Some(&raw const desc), at) };
                Ok(())
            }
            Self::Buffer {
                raw,
                offset,
                size,
                location,
                ..
            } if range_type == D3D12_DESCRIPTOR_RANGE_TYPE_SRV
                || range_type == D3D12_DESCRIPTOR_RANGE_TYPE_UAV =>
            {
                // A **structured** view, carrying the stride the layout declared:
                // Slang emits `StructuredBuffer<T>`, and a driver addresses its
                // elements by the view's `StructureByteStride`. `crate::buffer`
                // owns the arithmetic and says why a raw view was wrong.
                let (first, elements) =
                    buffer::structured_view_range(*offset, *size, stride, binding)?;
                if range_type == D3D12_DESCRIPTOR_RANGE_TYPE_SRV {
                    let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                        Format: DXGI_FORMAT_UNKNOWN,
                        ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                            Buffer: D3D12_BUFFER_SRV {
                                FirstElement: first,
                                NumElements: elements,
                                StructureByteStride: stride,
                                Flags: D3D12_BUFFER_SRV_FLAG_NONE,
                            },
                        },
                    };
                    // SAFETY: `raw` is a live buffer resource this device owns a
                    // reference to, `desc` is a live local borrowed for the call
                    // whose `Buffer` union member is the one its `BUFFER`
                    // dimension names, and `at` is a descriptor in this device's
                    // own shader-visible CBV/SRV/UAV heap.
                    unsafe { device.CreateShaderResourceView(raw, Some(&raw const desc), at) };
                } else {
                    // D3D12 admits an unordered access view only on the default
                    // heap, and a host-visible buffer bound for writing is a
                    // combination the seam permits and D3D12 cannot express.
                    // Refused here, where the binding can be named, rather than
                    // left to `CreateUnorderedAccessView` — which returns `void`
                    // and takes the device down at the next call.
                    buffer::check_unordered_access(*location, binding)?;
                    let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                        Format: DXGI_FORMAT_UNKNOWN,
                        ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                            Buffer: D3D12_BUFFER_UAV {
                                FirstElement: first,
                                NumElements: elements,
                                StructureByteStride: stride,
                                CounterOffsetInBytes: 0,
                                Flags: D3D12_BUFFER_UAV_FLAG_NONE,
                            },
                        },
                    };
                    // SAFETY: as the shader resource view above. The counter
                    // resource is `None`, which is what a buffer with no append
                    // counter takes.
                    unsafe {
                        device.CreateUnorderedAccessView(raw, None, Some(&raw const desc), at);
                    }
                }
                Ok(())
            }
            Self::View { descriptor, .. } if range_type != D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER => {
                // SAFETY: both handles are descriptors in heaps of this device's
                // `CBV_SRV_UAV` type — the source written by
                // `create_image_view`, the destination allocated by `allocate_group` — and one
                // descriptor is copied.
                unsafe {
                    device.CopyDescriptorsSimple(
                        1,
                        at,
                        *descriptor,
                        D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    );
                }
                Ok(())
            }
            Self::Sampler { descriptor } if range_type == D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER => {
                // SAFETY: as above, for the `SAMPLER` heap type — the source
                // written by `create_sampler`.
                unsafe {
                    device.CopyDescriptorsSimple(
                        1,
                        at,
                        *descriptor,
                        D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER,
                    );
                }
                Ok(())
            }
            _ => Err(HalError::InvalidDescriptor(format!(
                "binding {binding} was given a {} for a {range_type:?} range",
                self.what()
            ))),
        }
    }

    /// What a mismatch message calls this resource.
    const fn what(&self) -> &'static str {
        match self {
            Self::Buffer { .. } => "buffer",
            Self::View { .. } => "image view",
            Self::Sampler { .. } => "sampler",
        }
    }
}
