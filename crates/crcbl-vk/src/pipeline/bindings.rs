//! Descriptor-set layouts, bind groups and descriptor writes.

use std::sync::Arc;

use ash::vk;

use crcbl_hal::{
    BindGroupDesc,
    BindGroupEntry,
    BindGroupHandle,
    BindGroupLayoutDesc,
    BindGroupLayoutEntry,
    BindGroupLayoutHandle,
    BindingFlags,
    BindingKind,
    BindingResource,
    BufferHandle,
    DeviceCaps,
    HalError,
    MemoryLocation,
};

use crate::conv;
use crate::device::{
    DeviceInner,
    DeviceState,
    VkDevice,
    lookup,
};

use super::{
    BindGroupEntryRecord,
    BindGroupLayoutEntryRecord,
};

// --- pure validation -------------------------------------------------------

/// How many descriptors to allocate for a `VARIABLE_COUNT` binding.
///
/// The seam now carries a [`BindGroupDesc::variable_count`] field.
/// When `Some(n)`, the backend uses `n` directly rather than inferring
/// from entries — which is what the bindless model needs (allocate N
/// slots, write a subset today, stream the rest later through
/// [`Device::update_bind_group`](crcbl_hal::Device::update_bind_group)).
/// When `None`, the inference below applies.
///
/// This function is the fallback: the highest slot written, plus one
/// (minimum 1). Safe for fixed-size arrays; wrong for deferred fill.
#[must_use]
pub(super) fn variable_count_from_entries(binding: u32, entries: &[BindGroupEntry]) -> u32 {
    entries
        .iter()
        .filter(|entry| entry.binding == binding)
        .map(|entry| entry.array_index.saturating_add(1))
        .max()
        .unwrap_or(1)
}

// --- creation --------------------------------------------------------------

impl VkDevice {
    pub(crate) fn create_bind_group_layout_impl(
        &self,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        let caps = self.inner().caps;
        desc.check_entries(&caps, crcbl_hal::BackendKind::Vulkan)?;

        let bindings: Vec<vk::DescriptorSetLayoutBinding<'_>> = desc
            .entries
            .iter()
            .map(|entry| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(entry.binding)
                    .descriptor_type(conv::descriptor_type(entry.kind))
                    .descriptor_count(entry.resolved_count(&caps.limits))
                    .stage_flags(conv::shader_stages(entry.visibility))
            })
            .collect();
        let flags: Vec<vk::DescriptorBindingFlags> = desc
            .entries
            .iter()
            .map(|entry| conv::binding_flags(entry.flags))
            .collect();

        let update_after_bind = desc
            .entries
            .iter()
            .any(|entry| entry.flags.contains(BindingFlags::UPDATE_AFTER_BIND));
        let variable_binding = desc
            .entries
            .iter()
            .find(|entry| entry.flags.contains(BindingFlags::VARIABLE_COUNT))
            .map(|entry| entry.binding);

        let mut flags_info =
            vk::DescriptorSetLayoutBindingFlagsCreateInfo::default().binding_flags(&flags);
        let mut info = vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings);
        if update_after_bind {
            info = info.flags(vk::DescriptorSetLayoutCreateFlags::UPDATE_AFTER_BIND_POOL);
        }
        // Only chained when something actually asked for it: an all-empty flags
        // array is legal but pointless, and older drivers are happier without.
        if desc.entries.iter().any(|entry| !entry.flags.is_empty()) {
            info = info.push_next(&mut flags_info);
        }

        // SAFETY: `info` borrows `bindings` and `flags`, both of which outlive
        // the call, and every count and flag was checked above.
        let raw = unsafe { self.inner().raw.create_descriptor_set_layout(&info, None) }
            .map_err(|error| conv::hal_error("vkCreateDescriptorSetLayout", error))?;
        self.inner().set_object_name(raw, desc.label);

        Ok(self
            .inner()
            .stamp(
                self.inner()
                    .state()
                    .bind_group_layouts
                    .insert(BindGroupLayoutEntryRecord {
                        owner: self.inner().id,
                        raw,
                        entries: desc.entries.to_vec(),
                        update_after_bind,
                        variable_binding,
                    }),
            ))
    }

    pub(crate) fn create_bind_group_impl(
        &self,
        desc: &BindGroupDesc<'_>,
    ) -> Result<BindGroupHandle, HalError> {
        let caps = self.inner().caps;
        let inner = Arc::clone(self.inner());
        let mut state = inner.state();

        let layout = lookup(
            &state.bind_group_layouts,
            "bind group layout",
            desc.layout,
            &inner,
        )?;
        let layout_raw = layout.raw;
        let update_after_bind = layout.update_after_bind;
        let variable_binding = layout.variable_binding;
        let entries = layout.entries.clone();

        let variable_count = validate_bind_group_entries(&caps, &entries, variable_binding, desc)?;
        let pool = create_bind_group_pool(
            &inner,
            &entries,
            variable_binding,
            variable_count,
            update_after_bind,
        )?;
        let raw = allocate_descriptor_set(&inner, pool, layout_raw, variable_count)?;
        inner.set_object_name(raw, desc.label);

        if let Err(error) = write_descriptors(&inner, &state, raw, &entries, desc.entries) {
            // SAFETY: the pool is live and destroyed once; the set belongs to this pool and dies with it.
            unsafe { inner.raw.destroy_descriptor_pool(pool, None) };
            return Err(error);
        }

        Ok(inner.stamp(state.bind_groups.insert(BindGroupEntryRecord {
            owner: inner.id,
            raw,
            pool,
            layout: desc.layout,
            update_after_bind,
        })))
    }

    pub(crate) fn update_bind_group_impl(
        &self,
        group: BindGroupHandle,
        updates: &[BindGroupEntry],
    ) -> Result<(), HalError> {
        let inner = Arc::clone(self.inner());
        let state = inner.state();
        let record = lookup(&state.bind_groups, "bind group", group, &inner)?;
        if !record.update_after_bind {
            // The seam names this exact error: without UPDATE_AFTER_BIND,
            // writing a set that a pending command buffer might reference is
            // undefined behaviour, so refusing is the only safe answer.
            return Err(HalError::Unsupported {
                backend: crcbl_hal::BackendKind::Vulkan,
                what: "update_bind_group on a layout without UPDATE_AFTER_BIND",
            });
        }
        let raw = record.raw;
        let layout = lookup(
            &state.bind_group_layouts,
            "bind group layout",
            record.layout,
            &inner,
        )?;
        let entries = layout.entries.clone();
        write_descriptors(&inner, &state, raw, &entries, updates)
    }
}

// --- helpers ---------------------------------------------------------------

/// Whether a resource can fill a binding of that kind.
///
/// Vulkan reports the mismatch, but as a validation message naming a descriptor
/// type rather than the caller's binding number — and only in a debug build
/// with the layer loaded.
pub(super) fn check_resource_kind(
    kind: BindingKind,
    resource: &BindingResource,
    binding: u32,
) -> Result<(), HalError> {
    let ok = matches!(
        (kind, resource),
        (
            BindingKind::UniformBuffer { .. } | BindingKind::StorageBuffer { .. },
            BindingResource::Buffer { .. }
        ) | (
            BindingKind::SampledImage { .. } | BindingKind::StorageImage { .. },
            BindingResource::ImageView(_)
        ) | (BindingKind::Sampler { .. }, BindingResource::Sampler(_))
    );
    if ok {
        return Ok(());
    }
    Err(HalError::InvalidDescriptor(format!(
        "binding {binding} is declared as {kind:?}, which cannot hold {resource:?}"
    )))
}

/// Writes descriptors into an already-allocated set.
///
/// The info structs are collected **before** any write references them: `ash`'s
/// builders store pointers, so building a write against a `Vec` that is still
/// growing would leave every earlier write pointing into a freed allocation.
fn write_descriptors(
    inner: &DeviceInner,
    state: &DeviceState,
    set: vk::DescriptorSet,
    declared: &[BindGroupLayoutEntry],
    entries: &[BindGroupEntry],
) -> Result<(), HalError> {
    if entries.is_empty() {
        return Ok(());
    }
    let prepared = collect_descriptor_infos(inner, state, declared, entries)?;

    // Nothing is pushed into either `Vec` from here on, so the borrows below
    // are stable for the duration of the call.
    let writes: Vec<vk::WriteDescriptorSet<'_>> = prepared
        .plan
        .iter()
        .map(|(index, is_buffer, binding, array_index, ty)| {
            let write = vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(*binding)
                .dst_array_element(*array_index)
                .descriptor_type(*ty);
            if *is_buffer {
                write.buffer_info(std::slice::from_ref(&prepared.buffers[*index]))
            } else {
                write.image_info(std::slice::from_ref(&prepared.images[*index]))
            }
        })
        .collect();

    // SAFETY: `set` belongs to this device, every write names a binding the
    // layout declares with a matching descriptor type, and each write's
    // `*_info` borrows a `Vec` element that outlives the call.
    unsafe { inner.raw.update_descriptor_sets(&writes, &[]) };
    Ok(())
}

fn validate_bind_group_entries(
    caps: &DeviceCaps,
    entries: &[BindGroupLayoutEntry],
    variable_binding: Option<u32>,
    desc: &BindGroupDesc<'_>,
) -> Result<Option<u32>, HalError> {
    // Every entry must name a binding the layout declares, or `write_descriptors`
    // is a validation error the driver reports without saying which
    // of the caller's entries produced it.
    for entry in desc.entries {
        let Some(declared) = entries.iter().find(|slot| slot.binding == entry.binding) else {
            return Err(HalError::InvalidDescriptor(format!(
                "bind group entry names binding {}, which the layout does not declare",
                entry.binding
            )));
        };
        let limit = if Some(entry.binding) == variable_binding {
            declared.resolved_count(&caps.limits)
        } else {
            declared.count
        };
        if entry.array_index >= limit {
            return Err(HalError::InvalidDescriptor(format!(
                "bind group entry writes index {} of binding {}, which holds {limit}",
                entry.array_index, entry.binding
            )));
        }
        check_resource_kind(declared.kind, &entry.resource, entry.binding)?;
    }

    // `variable_count` sizes the pool *and* fills
    // `VkDescriptorSetVariableDescriptorCountAllocateInfo`, so an over-large
    // one used to fail `vkAllocateDescriptorSets` with
    // `VUID-VkDescriptorSetVariableDescriptorCountAllocateInfo-pSetLayouts-03046`
    // — a driver message naming neither the caller's binding nor the
    // ceiling it broke. Checked here instead, in the vocabulary the rest of
    // the module produces.
    if let Some(count) = desc.variable_count {
        let Some(binding) = variable_binding else {
            return Err(HalError::InvalidDescriptor(
                "BindGroupDesc::variable_count on a layout that declares no VARIABLE_COUNT \
                 binding"
                    .to_string(),
            ));
        };
        let declared = entries
            .iter()
            .find(|slot| slot.binding == binding)
            .unwrap_or_else(|| unreachable!("the variable binding came from these entries"));
        let ceiling = declared.resolved_count(&caps.limits);
        if count > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "BindGroupDesc::variable_count is {count}, but binding {binding} holds at \
                 most {ceiling} descriptors"
            )));
        }
    }

    Ok(desc.variable_count.or_else(|| {
        variable_binding.map(|binding| variable_count_from_entries(binding, desc.entries))
    }))
}

fn create_bind_group_pool(
    inner: &DeviceInner,
    entries: &[BindGroupLayoutEntry],
    variable_binding: Option<u32>,
    variable_count: Option<u32>,
    update_after_bind: bool,
) -> Result<vk::DescriptorPool, HalError> {
    // The pool holds exactly this one set, sized from the layout.
    let mut sizes: Vec<vk::DescriptorPoolSize> = Vec::with_capacity(entries.len());
    for slot in entries {
        let count = if Some(slot.binding) == variable_binding {
            variable_count.unwrap_or(1)
        } else {
            slot.resolved_count(&inner.caps.limits)
        };
        if count == 0 {
            continue;
        }
        let ty = conv::descriptor_type(slot.kind);
        match sizes.iter_mut().find(|size| size.ty == ty) {
            Some(size) => size.descriptor_count += count,
            None => sizes.push(vk::DescriptorPoolSize {
                ty,
                descriptor_count: count,
            }),
        }
    }
    if sizes.is_empty() {
        // A layout with only zero-length variable arrays. Vulkan forbids an
        // empty pool, and one descriptor is cheaper than a special case.
        sizes.push(vk::DescriptorPoolSize {
            ty: vk::DescriptorType::SAMPLER,
            descriptor_count: 1,
        });
    }

    let mut pool_info = vk::DescriptorPoolCreateInfo::default()
        .max_sets(1)
        .pool_sizes(&sizes);
    if update_after_bind {
        pool_info = pool_info.flags(vk::DescriptorPoolCreateFlags::UPDATE_AFTER_BIND);
    }
    // SAFETY: `pool_info` borrows `sizes`, which outlives the call.
    unsafe { inner.raw.create_descriptor_pool(&pool_info, None) }
        .map_err(|error| conv::hal_error("vkCreateDescriptorPool", error))
}

fn allocate_descriptor_set(
    inner: &DeviceInner,
    pool: vk::DescriptorPool,
    layout: vk::DescriptorSetLayout,
    variable_count: Option<u32>,
) -> Result<vk::DescriptorSet, HalError> {
    let layouts = [layout];
    let counts = [variable_count.unwrap_or(0)];
    let mut variable_info =
        vk::DescriptorSetVariableDescriptorCountAllocateInfo::default().descriptor_counts(&counts);
    let mut allocate = vk::DescriptorSetAllocateInfo::default()
        .descriptor_pool(pool)
        .set_layouts(&layouts);
    if variable_count.is_some() {
        allocate = allocate.push_next(&mut variable_info);
    }
    // SAFETY: `pool` was just created with room for exactly this set, and
    // `layouts` names a live layout of this device.
    let sets = match unsafe { inner.raw.allocate_descriptor_sets(&allocate) } {
        Ok(sets) => sets,
        Err(error) => {
            // SAFETY: the pool is live, holds nothing, and is destroyed once.
            unsafe { inner.raw.destroy_descriptor_pool(pool, None) };
            return Err(conv::hal_error("vkAllocateDescriptorSets", error));
        }
    };
    Ok(sets[0])
}

struct PreparedDescriptors {
    buffers: Vec<vk::DescriptorBufferInfo>,
    images: Vec<vk::DescriptorImageInfo>,
    // (index into buffers/images, is_buffer, binding, array_index, type)
    plan: Vec<(usize, bool, u32, u32, vk::DescriptorType)>,
}

fn collect_descriptor_infos(
    inner: &DeviceInner,
    state: &DeviceState,
    declared: &[BindGroupLayoutEntry],
    entries: &[BindGroupEntry],
) -> Result<PreparedDescriptors, HalError> {
    let mut buffers = Vec::with_capacity(entries.len());
    let mut images = Vec::with_capacity(entries.len());
    let mut plan = Vec::with_capacity(entries.len());

    for entry in entries {
        let Some(slot) = declared.iter().find(|slot| slot.binding == entry.binding) else {
            return Err(HalError::InvalidDescriptor(format!(
                "bind group entry names binding {}, which the layout does not declare",
                entry.binding
            )));
        };
        check_resource_kind(slot.kind, &entry.resource, entry.binding)?;
        let ty = conv::descriptor_type(slot.kind);

        match entry.resource {
            BindingResource::Buffer {
                buffer,
                offset,
                size,
            } => {
                let info = buffer_descriptor_info(inner, state, slot, buffer, offset, size)?;
                plan.push((buffers.len(), true, entry.binding, entry.array_index, ty));
                buffers.push(info);
            }
            BindingResource::ImageView(view) => {
                let (raw, _) = inner.view_raw(state, view)?;
                // The layout a sampled image is read in. The graph owns the
                // transition — the seam says so explicitly — so this states the
                // layout the descriptor will be *used* in, which for a sampled
                // image is `SHADER_READ_ONLY_OPTIMAL` and for a storage image
                // is `GENERAL`, matching `conv::state_masks`.
                let layout = match slot.kind {
                    BindingKind::StorageImage { .. } => vk::ImageLayout::GENERAL,
                    _ => vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                };
                plan.push((images.len(), false, entry.binding, entry.array_index, ty));
                images.push(vk::DescriptorImageInfo {
                    sampler: vk::Sampler::null(),
                    image_view: raw,
                    image_layout: layout,
                });
            }
            BindingResource::Sampler(sampler) => {
                let raw = lookup(&state.samplers, "sampler", sampler, inner)?.raw;
                plan.push((images.len(), false, entry.binding, entry.array_index, ty));
                images.push(vk::DescriptorImageInfo {
                    sampler: raw,
                    image_view: vk::ImageView::null(),
                    image_layout: vk::ImageLayout::UNDEFINED,
                });
            }
        }
    }

    Ok(PreparedDescriptors {
        buffers,
        images,
        plan,
    })
}

fn buffer_descriptor_info(
    inner: &DeviceInner,
    state: &DeviceState,
    slot: &BindGroupLayoutEntry,
    buffer: BufferHandle,
    offset: u64,
    size: u64,
) -> Result<vk::DescriptorBufferInfo, HalError> {
    // The seam's rule, not this backend's: `Limits` says the two
    // `min_*_buffer_offset_alignment` fields are alignments a
    // binding offset must be a multiple of, and one enforcement per
    // backend is a rule that holds on one backend. Left to Vulkan a
    // misaligned offset is
    // `VUID-VkWriteDescriptorSet-descriptorType-00327`, a
    // validation message naming a descriptor type rather than the
    // caller's binding.
    crcbl_hal::check_binding_offset_alignment(&inner.caps.limits, slot.kind, slot.binding, offset)?;
    // Same story for the two range limits: a binding longer than
    // the slot allows is
    // `VUID-VkWriteDescriptorSet-descriptorType-00332` (uniform) or
    // `-00333` (storage), which validation layers report and a
    // release driver does not. `WHOLE_BUFFER` is resolved into what
    // it actually covers first — it is the commoner spelling, and
    // it carries no number to compare.
    let (raw, length, location) = inner.buffer_raw_size_and_location(state, buffer)?;
    // A buffer a shader *writes* must live in device-local memory:
    // D3D12's upload and readback heaps refuse
    // `ALLOW_UNORDERED_ACCESS` at creation, so the seam states the
    // rule for every backend rather than letting one of them be the
    // only place it holds. Vulkan itself is happy to bind a
    // host-visible buffer to a writable storage slot, which is
    // exactly why nothing here caught it.
    if let BindingKind::StorageBuffer {
        read_only: false, ..
    } = slot.kind
        && !matches!(location, MemoryLocation::DeviceLocal)
    {
        return Err(HalError::InvalidDescriptor(format!(
            "binding {} is a writable storage buffer and was given a {location:?} \
             buffer; a buffer a shader writes must be MemoryLocation::DeviceLocal, \
             because D3D12's upload and readback heaps refuse \
             D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS at creation and pin the \
             resource to a state a shader cannot write from. Read-only storage \
             bindings of a host-visible buffer are unaffected",
            slot.binding
        )));
    }
    let ceiling = match slot.kind {
        BindingKind::UniformBuffer { .. } => Some(inner.caps.limits.max_uniform_buffer_range),
        BindingKind::StorageBuffer { .. } => Some(inner.caps.limits.max_storage_buffer_range),
        _ => None,
    };
    let bound = if size == BindingResource::WHOLE_BUFFER {
        length.saturating_sub(offset)
    } else {
        size
    };
    if let Some(ceiling) = ceiling
        && bound > ceiling
    {
        return Err(HalError::InvalidDescriptor(format!(
            "binding {} is given {bound} bytes of a buffer, over this device's \
             {ceiling}-byte limit for {:?}",
            slot.binding, slot.kind
        )));
    }
    Ok(vk::DescriptorBufferInfo {
        buffer: raw,
        offset,
        range: if size == BindingResource::WHOLE_BUFFER {
            vk::WHOLE_SIZE
        } else {
            size
        },
    })
}
