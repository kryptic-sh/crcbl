//! Bind group layouts and bind groups on the null device, and the checks
//! their entries are held to.

use super::*;

impl NullDevice {
    pub(super) fn create_bind_group_layout_impl(
        &self,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> Result<BindGroupLayoutHandle, HalError> {
        self.injected_create_failure()?;
        desc.check_entries(&self.caps, BackendKind::Null)?;
        let update_after_bind = desc
            .entries
            .iter()
            .any(|entry| entry.flags.contains(crate::BindingFlags::UPDATE_AFTER_BIND));
        let variable_binding = desc
            .entries
            .iter()
            .find(|entry| entry.flags.contains(crate::BindingFlags::VARIABLE_COUNT))
            .map(|entry| entry.binding);
        self.recorder
            .lock()
            .bind_group_layouts_created
            .push((desc.label.map(ToOwned::to_owned), desc.entries.to_vec()));
        Ok(self.insert(
            ObjectKind::BindGroupLayout,
            desc.label,
            Detail::BindGroupLayout {
                entries: desc.entries.to_vec(),
                update_after_bind,
                variable_binding,
            },
        ))
    }

    pub(super) fn create_bind_group_impl(
        &self,
        desc: &BindGroupDesc<'_>,
    ) -> Result<BindGroupHandle, HalError> {
        self.injected_create_failure()?;
        self.check(
            ObjectKind::BindGroupLayout,
            desc.layout.to_bits(),
            "bind group layout",
        )?;
        let layout = self.layout_of(desc.layout)?;
        // `variable_count` is what the *pool* is sized with on a real backend,
        // so an over-large one fails `vkAllocateDescriptorSets` with a VUID
        // rather than the named error the rest of the seam produces.
        if let Some(count) = desc.variable_count {
            let Some(binding) = layout.variable_binding else {
                return Err(HalError::InvalidDescriptor(
                    "BindGroupDesc::variable_count on a layout with no VARIABLE_COUNT binding"
                        .to_string(),
                ));
            };
            let ceiling = layout.binding_ceiling(binding, &self.caps);
            if count > ceiling {
                return Err(HalError::InvalidDescriptor(format!(
                    "variable_count {count} exceeds the {ceiling} descriptors binding {binding} \
                     declares"
                )));
            }
        }
        self.check_entries_against(&layout, desc.entries)?;
        Ok(self.insert(
            ObjectKind::BindGroup,
            desc.label,
            Detail::BindGroup {
                layout: desc.layout,
                update_after_bind: layout.update_after_bind,
                entries: desc.entries.to_vec(),
            },
        ))
    }

    pub(super) fn update_bind_group_impl(
        &self,
        group: BindGroupHandle,
        entries: &[BindGroupEntry],
    ) -> Result<(), HalError> {
        self.check(ObjectKind::BindGroup, group.to_bits(), "bind group")?;
        let (layout_handle, update_after_bind) = {
            let state = self.recorder.lock();
            let Some(object) = state.get(ObjectKind::BindGroup, group.to_bits()) else {
                return Err(HalError::invalid_handle("bind group", group));
            };
            let Detail::BindGroup {
                layout,
                update_after_bind,
                ..
            } = &object.detail
            else {
                unreachable!("a bind group handle always carries bind group detail");
            };
            (*layout, *update_after_bind)
        };
        if !update_after_bind {
            // The error `Device::update_bind_group` promises. Without the flag,
            // writing a set a pending command buffer might reference is
            // undefined behaviour, so refusing is the only safe answer — and
            // the null backend accepting it made the seam's own doc untestable.
            return Err(self.unsupported("update_bind_group on a layout without UPDATE_AFTER_BIND"));
        }
        let layout = self.layout_of(layout_handle)?;
        self.check_entries_against(&layout, entries)?;
        let mut state = self.recorder.lock();
        let Some(object) = state.get_mut(ObjectKind::BindGroup, group.to_bits()) else {
            return Err(HalError::invalid_handle("bind group", group));
        };
        let Detail::BindGroup { entries: bound, .. } = &mut object.detail else {
            unreachable!("a bind group handle always carries bind group detail");
        };
        for entry in entries {
            match bound
                .iter_mut()
                .find(|each| each.binding == entry.binding && each.array_index == entry.array_index)
            {
                Some(each) => *each = *entry,
                None => bound.push(*entry),
            }
        }
        state.bind_group_updates += 1;
        Ok(())
    }

    /// Snapshots a bind-group layout, so validation can run without holding the
    /// recorder lock across the resource lookups it also needs.
    pub(super) fn layout_of(
        &self,
        handle: BindGroupLayoutHandle,
    ) -> Result<LayoutRecord, HalError> {
        let state = self.recorder.lock();
        let Some(object) = state.get(ObjectKind::BindGroupLayout, handle.to_bits()) else {
            return Err(HalError::invalid_handle("bind group layout", handle));
        };
        let Detail::BindGroupLayout {
            entries,
            update_after_bind,
            variable_binding,
        } = &object.detail
        else {
            unreachable!("a layout handle always carries layout detail");
        };
        Ok(LayoutRecord {
            entries: entries.clone(),
            update_after_bind: *update_after_bind,
            variable_binding: *variable_binding,
        })
    }

    /// Checks every assignment against the layout it claims to fill.
    ///
    /// The three things a real backend checks and this one used not to: that
    /// the binding exists, that the array index is inside it, and that the
    /// resource is the right *kind*. Without them the null backend green-lit
    /// bind groups `crcbl-vk` rejects outright.
    fn check_entries_against(
        &self,
        layout: &LayoutRecord,
        entries: &[BindGroupEntry],
    ) -> Result<(), HalError> {
        for entry in entries {
            let Some(declared) = layout
                .entries
                .iter()
                .find(|slot| slot.binding == entry.binding)
            else {
                return Err(HalError::InvalidDescriptor(format!(
                    "bind group entry names binding {}, which the layout does not declare",
                    entry.binding
                )));
            };
            let ceiling = layout.binding_ceiling(entry.binding, &self.caps);
            if entry.array_index >= ceiling {
                return Err(HalError::InvalidDescriptor(format!(
                    "bind group entry writes index {} of binding {}, which holds {ceiling}",
                    entry.array_index, entry.binding
                )));
            }
            check_resource_kind(declared.kind, &entry.resource, entry.binding)?;
            self.check_binding(&entry.resource)?;
            self.check_shader_writable_memory(declared.kind, &entry.resource, entry.binding)?;
            self.check_binding_range(declared.kind, &entry.resource, entry.binding)?;
            self.check_binding_offset(declared.kind, &entry.resource, entry.binding)?;
        }
        Ok(())
    }

    /// Refuses a host-visible buffer filling a binding a shader can write.
    ///
    /// The seam's rule, stated on
    /// [`MemoryLocation`]: a buffer a shader writes is
    /// [`MemoryLocation::DeviceLocal`] and nothing else, because D3D12's upload
    /// and readback heaps admit no unordered access view. `crcbl-dx12` refuses
    /// it too, at the binding it builds the view for — but a violation that only
    /// that backend catches is one nobody sees until CI runs WARP, which has
    /// twice cost a device. The null backend is the reference implementation, so
    /// the class is refused here where every no-GPU test meets it.
    ///
    /// Read-only storage bindings are untouched: a host-visible buffer behind a
    /// `StructuredBuffer` is the engine's staged-table shape and legal on all
    /// four backends.
    ///
    /// The buffer's location is read from the record the seam already keeps,
    /// not inferred from whether it materialised bytes — that is a proxy, and
    /// the proxy is what the check would drift away from.
    fn check_shader_writable_memory(
        &self,
        kind: crate::BindingKind,
        resource: &crate::BindingResource,
        binding: u32,
    ) -> Result<(), HalError> {
        let (
            crate::BindingKind::StorageBuffer {
                read_only: false, ..
            },
            crate::BindingResource::Buffer { buffer, .. },
        ) = (kind, resource)
        else {
            return Ok(());
        };
        let state = self.recorder.lock();
        let Some(object) = state.get(ObjectKind::Buffer, buffer.to_bits()) else {
            return Err(HalError::invalid_handle("buffer", *buffer));
        };
        let Detail::Buffer { memory, .. } = &object.detail else {
            unreachable!("a buffer handle always carries buffer detail");
        };
        if matches!(memory, MemoryLocation::DeviceLocal) {
            return Ok(());
        }
        Err(HalError::InvalidDescriptor(format!(
            "binding {binding} is a writable storage buffer and was given a {memory:?} buffer; a \
             buffer a shader writes must be MemoryLocation::DeviceLocal, because D3D12's upload \
             and readback heaps refuse D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS at creation and \
             pin the resource to a state a shader cannot write from. Read-only storage bindings of \
             a host-visible buffer are unaffected"
        )))
    }

    /// Refuses a buffer range longer than the limit for the slot it fills.
    ///
    /// [`Limits::max_uniform_buffer_range`](crate::Limits::max_uniform_buffer_range)
    /// and
    /// [`Limits::max_storage_buffer_range`](crate::Limits::max_storage_buffer_range)
    /// are the two ceilings a bind group can exceed, and the one a caller is
    /// likeliest to walk into by accident: a uniform ceiling of 64 KiB is small
    /// enough that an ordinary table outgrows it, and the buffer itself was
    /// created without complaint because a buffer of that size is legal — it is
    /// binding *all of it* to a uniform slot that is not.
    ///
    /// [`BindingResource::WHOLE_BUFFER`](crate::BindingResource::WHOLE_BUFFER)
    /// is resolved against the buffer's own size before comparing, because that
    /// is what the backend does with it: a whole-buffer binding of a buffer over
    /// the ceiling is the same violation spelled without a number, and checking
    /// only explicit sizes would let the commonest spelling through.
    ///
    /// Vulkan states both as VUIDs on `VkDescriptorBufferInfo` rather than as
    /// errors, so a violation there is undefined behaviour caught by validation
    /// layers if they happen to be on; refusing here is what makes it a named
    /// error every no-GPU test meets.
    fn check_binding_range(
        &self,
        kind: crate::BindingKind,
        resource: &crate::BindingResource,
        binding: u32,
    ) -> Result<(), HalError> {
        let limits = &self.caps.limits;
        let (ceiling, what) = match kind {
            crate::BindingKind::UniformBuffer { .. } => {
                (limits.max_uniform_buffer_range, "max_uniform_buffer_range")
            }
            crate::BindingKind::StorageBuffer { .. } => {
                (limits.max_storage_buffer_range, "max_storage_buffer_range")
            }
            _ => return Ok(()),
        };
        let crate::BindingResource::Buffer {
            buffer,
            offset,
            size,
        } = resource
        else {
            return Ok(());
        };
        let state = self.recorder.lock();
        let Some(object) = state.get(ObjectKind::Buffer, buffer.to_bits()) else {
            return Err(HalError::invalid_handle("buffer", *buffer));
        };
        let Detail::Buffer { size: length, .. } = &object.detail else {
            unreachable!("a buffer handle always carries buffer detail");
        };
        let bound = if *size == crate::BindingResource::WHOLE_BUFFER {
            length.saturating_sub(*offset)
        } else {
            *size
        };
        if bound <= ceiling {
            return Ok(());
        }
        Err(HalError::InvalidDescriptor(format!(
            "binding {binding} is given {bound} bytes of a buffer, over this device's {what} of {ceiling}"
        )))
    }

    /// Refuses a buffer binding whose offset is not a multiple of the
    /// alignment its slot requires.
    ///
    /// [`crate::check_binding_offset_alignment`] is the rule; this resolves the
    /// offset out of the resource and hands it over. It needs no buffer record
    /// at all — the alignment turns on the *slot*, and the offset is in the
    /// descriptor — which is what makes it decidable here where every no-GPU
    /// test meets it. Before it existed, `crcbl-vk` and the two deferred
    /// backends each refused it and the reference implementation could not
    /// state the rule, so a misaligned offset was a bind group that this
    /// backend built and a driver later read from the wrong bytes.
    ///
    /// The bind-time half is [`crate::check_dynamic_offsets`], which
    /// `NullEncoder::bind_group` calls.
    fn check_binding_offset(
        &self,
        kind: crate::BindingKind,
        resource: &crate::BindingResource,
        binding: u32,
    ) -> Result<(), HalError> {
        let crate::BindingResource::Buffer { offset, .. } = resource else {
            return Ok(());
        };
        crate::check_binding_offset_alignment(&self.caps.limits, kind, binding, *offset)
    }

    fn check_binding(&self, resource: &crate::BindingResource) -> Result<(), HalError> {
        match resource {
            crate::BindingResource::Buffer { buffer, .. } => {
                self.check(ObjectKind::Buffer, buffer.to_bits(), "buffer")
            }
            crate::BindingResource::ImageView(view) => {
                self.check(ObjectKind::ImageView, view.to_bits(), "image view")
            }
            crate::BindingResource::Sampler(sampler) => {
                self.check(ObjectKind::Sampler, sampler.to_bits(), "sampler")
            }
        }
    }
}

/// A bind-group layout's declarations, copied out from under the lock.
#[derive(Debug)]
pub(super) struct LayoutRecord {
    pub(super) entries: Vec<crate::BindGroupLayoutEntry>,
    update_after_bind: bool,
    variable_binding: Option<u32>,
}

impl LayoutRecord {
    /// How many descriptors a binding actually holds.
    ///
    /// [`BindingFlags::VARIABLE_COUNT`](crate::BindingFlags::VARIABLE_COUNT)
    /// makes the declared `count` an upper bound, and
    /// [`BindGroupLayoutEntry::resolved_count`](crate::BindGroupLayoutEntry::resolved_count)
    /// is where the seam's `u32::MAX` becomes a number. Only the variable
    /// binding is resolved: every other binding holds exactly the length it
    /// declared, which is the bound a caller's `array_index` has to clear.
    fn binding_ceiling(&self, binding: u32, caps: &DeviceCaps) -> u32 {
        let Some(entry) = self.entries.iter().find(|slot| slot.binding == binding) else {
            return 0;
        };
        if self.variable_binding == Some(binding) {
            entry.resolved_count(&caps.limits)
        } else {
            entry.count
        }
    }
}

/// Whether a resource can fill a binding of that kind.
///
/// The same table `crcbl-vk`'s `check_resource_kind` uses, and for the same
/// reason: a mismatch must name the caller's binding number, not a descriptor
/// type in a driver message.
fn check_resource_kind(
    kind: crate::BindingKind,
    resource: &crate::BindingResource,
    binding: u32,
) -> Result<(), HalError> {
    use crate::{BindingKind as K, BindingResource as R};
    let ok = matches!(
        (kind, resource),
        (
            K::UniformBuffer { .. } | K::StorageBuffer { .. },
            R::Buffer { .. }
        ) | (
            K::SampledImage { .. } | K::StorageImage { .. },
            R::ImageView(_)
        ) | (K::Sampler { .. }, R::Sampler(_))
    );
    if ok {
        Ok(())
    } else {
        Err(HalError::InvalidDescriptor(format!(
            "binding {binding} is declared as {kind:?}, which cannot hold {resource:?}"
        )))
    }
}
