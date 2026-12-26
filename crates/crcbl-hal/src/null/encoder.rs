//! Null encoder validation and its `CommandEncoder` implementation.

use super::*;

impl NullEncoder {
    /// Records `command` after checking it is legal in the current scope.
    fn record(&mut self, command: Command) {
        let name = command.name();
        self.need_newest(name);
        match &command {
            Command::BeginRenderPass { .. } | Command::BeginComputePass { .. } => {
                if self.scope != Scope::Outside {
                    self.fail(ValidationError::NestedPass { command: name });
                }
                self.scope = match command {
                    Command::BeginComputePass { .. } => Scope::Compute,
                    _ => Scope::Render,
                };
            }
            Command::EndRenderPass => {
                if self.scope != Scope::Render {
                    self.fail(ValidationError::UnopenedPass { command: name });
                }
                self.scope = Scope::Outside;
            }
            Command::EndComputePass => {
                if self.scope != Scope::Compute {
                    self.fail(ValidationError::UnopenedPass { command: name });
                }
                self.scope = Scope::Outside;
            }
            _ => {}
        }
        self.commands.push(command);
    }

    fn fail(&self, error: ValidationError) {
        self.recorder.push_validation(error);
    }

    /// Requires this to be the newest encoder its device created — the
    /// one-recording-encoder rule [`Device::create_command_encoder`] states.
    fn need_newest(&mut self, command: &'static str) {
        if self.overtaken {
            return;
        }
        let newer = {
            let state = self.recorder.lock();
            match state.newest_encoder.get(&self.device_id) {
                Some((serial, label)) if *serial != self.serial => Some(label.clone()),
                _ => None,
            }
        };
        if let Some(newer) = newer {
            self.overtaken = true;
            self.fail(ValidationError::InterleavedEncoder {
                command,
                encoder: self.label.clone(),
                newer,
            });
        }
    }

    /// Requires an open render pass.
    fn need_render(&self, command: &'static str) {
        if self.scope != Scope::Render {
            self.fail(ValidationError::OutsidePass {
                command,
                expected: "render",
            });
        }
    }

    /// Requires an open compute pass.
    fn need_compute(&self, command: &'static str) {
        if self.scope != Scope::Compute {
            self.fail(ValidationError::OutsidePass {
                command,
                expected: "compute",
            });
        }
    }

    /// Requires some pass to be open — bindings are legal in either.
    fn need_any_pass(&self, command: &'static str) {
        if self.scope == Scope::Outside {
            self.fail(ValidationError::OutsidePass {
                command,
                expected: "render or compute",
            });
        }
    }

    /// Requires no pass to be open. Copies, barriers and query writes are
    /// forbidden inside dynamic rendering.
    fn need_outside(&self, command: &'static str) {
        if self.scope != Scope::Outside {
            self.fail(ValidationError::InsidePass { command });
        }
    }

    /// Checks a pass's [`PassTimestampWrites`], if it has any: the set must be
    /// this device's and live, the two indices must differ, and both must be
    /// queries the set actually holds.
    ///
    /// The seam has no free-standing timestamp call left to check, so this is
    /// where the graph's unit suite catches a mis-aimed timestamp without a GPU.
    fn need_timestamps(&self, command: &'static str, writes: Option<PassTimestampWrites>) {
        let Some(writes) = writes else { return };
        self.need_live(command, ObjectKind::QuerySet, writes.set.to_bits());
        if writes.beginning_of_pass == writes.end_of_pass {
            self.fail(ValidationError::CoincidentTimestamps {
                command,
                index: writes.beginning_of_pass,
            });
        }
        let state = self.recorder.lock();
        let Some(object) = state.get(ObjectKind::QuerySet, writes.set.to_bits()) else {
            // A dead or foreign handle, already reported by `need_live` above.
            return;
        };
        let Detail::QuerySet { count } = &object.detail else {
            unreachable!("a query set handle always carries query set detail");
        };
        let count = *count;
        for index in [writes.beginning_of_pass, writes.end_of_pass] {
            if index >= count {
                drop(state);
                self.fail(ValidationError::TimestampOutOfRange {
                    command,
                    index,
                    count,
                });
                return;
            }
        }
    }

    /// Requires an indirect draw's arguments to obey the seam's rules for
    /// stepping an array of argument structures — [`crate::indirect`].
    ///
    /// This backend resolves no driver object and can still answer all three
    /// rules, bounds included, because it recorded the buffer's size when it
    /// created it. That is the point of checking here: `crcbl-vk` needs a
    /// device to reach the same verdict, and this reaches it in a unit test.
    ///
    /// A refusal goes where [`report_indirect`](Self::report_indirect) sends
    /// it.
    fn need_indirect_arguments(
        &mut self,
        command: &'static str,
        draw: &DrawIndirect,
        indexed: bool,
    ) {
        let Some(length) = self.buffer_size(draw.args) else {
            // A dead or foreign handle, already reported by `need_live`. There
            // is no buffer to measure the arguments against.
            return;
        };
        self.report_indirect(
            command,
            plan_structures(draw, structure_bytes(indexed), length),
        );
    }

    /// [`need_indirect_arguments`](Self::need_indirect_arguments) for a **mesh**
    /// dispatch, whose argument structure is three words rather than a draw's
    /// four or five — [`plan_mesh_indirect`].
    ///
    /// Every other rule is the same one, because they are all rules about
    /// stepping an array of structures in a buffer rather than about what the
    /// structures say.
    fn need_mesh_indirect_arguments(&mut self, command: &'static str, draw: &DrawIndirect) {
        let Some(length) = self.buffer_size(draw.args) else {
            // A dead or foreign handle, already reported by `need_live`.
            return;
        };
        self.report_indirect(command, plan_mesh_indirect(draw, length));
    }

    /// [`need_indirect_arguments`](Self::need_indirect_arguments) for a
    /// count-limited draw, which is the same argument array plus the count word
    /// in a second buffer — [`plan_count_structures`].
    ///
    /// The count buffer is measured the same way and for the same reason: a
    /// count word hanging off the end of it is a draw count read from
    /// somebody else's memory, and no API reports it.
    fn need_indirect_count_arguments(
        &mut self,
        command: &'static str,
        draw: &DrawIndirectCount,
        indexed: bool,
    ) {
        let (Some(args_length), Some(count_length)) = (
            self.buffer_size(draw.args),
            self.buffer_size(draw.count_buffer),
        ) else {
            // A dead or foreign handle, already reported by `need_live`.
            return;
        };
        self.report_indirect(
            command,
            plan_count_structures(draw, structure_bytes(indexed), args_length, count_length),
        );
    }

    /// The size a live buffer of this device's was created with, or `None` for
    /// a handle that no longer resolves.
    ///
    /// **`size`, not `bytes.len()`**: only a mappable buffer keeps its
    /// contents, and an argument buffer is device-local everywhere it matters,
    /// so a length taken from `bytes` would be zero and would refuse every
    /// legitimate draw.
    fn buffer_size(&self, buffer: BufferHandle) -> Option<u64> {
        let state = self.recorder.lock();
        let object = state.get(ObjectKind::Buffer, buffer.to_bits())?;
        let Detail::Buffer { size, .. } = &object.detail else {
            unreachable!("a buffer handle always carries buffer detail");
        };
        Some(*size)
    }

    /// Records and remembers a refusal from [`crate::indirect`], and lets an
    /// accepted plan pass.
    ///
    /// A refusal goes two places. It is recorded, like every other violation,
    /// so a test sees the whole frame's worth; and it is remembered in
    /// [`failed`](Self::failed), because a recording method returns `()` and
    /// [`finish`](CommandEncoder::finish) is the first thing that can report
    /// it — the arrangement `create_command_encoder` already uses for a queue
    /// it cannot accept.
    fn report_indirect(
        &mut self,
        command: &'static str,
        planned: Result<Option<IndirectPlan>, HalError>,
    ) {
        let Err(error) = planned else {
            return;
        };
        self.report_refusal(error, |message| ValidationError::InvalidIndirectArguments {
            command,
            message,
        });
    }

    /// Requires a bind's dynamic offsets to obey the seam's rules for filling
    /// the dynamic-offset slots a layout declares —
    /// [`crate::check_dynamic_offsets`].
    ///
    /// This backend resolves no driver object and can still answer both rules,
    /// because it recorded the layout a bind group was created against and the
    /// slots that layout declares. That is the point of checking here:
    /// `crcbl-vk` needs a device and a `VkDescriptorSetLayout` to reach the
    /// same verdict, and this reaches it in a unit test.
    ///
    /// A refusal goes where [`report_indirect`](Self::report_indirect) sends
    /// one, and for the same reason.
    fn need_dynamic_offsets(
        &mut self,
        command: &'static str,
        group: BindGroupHandle,
        offsets: &[u32],
    ) {
        let Some(dynamic) = self.dynamic_slots(group) else {
            // A dead or foreign bind group, already reported by `need_live` —
            // or a layout destroyed since the group was built, which is legal
            // everywhere and leaves nothing to measure the offsets against.
            return;
        };
        let Err(error) = crate::check_dynamic_offsets(&self.limits, &dynamic, offsets) else {
            return;
        };
        self.report_refusal(error, |message| ValidationError::InvalidDynamicOffsets {
            command,
            message,
        });
    }

    /// The dynamic-offset slots of the layout a bind group was created
    /// against, sorted by binding number, or `None` if either handle no longer
    /// resolves.
    ///
    /// The sort is the seam's rule rather than tidiness:
    /// [`CommandEncoder::bind_group`] states that `dynamic_offsets` is
    /// positional and in binding order, so this order is what makes offset *i*
    /// the one belonging to slot *i*.
    fn dynamic_slots(&self, group: BindGroupHandle) -> Option<Vec<BindGroupLayoutEntry>> {
        let state = self.recorder.lock();
        let object = state.get(ObjectKind::BindGroup, group.to_bits())?;
        let Detail::BindGroup { layout, .. } = &object.detail else {
            unreachable!("a bind group handle always carries bind group detail");
        };
        let layout = state.get(ObjectKind::BindGroupLayout, layout.to_bits())?;
        let Detail::BindGroupLayout { entries, .. } = &layout.detail else {
            unreachable!("a bind group layout handle always carries layout detail");
        };
        let mut dynamic: Vec<BindGroupLayoutEntry> = entries
            .iter()
            .copied()
            .filter(|entry| {
                matches!(
                    entry.kind,
                    BindingKind::UniformBuffer { dynamic: true }
                        | BindingKind::StorageBuffer { dynamic: true, .. }
                )
            })
            .collect();
        dynamic.sort_by_key(|entry| entry.binding);
        Some(dynamic)
    }

    /// Records and remembers a refusal a unit-returning recording method
    /// cannot return.
    ///
    /// The two places above both need it, and `wrap` is the only part that
    /// differs: which [`ValidationError`] the refusal is recorded as. The
    /// message itself is the seam's own, unchanged, so the recorded violation
    /// and the [`HalError`] `finish` returns say the same thing.
    fn report_refusal(&mut self, error: HalError, wrap: impl FnOnce(String) -> ValidationError) {
        let message = match error {
            // The seam's checks document `InvalidDescriptor` as the only
            // refusal they have; anything else still crosses rather than being
            // dropped.
            HalError::InvalidDescriptor(message) => message,
            other => other.to_string(),
        };
        self.fail(wrap(message.clone()));
        if self.failed.is_none() {
            self.failed = Some(HalError::InvalidDescriptor(message));
        }
    }

    /// Requires a handle to still resolve *and* to belong to this device.
    fn need_live(&self, command: &'static str, kind: ObjectKind, bits: u64) {
        let state = self.recorder.lock();
        if state.is_owned_by(kind, bits, self.device_id) {
            return;
        }
        let error = if state.is_live(kind, bits) {
            ValidationError::ForeignHandle {
                command,
                kind,
                bits,
            }
        } else {
            ValidationError::DeadHandle {
                command,
                kind,
                bits,
            }
        };
        drop(state);
        self.fail(error);
    }
}

impl CommandEncoder for NullEncoder {
    fn begin_debug_label(&mut self, label: &str) {
        self.record(Command::BeginDebugLabel(label.to_string()));
    }

    fn end_debug_label(&mut self) {
        self.record(Command::EndDebugLabel);
    }

    fn insert_debug_marker(&mut self, label: &str) {
        self.record(Command::DebugMarker(label.to_string()));
    }

    fn pipeline_barrier(&mut self, barriers: &Barriers<'_>) {
        self.need_outside("Barrier");
        for barrier in barriers.buffers {
            self.need_live("Barrier", ObjectKind::Buffer, barrier.buffer.to_bits());
        }
        for barrier in barriers.images {
            self.need_live("Barrier", ObjectKind::Image, barrier.image.to_bits());
        }
        self.record(Command::Barrier {
            buffers: barriers.buffers.to_vec(),
            images: barriers.images.to_vec(),
            global: barriers.global,
        });
    }

    fn copy_buffer_to_buffer(&mut self, copy: &BufferCopy) {
        self.need_outside("CopyBufferToBuffer");
        self.need_live("CopyBufferToBuffer", ObjectKind::Buffer, copy.src.to_bits());
        self.need_live("CopyBufferToBuffer", ObjectKind::Buffer, copy.dst.to_bits());
        self.record(Command::CopyBufferToBuffer(*copy));
    }

    fn copy_buffer_to_image(&mut self, copy: &BufferImageCopy) {
        self.need_outside("CopyBufferToImage");
        self.need_live(
            "CopyBufferToImage",
            ObjectKind::Buffer,
            copy.buffer.to_bits(),
        );
        self.need_live("CopyBufferToImage", ObjectKind::Image, copy.image.to_bits());
        self.record(Command::CopyBufferToImage(*copy));
    }

    fn copy_image_to_buffer(&mut self, copy: &BufferImageCopy) {
        self.need_outside("CopyImageToBuffer");
        self.need_live("CopyImageToBuffer", ObjectKind::Image, copy.image.to_bits());
        self.need_live(
            "CopyImageToBuffer",
            ObjectKind::Buffer,
            copy.buffer.to_bits(),
        );
        self.record(Command::CopyImageToBuffer(*copy));
    }

    fn copy_image_to_image(&mut self, copy: &ImageCopy) {
        self.need_outside("CopyImageToImage");
        self.need_live("CopyImageToImage", ObjectKind::Image, copy.src.to_bits());
        self.need_live("CopyImageToImage", ObjectKind::Image, copy.dst.to_bits());
        self.record(Command::CopyImageToImage(*copy));
    }

    fn clear_buffer(&mut self, buffer: BufferHandle, offset: u64, size: u64) {
        self.need_outside("ClearBuffer");
        self.need_live("ClearBuffer", ObjectKind::Buffer, buffer.to_bits());
        self.record(Command::ClearBuffer {
            buffer,
            offset,
            size,
        });
    }

    fn begin_render_pass(&mut self, desc: &RenderPassDesc<'_>) {
        for attachment in desc.color_attachments {
            self.need_live(
                "BeginRenderPass",
                ObjectKind::ImageView,
                attachment.view.to_bits(),
            );
            if let Some(resolve) = attachment.resolve {
                self.need_live("BeginRenderPass", ObjectKind::ImageView, resolve.to_bits());
            }
        }
        if let Some(attachment) = desc.depth_stencil_attachment {
            self.need_live(
                "BeginRenderPass",
                ObjectKind::ImageView,
                attachment.view.to_bits(),
            );
        }
        self.need_timestamps("BeginRenderPass", desc.timestamp_writes);
        if let Some(writes) = desc.statistics_writes {
            self.need_live(
                "BeginRenderPass",
                ObjectKind::QuerySet,
                writes.set.to_bits(),
            );
        }
        self.record(Command::BeginRenderPass {
            label: desc.label.map(ToOwned::to_owned),
            color_attachments: desc.color_attachments.to_vec(),
            depth_stencil_attachment: desc.depth_stencil_attachment,
            render_area: desc.render_area,
            timestamp_writes: desc.timestamp_writes,
            statistics_writes: desc.statistics_writes,
        });
    }

    fn end_render_pass(&mut self) {
        self.record(Command::EndRenderPass);
    }

    fn set_viewport(&mut self, viewport: &Viewport) {
        self.need_render("SetViewport");
        self.record(Command::SetViewport(*viewport));
    }

    fn set_scissor(&mut self, rect: &Rect2d) {
        self.need_render("SetScissor");
        self.record(Command::SetScissor(*rect));
    }

    fn set_stencil_reference(&mut self, reference: u32) {
        self.need_render("SetStencilReference");
        self.record(Command::SetStencilReference(reference));
    }

    fn bind_graphics_pipeline(&mut self, pipeline: GraphicsPipelineHandle) {
        self.need_render("BindGraphicsPipeline");
        self.need_live(
            "BindGraphicsPipeline",
            ObjectKind::GraphicsPipeline,
            pipeline.to_bits(),
        );
        self.record(Command::BindGraphicsPipeline(pipeline));
    }

    fn bind_index_buffer(&mut self, buffer: BufferHandle, offset: u64, format: IndexFormat) {
        self.need_render("BindIndexBuffer");
        self.need_live("BindIndexBuffer", ObjectKind::Buffer, buffer.to_bits());
        self.record(Command::BindIndexBuffer {
            buffer,
            offset,
            format,
        });
    }

    fn bind_group(
        &mut self,
        slot: u32,
        group: BindGroupHandle,
        dynamic_offsets: &[u32],
        _layout: PipelineLayoutHandle,
    ) {
        self.need_any_pass("BindGroup");
        self.need_live("BindGroup", ObjectKind::BindGroup, group.to_bits());
        self.need_dynamic_offsets("BindGroup", group, dynamic_offsets);
        self.record(Command::BindGroup {
            slot,
            group,
            dynamic_offsets: dynamic_offsets.to_vec(),
        });
    }

    fn push_constants(
        &mut self,
        stages: ShaderStages,
        offset: u32,
        data: &[u8],
        _layout: PipelineLayoutHandle,
    ) {
        self.need_any_pass("PushConstants");
        self.record(Command::PushConstants {
            stages,
            offset,
            len: data.len(),
        });
    }

    fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        self.need_render("Draw");
        self.record(Command::Draw {
            vertices,
            instances,
        });
    }

    fn draw_indexed(&mut self, indices: Range<u32>, base_vertex: i32, instances: Range<u32>) {
        self.need_render("DrawIndexed");
        self.record(Command::DrawIndexed {
            indices,
            base_vertex,
            instances,
        });
    }

    fn draw_indirect(&mut self, draw: &DrawIndirect) {
        self.need_render("DrawIndirect");
        self.need_live("DrawIndirect", ObjectKind::Buffer, draw.args.to_bits());
        self.need_indirect_arguments("DrawIndirect", draw, false);
        self.record(Command::DrawIndirect(*draw));
    }

    fn draw_indexed_indirect(&mut self, draw: &DrawIndirect) {
        self.need_render("DrawIndexedIndirect");
        self.need_live(
            "DrawIndexedIndirect",
            ObjectKind::Buffer,
            draw.args.to_bits(),
        );
        self.need_indirect_arguments("DrawIndexedIndirect", draw, true);
        self.record(Command::DrawIndexedIndirect(*draw));
    }

    fn draw_indirect_count(&mut self, draw: &DrawIndirectCount) {
        self.need_render("DrawIndirectCount");
        self.need_live("DrawIndirectCount", ObjectKind::Buffer, draw.args.to_bits());
        self.need_live(
            "DrawIndirectCount",
            ObjectKind::Buffer,
            draw.count_buffer.to_bits(),
        );
        self.need_indirect_count_arguments("DrawIndirectCount", draw, false);
        self.record(Command::DrawIndirectCount(*draw));
    }

    fn draw_indexed_indirect_count(&mut self, draw: &DrawIndirectCount) {
        self.need_render("DrawIndexedIndirectCount");
        self.need_live(
            "DrawIndexedIndirectCount",
            ObjectKind::Buffer,
            draw.args.to_bits(),
        );
        self.need_live(
            "DrawIndexedIndirectCount",
            ObjectKind::Buffer,
            draw.count_buffer.to_bits(),
        );
        self.need_indirect_count_arguments("DrawIndexedIndirectCount", draw, true);
        self.record(Command::DrawIndexedIndirectCount(*draw));
    }

    fn draw_mesh_tasks(&mut self, x: u32, y: u32, z: u32) {
        // A draw, so `need_render` rather than `need_compute` — the three
        // counts are workgroups, but they are workgroups of a stage that emits
        // fragments.
        self.need_render("DrawMeshTasks");
        self.record(Command::DrawMeshTasks { x, y, z });
    }

    fn draw_mesh_tasks_indirect(&mut self, draw: &DrawIndirect) {
        // A draw for `draw_mesh_tasks`' reason, and a live-buffer check for
        // `draw_indexed_indirect`'s: the argument buffer is the whole of what
        // this call names, so a dead handle here is a frame that reads its
        // group counts from nothing.
        self.need_render("DrawMeshTasksIndirect");
        self.need_live(
            "DrawMeshTasksIndirect",
            ObjectKind::Buffer,
            draw.args.to_bits(),
        );
        self.need_mesh_indirect_arguments("DrawMeshTasksIndirect", draw);
        self.record(Command::DrawMeshTasksIndirect(*draw));
    }

    fn begin_compute_pass(&mut self, desc: &ComputePassDesc<'_>) {
        self.need_timestamps("BeginComputePass", desc.timestamp_writes);
        if let Some(writes) = desc.statistics_writes {
            self.need_live(
                "BeginComputePass",
                ObjectKind::QuerySet,
                writes.set.to_bits(),
            );
        }
        self.record(Command::BeginComputePass {
            label: desc.label.map(ToOwned::to_owned),
            timestamp_writes: desc.timestamp_writes,
            statistics_writes: desc.statistics_writes,
        });
    }

    fn end_compute_pass(&mut self) {
        self.record(Command::EndComputePass);
    }

    fn bind_compute_pipeline(&mut self, pipeline: ComputePipelineHandle) {
        self.need_compute("BindComputePipeline");
        self.need_live(
            "BindComputePipeline",
            ObjectKind::ComputePipeline,
            pipeline.to_bits(),
        );
        self.record(Command::BindComputePipeline(pipeline));
    }

    fn dispatch(&mut self, x: u32, y: u32, z: u32) {
        self.need_compute("Dispatch");
        self.record(Command::Dispatch { x, y, z });
    }

    fn dispatch_indirect(&mut self, args: BufferHandle, offset: u64) {
        self.need_compute("DispatchIndirect");
        self.need_live("DispatchIndirect", ObjectKind::Buffer, args.to_bits());
        self.record(Command::DispatchIndirect { args, offset });
    }

    fn reset_query_set(&mut self, set: QuerySetHandle, range: Range<u32>) {
        self.need_outside("ResetQuerySet");
        self.need_live("ResetQuerySet", ObjectKind::QuerySet, set.to_bits());
        self.record(Command::ResetQuerySet { set, range });
    }

    fn resolve_query_set(
        &mut self,
        set: QuerySetHandle,
        range: Range<u32>,
        dst: BufferHandle,
        dst_offset: u64,
    ) {
        self.need_outside("ResolveQuerySet");
        self.need_live("ResolveQuerySet", ObjectKind::QuerySet, set.to_bits());
        self.need_live("ResolveQuerySet", ObjectKind::Buffer, dst.to_bits());
        self.record(Command::ResolveQuerySet {
            set,
            range,
            dst,
            dst_offset,
        });
    }

    fn finish(mut self: Box<Self>) -> Result<CommandBufferHandle, HalError> {
        self.need_newest("Finish");
        if let Some(error) = self.failed {
            return Err(error);
        }
        if self.scope != Scope::Outside {
            // Recorded *and* returned. The seam's `finish` doc names an
            // unclosed pass as an `Err` case and `crcbl-vk` returns one, so a
            // null backend that answered `Ok` let CI green-light a command
            // stream Vulkan refuses to end at all — `vkEndCommandBuffer` with
            // a `vkCmdBeginRendering` outstanding is itself illegal.
            self.fail(ValidationError::UnclosedPass);
            return Err(HalError::InvalidDescriptor(
                "finish with a pass still open".to_string(),
            ));
        }
        let mut state = self.recorder.lock();
        let command_buffer: CommandBufferHandle = state.insert_owned(
            ObjectKind::CommandBuffer,
            self.device_id,
            self.label.clone(),
            Detail::None,
        );
        for command in self.commands {
            state.events.push(Event::Command {
                command_buffer,
                command,
            });
        }
        state.events.push(Event::Finished {
            label: self.label,
            command_buffer,
        });
        Ok(command_buffer)
    }
}
