//! Bind group layout planning and root-signature descriptor range generation.

use crcbl_hal::{
    BackendKind,
    BindGroupLayoutDesc,
    BindGroupLayoutEntry,
    BindingFlags,
    BindingKind,
    DeviceCaps,
    HalError,
    ShaderStages,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_DESCRIPTOR_RANGE,
    D3D12_DESCRIPTOR_RANGE_TYPE,
    D3D12_DESCRIPTOR_RANGE_TYPE_CBV,
    D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER,
    D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
    D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
    D3D12_ROOT_DESCRIPTOR,
};

use crate::conv;
use crate::dxil;
use crate::root;

use super::{
    BindGroupLayoutRecord,
    RangePlan,
    RootDescriptor,
    RootPlan,
    SetTables,
};

/// Turns a [`BindGroupLayoutDesc`] into the ranges a root signature declares.
///
/// Every rule the seam states is checked first, by
/// [`BindGroupLayoutDesc::check_entries`] — including the visibility check,
/// which is what refuses a mesh- or task-visible entry on a device reporting no
/// `Features::MESH_SHADER`, one that did not ask for it or has no mesh tier. It is
/// called here rather than by `create_bind_group_layout` so that the refusal is
/// reachable from this module's own tests, which have no D3D12 device to open.
///
/// (This used to add that [`conv::shader_visibility`] would otherwise widen a
/// mesh stage to `D3D12_SHADER_VISIBILITY_ALL` and say nothing. The mesh slice
/// took that reason away: `shader_visibility` now answers
/// `D3D12_SHADER_VISIBILITY_MESH` and `_AMPLIFICATION`, so the check above is
/// the seam's rule being enforced and no longer this backend covering for a
/// mapping it did not have.)
///
/// # Errors
///
/// Whatever [`BindGroupLayoutDesc::check_entries`] returns, plus
/// [`HalError::InvalidDescriptor`] for a dynamic-offset binding that is an
/// array or carries a [`BindingFlags`] — neither of which a root descriptor can
/// encode, see [`check_entry`] — and for an array whose registers would run
/// into a later binding's, see [`root::check_registers`].
pub fn plan_layout(
    desc: &BindGroupLayoutDesc<'_>,
    caps: &DeviceCaps,
    owner: u64,
) -> Result<BindGroupLayoutRecord, HalError> {
    desc.check_entries(caps, BackendKind::Dx12)?;

    let mut views: Vec<RangePlan> = Vec::new();
    let mut samplers: Vec<RangePlan> = Vec::new();
    let mut roots: Vec<RootPlan> = Vec::new();
    let mut visibility = ShaderStages::empty();
    let mut variable = None;

    for entry in desc.entries {
        check_entry(entry)?;
        // A `VARIABLE_COUNT` binding becomes D3D12's own unbounded range, so
        // the seam's `u32::MAX` needs no number there. Anywhere else it does:
        // the table offsets below are sums of counts, and a raw sentinel makes
        // the next offset overflow and the heap block unallocatable.
        let count = entry.resolved_count(&caps.limits);
        let range_type = conv::descriptor_range_type(entry.kind);
        if is_dynamic(entry.kind) {
            roots.push(RootPlan {
                binding: entry.binding,
                range_type: range_type
                    .unwrap_or_else(|| unreachable!("a dynamic binding is a buffer")),
                visibility: entry.visibility,
            });
            continue;
        }
        // The union is what a *descriptor table* takes, so a root descriptor's
        // stage is left out of it: the root parameter carries its own.
        visibility |= entry.visibility;
        let unbounded = entry.flags.contains(BindingFlags::VARIABLE_COUNT);
        let in_views = range_type.is_some();
        let table = if in_views { &mut views } else { &mut samplers };
        table.push(RangePlan {
            binding: entry.binding,
            range_type: range_type.unwrap_or(D3D12_DESCRIPTOR_RANGE_TYPE_SAMPLER),
            count: if unbounded { 0 } else { count },
            offset: next_offset(table),
            declared: if unbounded { u32::MAX } else { count },
            stride: storage_stride(entry.kind),
        });
        if unbounded {
            variable = Some((entry.binding, in_views));
        }
    }
    // Ascending, because that is the order the seam delivers dynamic offsets in
    // and `desc.entries` is not required to be sorted.
    roots.sort_by_key(|root| root.binding);

    let record = BindGroupLayoutRecord {
        owner,
        view_descriptors: next_offset(&views),
        sampler_descriptors: next_offset(&samplers),
        views,
        samplers,
        roots,
        variable,
        visibility,
        entries: desc.entries.to_vec(),
    };
    root::check_registers(&register_bindings(&record))?;
    Ok(record)
}

/// Every binding a layout declares, reduced to what register assignment needs,
/// in a fixed order: views, then samplers, then root descriptors.
///
/// One list for the tables and the root descriptors together, because they
/// share the `b`/`t`/`u` register files and an overlap between the two is as
/// real as one inside a table.
pub(super) fn register_bindings(layout: &BindGroupLayoutRecord) -> Vec<root::Binding> {
    layout
        .views
        .iter()
        .chain(&layout.samplers)
        .map(|plan| root::Binding {
            binding: plan.binding,
            class: register_class(plan.range_type),
            declared: plan.declared,
        })
        .chain(layout.roots.iter().map(|plan| root::Binding {
            binding: plan.binding,
            class: register_class(plan.range_type),
            // A root descriptor is exactly one resource; there is no unbounded
            // form of it.
            declared: 1,
        }))
        .collect()
}

/// A storage buffer's declared element stride, or zero for any other kind,
/// whose view never reads it.
const fn storage_stride(kind: BindingKind) -> u32 {
    match kind {
        BindingKind::StorageBuffer { stride, .. } => stride,
        _ => 0,
    }
}

/// Whether a binding takes one of `bind_group`'s dynamic offsets.
const fn is_dynamic(kind: BindingKind) -> bool {
    matches!(
        kind,
        BindingKind::UniformBuffer { dynamic: true }
            | BindingKind::StorageBuffer { dynamic: true, .. }
    )
}

/// Where the next range starts in a table.
fn next_offset(ranges: &[RangePlan]) -> u32 {
    ranges.last().map_or(0, |range| range.offset + range.count)
}

/// What only **D3D12** cannot express about one layout entry, named.
///
/// The portable rules — a zero count, a duplicate binding number, the two
/// halves of the `VARIABLE_COUNT` rule — are
/// [`BindGroupLayoutDesc::check_entries`]'s, and were stated here a second time
/// until they drifted. What is left is the root descriptor, which is a concept
/// this API has and the others do not.
pub(super) fn check_entry(entry: &BindGroupLayoutEntry) -> Result<(), HalError> {
    if is_dynamic(entry.kind) {
        // A root descriptor is one address, so there is nothing for a second
        // element to be reached by — and the seam gives one offset per dynamic
        // *binding*, not per element, so an array of them could not be offset
        // either. `crcbl-mtl` refuses the same shape for the same reason.
        if entry.count != 1 {
            return Err(HalError::InvalidDescriptor(format!(
                "binding {} takes a dynamic offset and has count {}; a root descriptor is one \
                 GPU address, and bind_group carries one offset per dynamic binding rather than \
                 per element",
                entry.binding, entry.count
            )));
        }
        if !entry.flags.is_empty() {
            return Err(HalError::InvalidDescriptor(format!(
                "binding {} takes a dynamic offset and declares {:?}; every one of those flags \
                 describes a descriptor heap, and a root descriptor is not in one",
                entry.binding, entry.flags
            )));
        }
    }
    Ok(())
}

/// The root parameters one set contributes: its two tables' ranges, and a root
/// descriptor per dynamic binding.
///
/// **The register is the binding number, and the space is the set** — `space`,
/// which the caller takes from [`root::space_of`]. See [`crate::binding`].
pub fn ranges(layout: &BindGroupLayoutRecord, space: u32) -> SetTables {
    // The registers come back in `register_bindings`' order — views, then
    // samplers, then root descriptors — and are indexed by it below.
    let assigned = root::assign_registers(&register_bindings(layout));

    let mut tables: Vec<D3D12_DESCRIPTOR_RANGE> = layout
        .views
        .iter()
        .chain(&layout.samplers)
        .zip(&assigned)
        .map(|(plan, register)| D3D12_DESCRIPTOR_RANGE {
            RangeType: plan.range_type,
            NumDescriptors: plan.declared,
            BaseShaderRegister: *register,
            RegisterSpace: space,
            OffsetInDescriptorsFromTableStart: plan.offset,
        })
        .collect();
    let samplers = tables.split_off(layout.views.len());
    let views = tables;
    let roots = layout
        .roots
        .iter()
        .zip(assigned.iter().skip(views.len() + samplers.len()))
        .map(|(plan, register)| RootDescriptor {
            parameter_type: plan.parameter_type(),
            descriptor: D3D12_ROOT_DESCRIPTOR {
                ShaderRegister: *register,
                RegisterSpace: space,
            },
            visibility: plan.visibility,
        })
        .collect();

    SetTables {
        views,
        samplers,
        roots,
        visibility: layout.visibility,
    }
}

/// Which HLSL register file a descriptor range takes its register from.
fn register_class(range: D3D12_DESCRIPTOR_RANGE_TYPE) -> dxil::RegisterClass {
    match range {
        D3D12_DESCRIPTOR_RANGE_TYPE_CBV => dxil::RegisterClass::Cbv,
        D3D12_DESCRIPTOR_RANGE_TYPE_SRV => dxil::RegisterClass::Srv,
        D3D12_DESCRIPTOR_RANGE_TYPE_UAV => dxil::RegisterClass::Uav,
        // The enum has four values and `descriptor_range_type` produces the
        // three above, so this is the sampler and cannot be anything else.
        _ => dxil::RegisterClass::Sampler,
    }
}
