//! Bind group layouts, bind groups, and the **shader-visible** descriptor heaps
//! a root signature binds against.
//!
//! `crcbl_dx12::descriptor` owns the CPU-visible heaps every view and sampler is
//! written into, and says in its own docs that a shader-visible heap "belongs to
//! the bind-group slice that has a root signature to bind it against". This is
//! that slice.
//!
//! # A bind group is a contiguous run of descriptors, and that is what makes it
//! bindable
//!
//! D3D12 has no descriptor-set object. What
//! [`CommandEncoder::bind_group`](crcbl_hal::CommandEncoder::bind_group)
//! ultimately reaches is `SetGraphicsRootDescriptorTable`, which takes **one GPU
//! handle** and reads every range of the table at fixed offsets from it. So a
//! bind group is a *block* in a shader-visible heap, and the layout's ranges
//! carry the offsets within it.
//!
//! Samplers cannot share that block: `CreateSampler` writes only into a
//! `SAMPLER` heap and a descriptor table may not mix heap types. A layout with
//! both therefore becomes **two** root parameters and a bind group holds **two**
//! blocks. [`conv::descriptor_range_type`]
//! makes the split a shape rather than a rule, by having no range type to return
//! for a sampler at all.
//!
//! # One heap per type, sized once, and it refuses rather than moving
//!
//! Only one shader-visible heap of each type may be bound at a time, and a bind
//! group's GPU handle is an address inside the heap it was allocated from — so
//! growing means reallocating, re-writing every live descriptor and invalidating
//! every handle already recorded into an unsubmitted command list. This slice
//! does not do that. It allocates one heap of each type at [`VIEW_DESCRIPTORS`]
//! / [`SAMPLER_DESCRIPTORS`] and fails
//! [`create_bind_group`](crcbl_hal::Device::create_bind_group) with
//! [`HalError::OutOfDeviceMemory`] when a device runs out, which is a named
//! ceiling rather than a silent overwrite.
//!
//! Freed blocks return to a free list and are reused **only at exactly their own
//! size**. Nothing coalesces, so a device that allocated many differently-sized
//! groups and freed them would fragment; a frame loop rebuilding one set of
//! groups per size — which is every caller this backend has — never does. The
//! alternative is a real suballocator, which is a slice of its own.
//!
//! # Descriptors are written straight into the shader-visible heap
//!
//! `CreateConstantBufferView` and friends take a CPU handle, and a
//! shader-visible heap has one. The usual two-step — write into a staging heap
//! and `CopyDescriptorsSimple` into the shader-visible one — exists to batch
//! updates and to let a caller keep a descriptor it may re-copy later. Neither
//! applies while [`update_bind_group`](crcbl_hal::Device::update_bind_group)
//! writes one entry at a time, so the copy would be a second write with no
//! reader. An image view and a sampler are the exception, and only because
//! their descriptors *already exist* in a CPU-visible heap: `create_image_view`
//! and `create_sampler` wrote them, so publishing one is the copy.
//!
//! **What that costs is the [`BindingFlags::UPDATE_AFTER_BIND`] hazard**, and it
//! is the caller's, exactly as it is on Vulkan: writing a descriptor a submitted
//! command list is reading is a race, and the flag is the caller saying it has
//! ordered that itself. Root signature 1.0 ranges are volatile by definition —
//! the version predates `D3D12_DESCRIPTOR_RANGE_FLAGS` — so D3D12 asks nothing
//! more of this backend to permit it.
//!
//! # Bindless is supported, so `DESCRIPTOR_INDEXING` stays reported
//!
//! `crcbl_dx12::adapter` reports
//! [`Features::DESCRIPTOR_INDEXING`](crcbl_hal::Features::DESCRIPTOR_INDEXING)
//! from a real `ResourceBindingTier`/`HighestShaderModel` pair and says the
//! bind-group slice owns the flag — "if `create_bind_group_layout` cannot honour
//! [`BindingFlags`] on a descriptor heap, it must come off, exactly as it came
//! off Metal". It does honour them, and each for a reason that is D3D12's rather
//! than this crate's:
//!
//! * [`BindingFlags::VARIABLE_COUNT`] — the range's `NumDescriptors` becomes
//!   [`u32::MAX`], which is how D3D12 spells an unbounded descriptor range, and
//!   the *group* allocates
//!   [`BindGroupDesc::variable_count`](crcbl_hal::BindGroupDesc::variable_count)
//!   descriptors.
//! * [`BindingFlags::PARTIALLY_BOUND`] — binding tier 3 requires only the
//!   descriptors a shader actually accesses to be valid. Every view block is
//!   still initialised to a null view before use, so an unwritten slot is a
//!   defined read of zero rather than whatever the previous owner of that heap
//!   slot left.
//! * [`BindingFlags::UPDATE_AFTER_BIND`] — see above.
//!
//! # The register a binding lands on is its number, in its set's space
//!
//! Every source `crcbl-shaders` compiles declares each resource's D3D12
//! register beside its `[[vk::binding(binding, set)]]`, as
//! `register(<class><binding>, space<set>)` — so a set holding a
//! `ConstantBuffer`, a `StructuredBuffer` and an `RWStructuredBuffer` at
//! bindings 0, 1 and 2 of set 1 is `b0`/`t1`/`u2` in space 1. A root signature
//! naming registers the shader does not read is a stage reading the wrong
//! descriptor, and nothing in D3D12 reports it.
//!
//! [`ranges`] takes each register from [`root::assign_registers`] and each space
//! from [`root::space_of`], so a register depends on its binding alone and
//! never on what else a layout declares. `crate::dxil` checks every committed
//! container against its own SPIR-V's bindings, and
//! `crate::renderer_registers` every renderer layout against every container
//! it serves, both on any host. A layout whose array would run into a later
//! binding's register is refused at creation — see [`root::check_registers`].
//!
//! # A dynamic offset leaves the table and becomes a root descriptor
//!
//! [`BindingKind::UniformBuffer`]'s
//! `dynamic` and its storage-buffer twin are the one binding shape a descriptor
//! table cannot express: the table is reached by a descriptor handle, and every
//! view inside it was written when the group was created. D3D12's answer is a
//! **root** CBV/SRV/UAV — a root parameter carrying a raw GPU virtual address,
//! to which the offset is simply added — so such a binding occupies no slot in
//! the set's block and is planned into [`BindGroupLayoutRecord::roots`] instead.
//! [`crate::root`] owns that decision, the budget it spends and the parameter
//! index it lands on, because two modules have to agree on the last of those.
//!
//! What this module still owns is everything about the *binding*: that a dynamic
//! binding is a single buffer rather than an array or an image, that it still
//! takes the register its binding number names, and that the address a group
//! holds for it is the buffer's plus the entry's offset.

use crcbl_hal::{
    BindGroupLayoutEntry,
    BindGroupLayoutHandle,
    MemoryLocation,
    ShaderStages,
};
#[cfg(doc)]
use crcbl_hal::{
    BindingFlags,
    BindingKind,
    HalError,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_CPU_DESCRIPTOR_HANDLE,
    D3D12_DESCRIPTOR_RANGE,
    D3D12_DESCRIPTOR_RANGE_TYPE,
    D3D12_DESCRIPTOR_RANGE_TYPE_CBV,
    D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
    D3D12_MAX_SHADER_VISIBLE_SAMPLER_HEAP_SIZE,
    D3D12_ROOT_DESCRIPTOR,
    D3D12_ROOT_PARAMETER_TYPE,
    D3D12_ROOT_PARAMETER_TYPE_CBV,
    D3D12_ROOT_PARAMETER_TYPE_SRV,
    D3D12_ROOT_PARAMETER_TYPE_UAV,
    ID3D12Resource,
};

use crate::handle::Owned;
#[cfg(doc)]
use crate::{
    buffer,
    conv,
    root,
};

mod heap;
mod plan;
mod write;

pub(crate) use heap::{
    VisibleHeaps,
    allocate_group,
    free_group,
};
pub(crate) use plan::{
    plan_layout,
    ranges,
};
pub(crate) use write::write_entry;

/// Descriptors in the one shader-visible CBV/SRV/UAV heap.
///
/// Not `D3D12_MAX_SHADER_VISIBLE_DESCRIPTOR_HEAP_SIZE_TIER_2`, which is a
/// million: the heap is allocated up front and in full, so the ceiling is also a
/// per-device cost every caller pays, the descriptor size times this (32 bytes
/// each on an RX 7900 XTX and 64 on WARP, measured 2026-10-27).
///
/// **Raised from 4096 on 2026-10-27**, when the renderer on the mesh path ran
/// that heap out building itself: `create_bind_group` refused a block with
/// 4093 views taken, and the same frames peaked at 6156 once there was room.
/// The renderer's tables are not sized from
/// [`max_bindless_descriptors`](crcbl_hal::Limits::max_bindless_descriptors),
/// so a larger heap is headroom and not more use.
pub(crate) const VIEW_DESCRIPTORS: u32 = 65_536;

/// Descriptors in the one shader-visible sampler heap.
///
/// D3D12's own hard ceiling, because a sampler descriptor is small and there is
/// no smaller number that is not arbitrary.
const SAMPLER_DESCRIPTORS: u32 = D3D12_MAX_SHADER_VISIBLE_SAMPLER_HEAP_SIZE;

/// One binding of a layout, resolved to the descriptor range it becomes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RangePlan {
    /// The seam's binding number, which is also the HLSL register.
    binding: u32,
    /// What D3D12 calls the range.
    range_type: D3D12_DESCRIPTOR_RANGE_TYPE,
    /// Descriptors this binding occupies in a group's block. Zero for an
    /// unbounded range, which the group sizes instead.
    count: u32,
    /// Where it starts in the table.
    offset: u32,
    /// `NumDescriptors` for the *root signature*, which is [`u32::MAX`] for an
    /// unbounded range and [`count`](Self::count) otherwise.
    declared: u32,
    /// A storage buffer's element stride, from its layout entry; zero for
    /// every other kind, which no view built from this plan reads.
    stride: u32,
}

/// One binding that takes a dynamic offset, and so becomes a root descriptor.
///
/// It occupies no descriptor in a group's block: `SetGraphicsRootConstantBufferView`
/// and its siblings take a GPU virtual address, and the address is what a bind
/// adds the offset to. See the module docs and [`crate::root`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct RootPlan {
    /// The seam's binding number.
    pub(crate) binding: u32,
    /// The range type this binding would have taken in a table, kept because it
    /// carries both the register class and the root parameter type.
    range_type: D3D12_DESCRIPTOR_RANGE_TYPE,
    /// This binding's own visibility. A root descriptor is one binding, so it
    /// need not widen to the union of the set's the way a table does.
    visibility: ShaderStages,
}

impl RootPlan {
    /// Whether this is a root CBV, and so takes the uniform-buffer alignment.
    pub(crate) fn uniform(&self) -> bool {
        self.range_type == D3D12_DESCRIPTOR_RANGE_TYPE_CBV
    }

    /// The root parameter type D3D12 spells this binding with.
    pub(crate) fn parameter_type(&self) -> D3D12_ROOT_PARAMETER_TYPE {
        match self.range_type {
            D3D12_DESCRIPTOR_RANGE_TYPE_CBV => D3D12_ROOT_PARAMETER_TYPE_CBV,
            D3D12_DESCRIPTOR_RANGE_TYPE_SRV => D3D12_ROOT_PARAMETER_TYPE_SRV,
            // `plan_layout` only routes a buffer binding here and a sampler is
            // not one, so the remaining case is the writable storage buffer.
            _ => D3D12_ROOT_PARAMETER_TYPE_UAV,
        }
    }
}

/// A block of descriptors inside one shader-visible heap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    start: u32,
    count: u32,
}

/// A dynamic binding's resolved buffer, as a bind reads it.
///
/// The address is `GetGPUVirtualAddress` plus the entry's own offset, and
/// `None` until an entry writes one — a root descriptor is a bare address with
/// no null view behind it, so an unwritten binding has to refuse rather than
/// bind zero.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BoundBuffer {
    pub(crate) address: Option<u64>,
    /// Byte offset the entry bound the range at.
    pub(crate) offset: u64,
    /// Bytes the entry bound.
    pub(crate) size: u64,
    /// The buffer's own size, which is what a dynamic offset is bounded by.
    pub(crate) capacity: u64,
}

/// A bind group layout: the ranges it declares, split by heap type.
#[derive(Debug)]
pub(crate) struct BindGroupLayoutRecord {
    pub(crate) owner: u64,
    /// CBV/SRV/UAV ranges, in declaration order.
    pub(crate) views: Vec<RangePlan>,
    /// Sampler ranges, in declaration order.
    pub(crate) samplers: Vec<RangePlan>,
    /// The bindings that take a dynamic offset, **ascending by binding number**
    /// — which is the order
    /// [`bind_group`](crcbl_hal::CommandEncoder::bind_group) documents its
    /// `dynamic_offsets` in, and therefore the order a group's addresses and
    /// the layout's root parameter indices are both kept in.
    pub(crate) roots: Vec<RootPlan>,
    /// Descriptors a group of this layout needs in the view heap, before the
    /// unbounded binding's own count is added.
    view_descriptors: u32,
    /// The same for the sampler heap.
    sampler_descriptors: u32,
    /// The unbounded binding, if any: its binding number, and whether it lives
    /// in the view heap. At most one, and [`plan::check_entry`] makes it the last.
    variable: Option<(u32, bool)>,
    /// The union of every entry's visibility, which is what a root parameter
    /// takes.
    pub(crate) visibility: ShaderStages,
    /// The entries as the caller declared them, which is what
    /// [`registers::place_set`](crate::registers::place_set) places when a
    /// pipeline layout names this one — the registers every stage's container
    /// is held to at pipeline creation.
    pub(crate) entries: Vec<BindGroupLayoutEntry>,
}

/// A bind group: its blocks, and the resources its descriptors point into.
#[derive(Debug)]
pub(crate) struct BindGroupRecord {
    pub(crate) owner: u64,
    pub(crate) layout: BindGroupLayoutHandle,
    pub(crate) views: Option<Block>,
    pub(crate) samplers: Option<Block>,
    /// One entry per dynamic binding of the layout, in the same ascending order
    /// [`BindGroupLayoutRecord::roots`] is kept in. Sized when the group is
    /// created, so the two lists index each other.
    pub(crate) roots: Vec<BoundBuffer>,
    /// A reference to every resource a descriptor in this group names.
    ///
    /// **A descriptor is a raw address into a resource and D3D12 refcounts
    /// nothing on its behalf**, so a buffer destroyed while a group still points
    /// at it would leave the group reading freed memory. The encoder retains
    /// these again at `bind_group` time, which covers the window between
    /// submission and completion; this covers the window between
    /// `destroy_buffer` and then.
    ///
    /// **Append-only for the record's life**: `update_bind_group` extends it and
    /// nothing shortens it. An encoder leans on that — it remembers how long a
    /// prefix of this list it already holds and is handed only the rest on a
    /// later bind of the same group. See `DeviceInner::bind_group`.
    pub(crate) retained: Vec<ID3D12Resource>,
}

impl Owned for BindGroupLayoutRecord {
    fn owner(&self) -> u64 {
        self.owner
    }
}

impl Owned for BindGroupRecord {
    fn owner(&self) -> u64 {
        self.owner
    }
}

/// Every root parameter one set contributes, and the registers its bindings
/// take.
pub(crate) struct SetTables {
    /// The CBV/SRV/UAV descriptor table's ranges, empty when the set declares
    /// none.
    pub(crate) views: Vec<D3D12_DESCRIPTOR_RANGE>,
    /// The sampler descriptor table's ranges, empty when the set declares none.
    pub(crate) samplers: Vec<D3D12_DESCRIPTOR_RANGE>,
    /// One root descriptor per dynamic binding, in
    /// [`BindGroupLayoutRecord::roots`] order.
    pub(crate) roots: Vec<RootDescriptor>,
    /// The union of the *table* entries' visibilities, which is what a
    /// descriptor table takes. Each root descriptor carries its own.
    pub(crate) visibility: ShaderStages,
}

/// One root descriptor, ready to become a `D3D12_ROOT_PARAMETER`.
pub(crate) struct RootDescriptor {
    pub(crate) parameter_type: D3D12_ROOT_PARAMETER_TYPE,
    pub(crate) descriptor: D3D12_ROOT_DESCRIPTOR,
    pub(crate) visibility: ShaderStages,
}

/// A [`BindingResource`](crcbl_hal::BindingResource) resolved against the
/// device's tables.
///
/// Built in `crcbl_dx12::device`, where the pools are, and consumed here — the
/// same split every other entry point in this crate makes, so this module never
/// takes the device lock.
#[derive(Debug)]
pub(crate) enum Resolved {
    /// A buffer range: the resource, its GPU address, and the byte range.
    Buffer {
        /// The resource, kept so the group can hold a reference to it.
        raw: ID3D12Resource,
        /// `GetGPUVirtualAddress`, which a constant buffer view takes directly.
        address: u64,
        /// Byte offset into the buffer.
        offset: u64,
        /// Byte length, already resolved from the seam's `WHOLE_BUFFER`.
        size: u64,
        /// The buffer's **own** size. Only a dynamic binding reads it, and only
        /// to bound the offset a bind adds — see [`BoundBuffer::capacity`].
        capacity: u64,
        /// The bytes the resource occupies, which a constant buffer view is the
        /// one descriptor allowed to read to the end of — see
        /// [`buffer::allocation_size`].
        allocation: u64,
        /// Which heap it lives on, because D3D12 admits an unordered access
        /// view only on the default one.
        location: MemoryLocation,
    },
    /// An image view's descriptor in the device's CPU-visible heap.
    View {
        /// The image, kept so the group can hold a reference to it.
        raw: ID3D12Resource,
        /// Where `create_image_view` wrote the descriptor.
        descriptor: D3D12_CPU_DESCRIPTOR_HANDLE,
    },
    /// A sampler's descriptor in the device's CPU-visible sampler heap.
    Sampler {
        /// Where `create_sampler` wrote the descriptor.
        descriptor: D3D12_CPU_DESCRIPTOR_HANDLE,
    },
}

#[cfg(test)]
mod tests {
    use super::heap::{
        VisibleHeap,
        variable_count,
    };
    use super::plan::register_bindings;
    use super::*;
    use crate::root;
    use crcbl_core::Handle;
    use crcbl_hal::{
        BackendKind,
        BindGroupDesc,
        BindGroupEntry,
        BindGroupLayoutDesc,
        BindingFlags,
        BindingKind,
        BindingResource,
        DeviceCaps,
        HalError,
        ImageViewType,
        SampleType,
    };
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
        D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
    };

    /// A device with the resource-binding tier this backend targets: bindless,
    /// and no mesh stage, as a device that did not ask for one has.
    fn caps() -> DeviceCaps {
        DeviceCaps {
            features: crcbl_hal::Features::GPU_DRIVEN,
            limits: crcbl_hal::Limits::desktop(),
        }
    }

    fn entry(binding: u32, kind: BindingKind) -> BindGroupLayoutEntry {
        BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::ALL,
            kind,
            count: 1,
            flags: BindingFlags::empty(),
        }
    }

    fn plan(entries: &[BindGroupLayoutEntry]) -> Result<BindGroupLayoutRecord, HalError> {
        plan_layout(
            &BindGroupLayoutDesc {
                label: None,
                entries,
            },
            &caps(),
            7,
        )
    }

    /// Samplers and views land in different tables, at offsets counted per
    /// table.
    ///
    /// The offsets are the property under test: one running counter across both
    /// halves would put the second view at offset 1 here and the sampler at 2,
    /// and every descriptor a shader read past the first would be the wrong one
    /// — with nothing to report it, because a descriptor table is addressed by
    /// arithmetic and never by name.
    #[test]
    fn a_layout_splits_into_a_view_table_and_a_sampler_table() {
        let entries = [
            entry(
                0,
                BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: 4,
                },
            ),
            entry(1, BindingKind::Sampler { comparison: false }),
            entry(
                2,
                BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::Float,
                },
            ),
        ];
        let record = plan(&entries).expect("three ordinary bindings");

        assert_eq!(record.views.len(), 2);
        assert_eq!(record.samplers.len(), 1);
        assert_eq!(record.views[0].binding, 0);
        assert_eq!(record.views[0].offset, 0);
        assert_eq!(record.views[0].range_type, D3D12_DESCRIPTOR_RANGE_TYPE_SRV);
        assert_eq!(record.views[1].binding, 2);
        assert_eq!(
            record.views[1].offset, 1,
            "the second view must follow the first in the *view* table"
        );
        assert_eq!(
            record.samplers[0].offset, 0,
            "the sampler table counts from zero, independently of the views"
        );
        assert_eq!(record.view_descriptors, 2);
        assert_eq!(record.sampler_descriptors, 1);
        assert_eq!(record.owner, 7);
        assert_eq!(record.visibility, ShaderStages::ALL);
    }

    /// A writable storage buffer is a UAV and a read-only one an SRV — the split
    /// that has to agree with `StructuredBuffer` versus `RWStructuredBuffer` in
    /// the artifact, or the root signature declares a range the shader does not
    /// have.
    #[test]
    fn read_only_and_writable_storage_buffers_take_different_range_types() {
        for (read_only, expected) in [
            (true, D3D12_DESCRIPTOR_RANGE_TYPE_SRV),
            (false, D3D12_DESCRIPTOR_RANGE_TYPE_UAV),
        ] {
            let entries = [entry(
                0,
                BindingKind::StorageBuffer {
                    read_only,
                    dynamic: false,
                    stride: 4,
                },
            )];
            let record = plan(&entries).expect("one storage buffer");
            assert_eq!(
                record.views[0].range_type, expected,
                "read_only={read_only}"
            );
        }
    }

    /// **The root signature and the registers checked against each container
    /// place every binding alike.** The root signature is built from the
    /// record's range plans (`register_bindings`), the check at pipeline
    /// creation from its stored entries (`registers::place_set`); were their
    /// classes or declared counts to drift apart, a pipeline could be checked
    /// against registers its root signature does not declare. Every kind of
    /// binding is here: a root descriptor, a table CBV, read-only and writable
    /// storage, an array, a sampler and an unbounded range.
    #[test]
    fn the_root_signature_and_the_checked_registers_place_every_binding_alike() {
        let image = BindingKind::SampledImage {
            view_type: ImageViewType::D2,
            sample_type: SampleType::Float,
        };
        let entries = [
            entry(0, BindingKind::UniformBuffer { dynamic: true }),
            entry(1, BindingKind::UniformBuffer { dynamic: false }),
            entry(
                2,
                BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: 4,
                },
            ),
            entry(
                3,
                BindingKind::StorageBuffer {
                    read_only: false,
                    dynamic: false,
                    stride: 16,
                },
            ),
            BindGroupLayoutEntry {
                count: 3,
                ..entry(4, image)
            },
            entry(7, BindingKind::Sampler { comparison: false }),
            BindGroupLayoutEntry {
                flags: BindingFlags::VARIABLE_COUNT | BindingFlags::PARTIALLY_BOUND,
                count: 4096,
                ..entry(8, image)
            },
        ];
        let record = plan(&entries).expect("a layout of every kind of binding");
        let by_binding = |mut placed: Vec<root::Binding>| {
            placed.sort_by_key(|binding| binding.binding);
            placed
        };
        let tables = by_binding(register_bindings(&record));
        let checked = by_binding(
            crate::registers::place_set(&record.entries, 0, &caps().limits)
                .into_iter()
                .map(|placed| root::Binding {
                    binding: placed.binding,
                    class: placed.class,
                    declared: placed.declared,
                })
                .collect(),
        );
        assert_eq!(tables.len(), entries.len(), "every binding is placed");
        assert_eq!(tables, checked);
    }

    /// An unbounded range is `NumDescriptors = u32::MAX` in the root signature
    /// and contributes nothing to the fixed size of a block.
    #[test]
    fn a_variable_count_binding_is_declared_unbounded_and_sized_by_the_group() {
        let entries = [
            entry(0, BindingKind::UniformBuffer { dynamic: false }),
            BindGroupLayoutEntry {
                flags: BindingFlags::VARIABLE_COUNT | BindingFlags::PARTIALLY_BOUND,
                count: 4096,
                ..entry(
                    1,
                    BindingKind::SampledImage {
                        view_type: ImageViewType::D2,
                        sample_type: SampleType::Float,
                    },
                )
            },
        ];
        let layout = plan(&entries).expect("a bindless layout");
        assert_eq!(layout.variable, Some((1, true)));
        assert_eq!(layout.views[1].declared, u32::MAX);
        assert_eq!(layout.views[1].count, 0);
        assert_eq!(
            layout.view_descriptors, 1,
            "only the fixed binding counts towards a block's base size"
        );

        let layout_handle = Handle::from_bits(1 << 32).expect("generation 1");
        let desc = BindGroupDesc {
            label: None,
            layout: layout_handle,
            entries: &[],
            variable_count: Some(64),
        };
        assert_eq!(variable_count(&layout, &desc), 64);

        // `None` infers from the entries actually written, which is what the
        // seam documents it as meaning.
        let written = [BindGroupEntry {
            binding: 1,
            array_index: 9,
            resource: BindingResource::Sampler(Handle::from_bits(1 << 32).expect("generation 1")),
        }];
        let inferred = BindGroupDesc {
            entries: &written,
            variable_count: None,
            ..desc
        };
        assert_eq!(
            variable_count(&layout, &inferred),
            10,
            "the inferred count is one past the highest array index written"
        );
    }

    /// A layout the **seam** forbids is refused here too, because
    /// [`plan_layout`] runs [`BindGroupLayoutDesc::check_entries`].
    ///
    /// This backend has no device to open on this machine, so a shared checker
    /// nothing calls would look identical to one every backend calls — the
    /// guard whose scope matches nothing. This is where that is told apart.
    ///
    /// **What turns it red.** Deleting the `check_entries` call from
    /// [`plan_layout`]: each of these layouts then plans cleanly, because
    /// nothing left in this module states these rules.
    #[test]
    fn the_seams_own_rules_arrive_through_plan_layout() {
        let image = BindingKind::SampledImage {
            view_type: ImageViewType::D2,
            sample_type: SampleType::Float,
        };
        let cases: Vec<(&str, Vec<BindGroupLayoutEntry>)> = vec![
            (
                "count 0",
                vec![BindGroupLayoutEntry {
                    count: 0,
                    ..entry(0, image)
                }],
            ),
            (
                "declared twice",
                vec![
                    entry(0, image),
                    entry(0, BindingKind::Sampler { comparison: false }),
                ],
            ),
            (
                "not the last entry",
                vec![
                    BindGroupLayoutEntry {
                        flags: BindingFlags::VARIABLE_COUNT,
                        ..entry(0, image)
                    },
                    entry(1, BindingKind::Sampler { comparison: false }),
                ],
            ),
            (
                "not the highest-numbered binding",
                vec![
                    entry(5, BindingKind::Sampler { comparison: false }),
                    BindGroupLayoutEntry {
                        flags: BindingFlags::VARIABLE_COUNT,
                        ..entry(1, image)
                    },
                ],
            ),
            (
                "max_bindless_descriptors",
                vec![BindGroupLayoutEntry {
                    count: caps().limits.max_bindless_descriptors + 1,
                    ..entry(0, image)
                }],
            ),
        ];
        assert!(!cases.is_empty(), "nothing to check");
        for (expected, entries) in cases {
            let error = plan(&entries).expect_err(expected);
            let HalError::InvalidDescriptor(text) = &error else {
                panic!("{expected}: a layout the seam forbids is not {error:?}");
            };
            assert!(text.contains(expected), "{expected}: {text}");
        }

        // A mesh-visible binding, which is `Unsupported` rather than
        // `InvalidDescriptor` — this device has no mesh stage.
        let mesh = [BindGroupLayoutEntry {
            visibility: ShaderStages::MESH,
            ..entry(0, image)
        }];
        let error = plan(&mesh).expect_err("this device reports no MESH_SHADER");
        assert!(
            matches!(error, HalError::Unsupported { backend, .. } if backend == BackendKind::Dx12),
            "{error:?}"
        );
    }

    /// What only D3D12 cannot express is refused by name, and each for its own
    /// reason — a single "unsupported layout" would send a reader to the wrong
    /// half of the descriptor.
    ///
    /// The portable causes a layout can also fail for — a zero count, a
    /// duplicate binding number, a misplaced `VARIABLE_COUNT` — are
    /// `BindGroupLayoutDesc::check_entries`', tested where that lives; that
    /// this backend runs them is
    /// [`the_seams_own_rules_arrive_through_plan_layout`].
    ///
    /// **What turns it red.** Accepting a dynamic-offset array, which would
    /// take the seam's one offset per binding and apply it to element zero
    /// while every other element read the wrong address. Accepting bindless
    /// flags on a root descriptor, which is not in a descriptor heap for any of
    /// them to describe.
    #[test]
    fn a_layout_d3d12_cannot_express_is_refused_by_name() {
        let cases: Vec<(&str, Vec<BindGroupLayoutEntry>)> = vec![
            (
                "one offset per dynamic binding rather than per element",
                vec![BindGroupLayoutEntry {
                    count: 4,
                    ..entry(0, BindingKind::UniformBuffer { dynamic: true })
                }],
            ),
            (
                "a root descriptor is not in one",
                vec![BindGroupLayoutEntry {
                    flags: BindingFlags::PARTIALLY_BOUND,
                    ..entry(
                        0,
                        BindingKind::StorageBuffer {
                            read_only: true,
                            dynamic: true,
                            stride: 4,
                        },
                    )
                }],
            ),
        ];
        assert!(!cases.is_empty(), "nothing to check");
        for (expected, entries) in cases {
            let error = plan(&entries).expect_err(expected);
            let HalError::InvalidDescriptor(text) = &error else {
                panic!("{expected}: a descriptor D3D12 cannot express is not {error:?}");
            };
            assert!(text.contains(expected), "{expected}: {text}");
        }

        // The same dynamic binding at count 1 with no flags is fine, so both
        // refusals are about what was added and not about dynamic offsets.
        plan(&[entry(0, BindingKind::UniformBuffer { dynamic: true })])
            .expect("one dynamic uniform buffer");
    }

    /// The seam's `u32::MAX` is a request to clamp, and a table offset is a sum
    /// of counts — so a range that kept the sentinel would make every later
    /// range in its table start past the end of the heap.
    ///
    /// **What turns it red.** Planning `entry.count` instead of
    /// `resolved_count`: the first assertion reads back 4 294 967 295, and the
    /// second overflows the `offset + count` in `next_offset`. A
    /// `VARIABLE_COUNT` binding is the case that must *not* change — D3D12 has
    /// its own unbounded spelling and the count it contributes is zero.
    #[test]
    fn the_count_sentinel_is_resolved_before_it_reaches_a_descriptor_range() {
        let limits = caps().limits;
        let image = BindingKind::SampledImage {
            view_type: ImageViewType::D2,
            sample_type: SampleType::Float,
        };

        let flat = [BindGroupLayoutEntry {
            count: u32::MAX,
            ..entry(0, image)
        }];
        let layout = plan(&flat).expect("the sentinel is a request to clamp");
        assert_eq!(layout.views[0].count, limits.max_bindless_descriptors);
        assert_eq!(layout.views[0].declared, limits.max_bindless_descriptors);

        // A second range after it, so the offset arithmetic is exercised rather
        // than assumed. Writable, so it is a UAV in the same view table: an SRV
        // at binding 1 would be inside the first range's registers, which
        // `root::check_registers` refuses.
        let pair = [
            flat[0],
            BindGroupLayoutEntry {
                count: 2,
                ..entry(
                    1,
                    BindingKind::StorageBuffer {
                        read_only: false,
                        dynamic: false,
                        stride: 4,
                    },
                )
            },
        ];
        let layout = plan(&pair).expect("two ranges");
        assert_eq!(layout.views[1].offset, limits.max_bindless_descriptors);
        assert_eq!(layout.view_descriptors, limits.max_bindless_descriptors + 2);

        // With `VARIABLE_COUNT` the sentinel stays D3D12's unbounded range.
        let unbounded = [BindGroupLayoutEntry {
            count: u32::MAX,
            flags: BindingFlags::VARIABLE_COUNT | BindingFlags::PARTIALLY_BOUND,
            ..entry(0, image)
        }];
        let layout = plan(&unbounded).expect("a bindless layout");
        assert_eq!(layout.views[0].declared, u32::MAX);
        assert_eq!(layout.views[0].count, 0);
    }

    /// **A binding's register is its binding number, and its space is its
    /// set.**
    ///
    /// That was this test's claim once before, checked against nothing but
    /// itself and false of every artifact then committed, whose registers `dxc`
    /// counted. It is true now because every source declares its registers
    /// that way — `crcbl-shaders`' `declaration_order` lint holds each
    /// annotation to its binding, and `crate::dxil`'s
    /// `every_container_declares_each_resource_at_its_binding_and_set` reads
    /// every committed container's resource table back against its SPIR-V.
    #[test]
    fn a_bindings_register_is_its_binding_number_in_its_sets_space() {
        let entries = [
            entry(0, BindingKind::UniformBuffer { dynamic: false }),
            entry(
                1,
                BindingKind::StorageBuffer {
                    read_only: true,
                    dynamic: false,
                    stride: 4,
                },
            ),
            entry(2, BindingKind::Sampler { comparison: false }),
            entry(
                3,
                BindingKind::StorageBuffer {
                    read_only: false,
                    dynamic: false,
                    stride: 4,
                },
            ),
            entry(
                4,
                BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::Float,
                },
            ),
        ];
        let layout = plan(&entries).expect("five bindings");
        let tables = ranges(&layout, 1);
        let (views, samplers) = (&tables.views, &tables.samplers);

        // In `views` order, which is declaration order: b0, t1, u3, t4.
        assert_eq!(
            views
                .iter()
                .map(|range| range.BaseShaderRegister)
                .collect::<Vec<_>>(),
            vec![0, 1, 3, 4],
            "each register is its binding number, whatever class the bindings around it are"
        );
        assert_eq!(samplers.len(), 1);
        assert_eq!(samplers[0].BaseShaderRegister, 2, "the sampler is s2");
        for range in views.iter().chain(samplers) {
            assert_eq!(range.RegisterSpace, 1, "every range is in its set's space");
        }
        // The table still packs: the registers have gaps, the descriptors do
        // not, because the offset is where the group wrote the descriptor.
        assert_eq!(
            views
                .iter()
                .map(|range| range.OffsetInDescriptorsFromTableStart)
                .collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
        assert_eq!(views[0].NumDescriptors, 1);
        assert!(tables.roots.is_empty(), "no binding here is dynamic");
    }

    /// **An array that would run into a later binding's register is refused
    /// at layout creation**, where Vulkan, which numbers an array as one
    /// binding, would accept it.
    #[test]
    fn an_array_overlapping_a_later_binding_is_refused_at_layout_creation() {
        let image = BindingKind::SampledImage {
            view_type: ImageViewType::D2,
            sample_type: SampleType::Float,
        };
        let array = BindGroupLayoutEntry {
            count: 4,
            ..entry(0, image)
        };
        plan(&[array, entry(4, image)]).expect("t0..t3 and t4 do not overlap");
        let error = plan(&[array, entry(2, image)]).expect_err("t2 is inside t0..t3");
        let HalError::InvalidDescriptor(text) = &error else {
            panic!("{error:?}");
        };
        assert!(text.contains("binding 0"), "{text}");
        assert!(text.contains("binding 2"), "{text}");
    }

    /// **A dynamic binding leaves the descriptor table and becomes a root
    /// descriptor, and every binding after it keeps the offset it had.**
    ///
    /// The table offsets are the assertion that would otherwise go wrong
    /// silently: a dynamic binding occupies no descriptor, so leaving a gap for
    /// it would put every later binding one slot past the descriptor its group
    /// wrote — a shader reading the wrong resource, with nothing in D3D12 to say
    /// so. The registers are the other half: it is still a `ConstantBuffer` in
    /// the source, and it takes `b1`, the register its binding number names.
    #[test]
    fn a_dynamic_binding_leaves_the_table_and_becomes_a_root_descriptor() {
        let entries = [
            entry(0, BindingKind::UniformBuffer { dynamic: false }),
            entry(1, BindingKind::UniformBuffer { dynamic: true }),
            entry(2, BindingKind::UniformBuffer { dynamic: false }),
            entry(
                3,
                BindingKind::StorageBuffer {
                    read_only: false,
                    dynamic: true,
                    stride: 4,
                },
            ),
            entry(
                4,
                BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::Float,
                },
            ),
        ];
        let layout = plan(&entries).expect("two dynamic bindings among three table ones");

        assert_eq!(
            layout.views.len(),
            3,
            "the two dynamic bindings are not here"
        );
        assert_eq!(
            layout
                .views
                .iter()
                .map(|plan| plan.offset)
                .collect::<Vec<_>>(),
            vec![0, 1, 2],
            "the table packs, so nothing reserves a slot for a root descriptor"
        );
        assert_eq!(layout.view_descriptors, 3);
        assert_eq!(
            layout
                .roots
                .iter()
                .map(|plan| plan.binding)
                .collect::<Vec<_>>(),
            vec![1, 3],
            "ascending, which is the order dynamic offsets arrive in"
        );
        assert!(layout.roots[0].uniform(), "binding 1 is a root CBV");
        assert!(
            !layout.roots[1].uniform(),
            "binding 3 is a writable storage buffer, so a root UAV"
        );

        let tables = ranges(&layout, 0);
        assert_eq!(
            tables
                .views
                .iter()
                .map(|range| range.BaseShaderRegister)
                .collect::<Vec<_>>(),
            vec![0, 2, 4],
            "b0 and b2 in the table, and t4 for the sampled image — b1 went to the root descriptor"
        );
        assert_eq!(tables.roots.len(), 2);
        assert_eq!(
            tables.roots[0].parameter_type,
            D3D12_ROOT_PARAMETER_TYPE_CBV
        );
        assert_eq!(tables.roots[0].descriptor.ShaderRegister, 1, "b1");
        assert_eq!(tables.roots[0].descriptor.RegisterSpace, 0);
        assert_eq!(
            tables.roots[1].parameter_type,
            D3D12_ROOT_PARAMETER_TYPE_UAV
        );
        assert_eq!(tables.roots[1].descriptor.ShaderRegister, 3, "u3");
    }

    /// A block's addresses are its start times the stride, in both spaces —
    /// which is the arithmetic every descriptor table depends on and which no
    /// D3D12 call would report as wrong.
    #[test]
    fn a_blocks_addresses_follow_its_start_and_the_heaps_stride() {
        let mut heap = VisibleHeap::new(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 16);
        heap.stride = 32;
        heap.cpu_base = 0x1000;
        heap.gpu_base = 0x2000;
        let block = Block { start: 3, count: 2 };
        assert_eq!(heap.cpu(block, 0).ptr, 0x1000 + 3 * 32);
        assert_eq!(heap.cpu(block, 1).ptr, 0x1000 + 4 * 32);
        assert_eq!(heap.gpu(block).ptr, 0x2000 + 3 * 32);
    }

    /// The bump allocator hands out disjoint blocks, recycles a freed one at its
    /// own size, and refuses rather than wrapping when the heap is full.
    ///
    /// Runs against [`VisibleHeap::take`], the real allocator, with no device —
    /// which is why that arithmetic is a function of its own.
    #[test]
    fn blocks_are_disjoint_recycled_by_size_and_bounded_by_the_capacity() {
        let mut heap = VisibleHeap::new(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 8);

        let first = heap.take(3).expect("three descriptors");
        let second = heap.take(2).expect("two more");
        assert_eq!(first, Block { start: 0, count: 3 });
        assert_eq!(
            second,
            Block { start: 3, count: 2 },
            "the second block must start past the first"
        );

        heap.free(first);
        assert_eq!(
            heap.take(3).expect("the recycled block"),
            first,
            "a freed block must come back at its own address"
        );
        assert_eq!(
            heap.take(2).expect("a fresh block"),
            Block { start: 5, count: 2 },
            "a size the free list does not hold must bump rather than reuse"
        );
        assert!(
            matches!(heap.take(2), Err(HalError::OutOfDeviceMemory)),
            "a full heap must refuse rather than hand out a block past its end"
        );
        assert_eq!(heap.take(1).expect("the last descriptor").start, 7);
    }
}
