//! Bind group layouts and bind groups.

use crcbl_hal::{
    BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc, BindGroupLayoutHandle,
    BindingResource, HalError,
};
use windows::Win32::Graphics::Direct3D12::ID3D12Resource;
use windows::core::Interface;

use super::Dx12Device;
use crate::binding::BindGroupRecord;
use crate::{binding, handle};

#[cfg(doc)]
use std::sync::Mutex;

/// Every resource a resolved batch of bindings points into, deduplicated.
///
/// Deduplicated by interface pointer for the reason `crate::command`'s `retain`
/// is: a group binding one buffer at ten array indices should hold one
/// reference, not ten.
fn retained(resolved: &[binding::Resolved]) -> Vec<ID3D12Resource> {
    let mut out: Vec<ID3D12Resource> = Vec::new();
    for resource in resolved.iter().filter_map(binding::Resolved::resource) {
        let raw = resource.as_raw();
        if !out.iter().any(|held| held.as_raw() == raw) {
            out.push(resource.clone());
        }
    }
    out
}

impl Dx12Device {
    /// Resolves every [`BindingResource`] in a batch against this device's
    /// tables, **before** the caller takes the lock.
    ///
    /// Separate from writing them because this device has exactly one
    /// [`Mutex`], which is not reentrant: resolving inside a call that already
    /// holds the guard would deadlock. It also means a batch naming one dead
    /// handle fails before any descriptor is written, so a group is never left
    /// half-updated by a caller error.
    fn resolve_bindings(
        &self,
        entries: &[BindGroupEntry],
    ) -> Result<Vec<binding::Resolved>, HalError> {
        let mut state = self.state();
        let owner = self.inner.owner;
        entries
            .iter()
            .map(|entry| match entry.resource {
                BindingResource::Buffer {
                    buffer,
                    offset,
                    size,
                } => {
                    let record = handle::lookup(&state.buffers, "buffer", buffer, owner)?;
                    if offset > record.size {
                        return Err(HalError::InvalidDescriptor(format!(
                            "binding {} starts at {offset} of a {}-byte buffer",
                            entry.binding, record.size
                        )));
                    }
                    let remaining = record.size - offset;
                    let size = if size == BindingResource::WHOLE_BUFFER {
                        remaining
                    } else if size > remaining {
                        return Err(HalError::InvalidDescriptor(format!(
                            "binding {} binds {size} bytes at offset {offset} of a {}-byte buffer",
                            entry.binding, record.size
                        )));
                    } else {
                        size
                    };
                    // SAFETY: `record.raw` is a live buffer resource this device
                    // owns a reference to. `GetGPUVirtualAddress` reads no
                    // pointer of ours and returns an address by value.
                    let address = unsafe { record.raw.GetGPUVirtualAddress() };
                    Ok(binding::Resolved::Buffer {
                        raw: record.raw.clone(),
                        address,
                        offset,
                        size,
                        capacity: record.size,
                        allocation: record.allocation,
                        location: record.location,
                    })
                }
                BindingResource::ImageView(view) => {
                    let (slot, image) = {
                        let record = handle::lookup(&state.views, "image view", view, owner)?;
                        // A sampled binding wants the shader resource view and a
                        // storage binding the unordered access one; both are
                        // written by `create_image_view` from the image's usage,
                        // so an image created without the usage the binding
                        // needs has no descriptor and says so here rather than
                        // binding the other one.
                        let slot = record
                            .descriptors
                            .shader_resource
                            .or(record.descriptors.unordered_access);
                        (slot, record.image.clone())
                    };
                    let Some(slot) = slot else {
                        return Err(HalError::InvalidDescriptor(format!(
                            "binding {} names an image view with no shader-readable descriptor, \
                             because its image was created without ImageUsage::SAMPLED or \
                             ImageUsage::STORAGE",
                            entry.binding
                        )));
                    };
                    Ok(binding::Resolved::View {
                        raw: image,
                        descriptor: state.descriptors.cpu_handle(slot),
                    })
                }
                BindingResource::Sampler(sampler) => {
                    let slot = handle::lookup(&state.samplers, "sampler", sampler, owner)?.slot;
                    Ok(binding::Resolved::Sampler {
                        descriptor: state.descriptors.cpu_handle(slot),
                    })
                }
            })
            .collect()
    }

    pub(super) fn create_bind_group_layout_impl(
        &self,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        let record = binding::plan_layout(desc, &self.inner.caps, self.inner.owner.id)?;
        let handle = self.state().bind_group_layouts.insert(record);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn create_bind_group_impl(
        &self,
        desc: &BindGroupDesc<'_>,
    ) -> Result<BindGroupHandle, HalError> {
        // Resolved before the lock is taken, because resolving takes it: a
        // `Mutex` is not reentrant and this device has exactly one.
        let resolved = self.resolve_bindings(desc.entries)?;
        let mut guard = self.state();
        // Through the guard once, so the pools and the heaps below are disjoint
        // field borrows rather than two borrows of the guard.
        let state = &mut *guard;
        let layout = handle::lookup(
            &state.bind_group_layouts,
            "bind group layout",
            desc.layout,
            self.inner.owner,
        )?;
        let (views, samplers) =
            binding::allocate_group(&self.inner.raw, &mut state.visible, layout, desc)?;
        let mut record = BindGroupRecord {
            owner: self.inner.owner.id,
            layout: desc.layout,
            views,
            samplers,
            // One slot per dynamic binding, in the layout's ascending order, so
            // the group's addresses and the layout's root plans index each
            // other. Unwritten until an entry names the binding, which a bind
            // refuses rather than reading as zero.
            roots: vec![binding::BoundBuffer::default(); layout.roots.len()],
            retained: retained(&resolved),
        };

        // The writes are one expression so their borrow of the layout table ends
        // before the error arm needs `state.visible` mutably to give the block
        // back — which it must, or a group that failed half way through would
        // leak its descriptors for the device's lifetime.
        let mut roots: Vec<(usize, binding::BoundBuffer)> = Vec::new();
        let written = desc.entries.iter().zip(&resolved).try_for_each(
            |(entry, resource)| -> Result<(), HalError> {
                let layout = handle::lookup(
                    &state.bind_group_layouts,
                    "bind group layout",
                    desc.layout,
                    self.inner.owner,
                )?;
                if let Some(bound) = binding::write_entry(
                    &self.inner.raw,
                    &state.visible,
                    layout,
                    &record,
                    entry,
                    resource,
                )? {
                    roots.push(bound);
                }
                Ok(())
            },
        );
        if let Err(error) = written {
            binding::free_group(&mut state.visible, &record);
            // The references were taken before the writes and are dropped with
            // the record, which never reaches a pool.
            record.retained.clear();
            return Err(error);
        }
        // After the loop rather than inside it, because a dynamic binding's
        // address is the record's and the loop borrows the record to reach the
        // heaps.
        for (index, bound) in roots {
            if let Some(slot) = record.roots.get_mut(index) {
                *slot = bound;
            }
        }
        let handle = state.bind_groups.insert(record);
        Ok(handle::stamp(self.inner.owner, handle))
    }

    pub(super) fn update_bind_group_impl(
        &self,
        group: BindGroupHandle,
        entries: &[BindGroupEntry],
    ) -> Result<(), HalError> {
        let resolved = self.resolve_bindings(entries)?;
        let mut guard = self.state();
        let state = &mut *guard;
        // Resolved before the loop rather than inside it, so an *empty* batch
        // against a destroyed group is still the `InvalidHandle` it should be
        // rather than a silent success.
        let index = {
            let record = handle::lookup(&state.bind_groups, "bind group", group, self.inner.owner)?;
            record.layout
        };
        let mut roots: Vec<(usize, binding::BoundBuffer)> = Vec::new();
        for (entry, resource) in entries.iter().zip(&resolved) {
            let record = handle::lookup(&state.bind_groups, "bind group", group, self.inner.owner)?;
            let layout = handle::lookup(
                &state.bind_group_layouts,
                "bind group layout",
                index,
                self.inner.owner,
            )?;
            if let Some(bound) = binding::write_entry(
                &self.inner.raw,
                &state.visible,
                layout,
                record,
                entry,
                resource,
            )? {
                roots.push(bound);
            }
        }
        let slot = handle::local::<BindGroupRecord, _>("bind group", group, self.inner.owner)?;
        if let Some(record) = state.bind_groups.get_mut(slot) {
            record.retained.extend(retained(&resolved));
            // As `create_bind_group`: a root descriptor's address is state on
            // the record rather than a descriptor in a heap, so it is written
            // once the loop's borrow of the record has ended.
            for (index, bound) in roots {
                if let Some(root) = record.roots.get_mut(index) {
                    *root = bound;
                }
            }
        }
        Ok(())
    }

    pub(super) fn destroy_bind_group_impl(&self, group: BindGroupHandle) {
        let mut state = self.state();
        let Some(record) = handle::take_owned(&mut state.bind_groups, group, self.inner.owner)
        else {
            return;
        };
        binding::free_group(&mut state.visible, &record);
    }
}
