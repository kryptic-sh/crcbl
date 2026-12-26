//! `NullDevice`'s handle checks and its `Device` implementation.

use super::*;

impl NullDevice {
    /// Resolves a handle against an expected owner.
    ///
    /// Three outcomes, kept distinct because their fixes differ: resolved,
    /// resolved-but-someone-else's ([`HalError::ForeignObject`]), and gone
    /// ([`HalError::InvalidHandle`]).
    fn check_owner(
        &self,
        kind: ObjectKind,
        bits: u64,
        name: &'static str,
        owner: u64,
    ) -> Result<(), HalError> {
        self.check_lost()?;
        let state = self.recorder.lock();
        if state.is_owned_by(kind, bits, owner) {
            Ok(())
        } else if state.is_live(kind, bits) {
            Err(HalError::ForeignObject { kind: name, bits })
        } else {
            Err(HalError::InvalidHandle { kind: name, bits })
        }
    }

    /// Resolves a device-owned handle.
    fn check(&self, kind: ObjectKind, bits: u64, name: &'static str) -> Result<(), HalError> {
        self.check_owner(kind, bits, name, self.device_id)
    }

    /// Fails once [`Recorder::lose_device`] has been called, and thereafter.
    ///
    /// One insertion point rather than one per method: [`check_owner`] and
    /// [`check_queue`] are the two funnels every fallible call that names a
    /// handle already passes through, so gating them is what makes a lost
    /// device lost everywhere at once — and it lands the error in the right
    /// vocabulary for free, since the presentation calls wrap what they return
    /// in [`SurfaceError::Hal`], which is exactly what `crcbl-vk`'s
    /// `surface_error` does with `VK_ERROR_DEVICE_LOST`.
    ///
    /// [`check_owner`]: Self::check_owner
    /// [`check_queue`]: Self::check_queue
    fn check_lost(&self) -> Result<(), HalError> {
        match self.recorder.lock().lost_device.clone() {
            Some(message) => Err(HalError::DeviceLost(message)),
            None => Ok(()),
        }
    }

    /// Resolves a swapchain handle for one of the three calls a frame makes on
    /// it, and reports the out-of-date latch first.
    ///
    /// `acquire_next_frame`, `present` and `wait_until_presented` all have to
    /// answer the same way while the surface has moved under the swapchain —
    /// that is what makes a resize storm a storm rather than one bad call — so
    /// they ask in one place instead of three.
    ///
    /// The handle is resolved *before* the latch is read, so a swapchain that
    /// was destroyed still reports its own bug rather than an out-of-date one;
    /// and a lost device beats both, through [`check_lost`](Self::check_lost)
    /// inside the resolve.
    fn check_current(&self, swapchain: SwapchainHandle) -> Result<(), SurfaceError> {
        self.check(ObjectKind::Swapchain, swapchain.to_bits(), "swapchain")
            .map_err(SurfaceError::Hal)?;
        if self.recorder.lock().swapchain_out_of_date {
            return Err(SurfaceError::OutOfDate);
        }
        Ok(())
    }

    /// Resolves an instance-owned handle — surfaces, and only surfaces.
    fn check_instance_owned(
        &self,
        kind: ObjectKind,
        bits: u64,
        name: &'static str,
    ) -> Result<(), HalError> {
        self.check_owner(kind, bits, name, self.instance_id)
    }

    /// Resolves one pipeline stage: its module handle, and that the module can
    /// actually supply the entry point the stage names.
    ///
    /// The second half only bites a module that offered DXIL. That is the one
    /// artifact format with a container *per entry point*, so it is the one a
    /// call site can under-supply — offering the vertex container and not the
    /// fragment one leaves every other backend working and D3D12 with no
    /// bytecode for half the pipeline. Every real backend that consumes DXIL
    /// refuses that; saying so here means the no-GPU suite catches it on a
    /// machine with no D3D12, which is where these call sites are written.
    ///
    /// A module with no DXIL at all is not held to anything: it made no claim,
    /// and the backends that read its SPIR-V, WGSL or MSL find every entry
    /// point inside the one artifact.
    fn check_stage(&self, stage: crate::ShaderEntry<'_>) -> Result<(), HalError> {
        let bits = stage.module.to_bits();
        self.check(ObjectKind::ShaderModule, bits, "shader module")?;
        let state = self.recorder.lock();
        let Some(Detail::ShaderModule { dxil }) = state
            .get(ObjectKind::ShaderModule, bits)
            .map(|object| &object.detail)
        else {
            return Ok(());
        };
        if dxil.is_empty() || dxil.iter().any(|(name, _)| name == stage.entry_point) {
            return Ok(());
        }
        Err(HalError::ShaderCompilation(format!(
            "shader module `{label}` offers DXIL for {held}, and this stage names `{wanted}`; a \
             DXIL container is compiled for one entry point, so a module used at two stages has \
             to offer a container for each",
            label = state
                .get(ObjectKind::ShaderModule, bits)
                .and_then(|object| object.label.as_deref())
                .unwrap_or("<unlabelled>"),
            held = dxil
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            wanted = stage.entry_point,
        )))
    }

    /// Files a pipeline that has passed every check in
    /// [`Recorder::pipelines_created`], resolving its layout's sets and each
    /// stage's DXIL container while the handles are still live.
    fn record_pipeline(
        &self,
        label: Option<&str>,
        layout: PipelineLayoutHandle,
        stages: &[(ShaderStages, crate::ShaderEntry<'_>)],
    ) {
        let mut state = self.recorder.lock();
        let (sets, push_constants) = match state
            .get(ObjectKind::PipelineLayout, layout.to_bits())
            .map(|object| &object.detail)
        {
            Some(Detail::PipelineLayout {
                sets,
                push_constants,
            }) => (sets.clone(), *push_constants),
            _ => unreachable!("every caller checked the pipeline layout handle first"),
        };
        let stages = stages
            .iter()
            .map(|(stage, entry)| StageRecord {
                stage: *stage,
                entry_point: entry.entry_point.to_owned(),
                dxil: match state
                    .get(ObjectKind::ShaderModule, entry.module.to_bits())
                    .map(|object| &object.detail)
                {
                    Some(Detail::ShaderModule { dxil }) => dxil
                        .iter()
                        .find(|(name, _)| name == entry.entry_point)
                        .map(|(_, bytes)| bytes.clone()),
                    _ => None,
                },
            })
            .collect();
        state.pipelines_created.push(PipelineRecord {
            label: label.map(ToOwned::to_owned),
            sets,
            push_constants,
            stages,
        });
    }

    fn insert<T>(&self, kind: ObjectKind, label: Option<&str>, detail: Detail) -> Handle<T> {
        self.recorder.lock().insert_owned(
            kind,
            self.device_id,
            label.map(ToOwned::to_owned),
            detail,
        )
    }

    /// Destroys a handle, but only if this device owns it.
    ///
    /// One lock for the check and the removal — see `destroy_surface`.
    fn remove(&self, kind: ObjectKind, bits: u64) {
        let mut state = self.recorder.lock();
        if state.is_owned_by(kind, bits, self.device_id) {
            state.remove(kind, bits);
        }
    }

    /// The injected failure [`Recorder::fail_create_after`] owes, if this
    /// creation is the one it falls on.
    fn injected_create_failure(&self) -> Result<(), HalError> {
        if self.recorder.take_create_failure() {
            Err(HalError::OutOfDeviceMemory)
        } else {
            Ok(())
        }
    }

    fn unsupported(&self, what: &'static str) -> HalError {
        HalError::Unsupported {
            backend: BackendKind::Null,
            what,
        }
    }

    /// The checks a raster and a mesh pipeline share.
    ///
    /// Everything after the geometry stages is identical between the two —
    /// same layout, same fragment stage, same attachment formats, same
    /// rasteriser state — so the two `create_*_pipeline` methods differ only in
    /// the stages they resolve and the capability they demand. Splitting it
    /// this way is what keeps a fix to one of these checks from landing in one
    /// pipeline kind and not the other.
    fn check_raster_state(
        &self,
        layout: PipelineLayoutHandle,
        fragment: Option<crate::ShaderEntry<'_>>,
        color_targets: &[crate::ColorTargetState],
        primitive: crate::PrimitiveState,
        depth_stencil: Option<crate::DepthStencilState>,
    ) -> Result<(), HalError> {
        self.check(
            ObjectKind::PipelineLayout,
            layout.to_bits(),
            "pipeline layout",
        )?;
        if let Some(fragment) = fragment {
            self.check_stage(fragment)?;
        }
        if color_targets.len() > self.caps.limits.max_color_attachments as usize {
            return Err(HalError::InvalidDescriptor(format!(
                "{} colour targets exceeds max_color_attachments {}",
                color_targets.len(),
                self.caps.limits.max_color_attachments
            )));
        }
        if primitive.polygon_mode == crate::PolygonMode::Line
            && !self.caps.features.contains(Features::POLYGON_MODE_LINE)
        {
            return Err(self.unsupported("wireframe polygon mode"));
        }
        if primitive.depth_clamp && !self.caps.features.contains(Features::DEPTH_CLAMP) {
            return Err(self.unsupported("depth clamping"));
        }
        if let Some(depth) = depth_stencil
            && !depth.format.is_depth_stencil()
        {
            return Err(HalError::InvalidDescriptor(format!(
                "{:?} is not a depth/stencil format",
                depth.format
            )));
        }
        Ok(())
    }

    /// Whether this device has a queue of `kind` at all.
    fn has_queue(&self, kind: QueueKind) -> bool {
        match kind {
            QueueKind::Graphics => true,
            QueueKind::Compute => self
                .adapter_features
                .contains(Features::ASYNC_COMPUTE_QUEUE),
            QueueKind::Transfer => self.adapter_features.contains(Features::TRANSFER_QUEUE),
        }
    }

    /// Resolves a queue handle against *this* device.
    ///
    /// Obligation 3 covers queues too. `submit`, `present` and
    /// `create_command_encoder` used to ignore the argument entirely, so a
    /// handle from another device — or a hand-made one — submitted happily.
    fn check_queue(&self, queue: QueueHandle) -> Result<(), HalError> {
        self.check_lost()?;
        let bits = queue.to_bits();
        let Some(index) = queue_index_of(self.device_id, queue) else {
            // Another device's queue handle is well-formed but not ours; a
            // hand-made one is neither, and there is no way to tell them apart
            // from the bits, so the more specific error is the honest one only
            // when the shape is right.
            return Err(if queue.generation() == 1 {
                HalError::ForeignObject {
                    kind: "queue",
                    bits,
                }
            } else {
                HalError::InvalidHandle {
                    kind: "queue",
                    bits,
                }
            });
        };
        let kind = match index {
            0 => QueueKind::Graphics,
            1 => QueueKind::Compute,
            2 => QueueKind::Transfer,
            _ => {
                return Err(HalError::InvalidHandle {
                    kind: "queue",
                    bits,
                });
            }
        };
        if self.has_queue(kind) {
            Ok(())
        } else {
            Err(HalError::InvalidHandle {
                kind: "queue",
                bits,
            })
        }
    }
}

impl Device for NullDevice {
    fn backend(&self) -> BackendKind {
        BackendKind::Null
    }

    fn caps(&self) -> DeviceCaps {
        self.caps
    }

    fn preferred_geometry_path(&self) -> crate::GeometryPath {
        self.geometry_preference
            .unwrap_or_else(|| self.caps.geometry_path())
    }

    /// What this recorder does with each seam behaviour.
    ///
    /// **"Supported" here means recorded faithfully, not executed.** This
    /// backend has no GPU, so a [`Support::Yes`] is the claim that the call is
    /// accepted with all of its arguments and appears in the stream a test reads
    /// back — which is exactly the property the graph's unit suite asserts
    /// against, and all a recorder can promise.
    ///
    /// The refusals are the ones this backend already has, and every one of them
    /// is a feature the preset did not grant: `NullInstance::portable` and
    /// `NullInstance::gpu_driven` differ, so this answer differs between two
    /// devices of the same backend, which is the shape a real backend's answer
    /// has too.
    ///
    /// Exhaustive with no wildcard arm, and `deny`-ed as such: a capability
    /// added to the enum has to be answered here as well as in the five GPU
    /// backends, because a recorder that silently accepted a command nothing
    /// implements would be the first place the rot could hide.
    #[deny(clippy::wildcard_enum_match_arm)]
    fn supports(&self, capability: Capability) -> Support {
        let has = self.caps.features;
        // One place the "the preset did not grant it" sentence is written, so
        // fourteen arms cannot word it fourteen ways.
        let gated = |feature: Features, why: &'static str| -> Support {
            Support::granted(has, feature, why)
        };

        match capability {
            // Recorded verbatim, arguments and all.
            Capability::BufferFillZero
            | Capability::ImageToImageCopy
            | Capability::DepthImageCopy
            | Capability::MsaaResolveAttachment
            | Capability::StencilReference
            | Capability::IndirectArgumentPaddedStride
            | Capability::BinarySemaphore
            | Capability::TimelineWaitBeforeSignal
            | Capability::StorageImageBinding => Support::Yes,
            // `update_bind_group` is refused per *layout*, on the UPDATE_AFTER_BIND
            // flag it was built with, so the backend has the operation.
            Capability::UpdateBindGroup => Support::Yes,
            Capability::DrawIndirectCount => gated(
                Features::DRAW_INDIRECT_COUNT,
                "this preset did not grant DRAW_INDIRECT_COUNT",
            ),
            Capability::MeshShading => gated(
                Features::MESH_SHADER,
                "this preset did not grant MESH_SHADER",
            ),
            Capability::TaskShaderStage => gated(
                Features::TASK_SHADER,
                "this preset did not grant TASK_SHADER",
            ),
            Capability::PushConstants => gated(
                Features::PUSH_CONSTANTS,
                "this preset did not grant PUSH_CONSTANTS",
            ),
            Capability::BindlessDescriptorArray => gated(
                Features::DESCRIPTOR_INDEXING,
                "this preset did not grant DESCRIPTOR_INDEXING",
            ),
            Capability::PolygonModeLine => gated(
                Features::POLYGON_MODE_LINE,
                "this preset did not grant POLYGON_MODE_LINE",
            ),
            Capability::DepthClamp => gated(
                Features::DEPTH_CLAMP,
                "this preset did not grant DEPTH_CLAMP",
            ),
            Capability::SamplerAnisotropy => gated(
                Features::SAMPLER_ANISOTROPY,
                "this preset did not grant SAMPLER_ANISOTROPY",
            ),
            Capability::TimestampQuery => gated(
                Features::TIMESTAMP_QUERY,
                "this preset did not grant TIMESTAMP_QUERY",
            ),
            // Not a preset question, unlike every gate around it: this
            // recorder refuses the kind whatever it was granted, because what
            // is missing is a verb on `CommandEncoder` rather than a feature on
            // a device. See `crate::NO_OCCLUSION_QUERY_VERB`, and
            // `create_query_set` below, which refuses the same set.
            Capability::OcclusionQuery => Support::No(crate::NO_OCCLUSION_QUERY_VERB),
            Capability::PipelineStatisticsQuery => gated(
                Features::PIPELINE_STATISTICS_QUERY,
                "this preset did not grant PIPELINE_STATISTICS_QUERY",
            ),
            // Whatever it was granted: this recorder executes nothing, so there
            // is no GPU clock to read, and the trait's refusal is its answer.
            Capability::GpuClock => Support::No(crate::NO_GPU_CLOCK),
            Capability::TimelineSemaphore
            | Capability::CpuTimelineWait
            | Capability::CpuTimelineSignal => gated(
                Features::TIMELINE_SEMAPHORE,
                "this preset did not grant TIMELINE_SEMAPHORE",
            ),
        }
    }

    /// Whatever [`Recorder::report_device_error`] queued, oldest first.
    ///
    /// Nothing in this backend fails on its own — it is a recorder, not a
    /// driver — so every error here was put there by a test that wants to see
    /// what its caller does with one.
    fn take_error(&self) -> Option<String> {
        self.recorder.take_device_error()
    }

    fn queue(&self, kind: QueueKind) -> Option<QueueHandle> {
        self.has_queue(kind)
            .then(|| queue_handle(self.device_id, queue_kind_index(kind)))
    }

    // --- resources ---

    fn create_buffer(&self, desc: &BufferDesc<'_>) -> Result<BufferHandle, HalError> {
        self.injected_create_failure()?;
        if desc.size == 0 {
            return Err(HalError::InvalidDescriptor(
                "buffer size must be non-zero".to_string(),
            ));
        }
        let bytes = if desc.memory.is_mappable() {
            vec![
                0u8;
                usize::try_from(desc.size).map_err(|_| {
                    HalError::InvalidDescriptor("mappable buffer larger than usize".to_string())
                })?
            ]
        } else {
            Vec::new()
        };
        Ok(self.insert(
            ObjectKind::Buffer,
            desc.label,
            Detail::Buffer {
                size: desc.size,
                memory: desc.memory,
                bytes,
            },
        ))
    }

    fn destroy_buffer(&self, buffer: BufferHandle) {
        self.remove(ObjectKind::Buffer, buffer.to_bits());
    }

    fn write_buffer(&self, buffer: BufferHandle, offset: u64, data: &[u8]) -> Result<(), HalError> {
        self.check(ObjectKind::Buffer, buffer.to_bits(), "buffer")?;
        let mut state = self.recorder.lock();
        let Some(object) = state.get_mut(ObjectKind::Buffer, buffer.to_bits()) else {
            return Err(HalError::invalid_handle("buffer", buffer));
        };
        let Detail::Buffer {
            size,
            memory,
            bytes,
        } = &mut object.detail
        else {
            unreachable!("a buffer handle always carries buffer detail");
        };
        if *memory != MemoryLocation::HostUpload {
            return Err(HalError::InvalidDescriptor(format!(
                "write_buffer needs HostUpload memory, buffer is {memory:?}"
            )));
        }
        let start = usize::try_from(offset)
            .map_err(|_| HalError::InvalidDescriptor("offset exceeds usize".to_string()))?;
        let end = start
            .checked_add(data.len())
            .ok_or_else(|| HalError::InvalidDescriptor("offset + len overflows".to_string()))?;
        if end as u64 > *size {
            return Err(HalError::InvalidDescriptor(format!(
                "write of {} bytes at {offset} exceeds the {size}-byte buffer",
                data.len(),
            )));
        }
        bytes[start..end].copy_from_slice(data);
        state.events.push(Event::BufferWritten {
            buffer,
            offset,
            len: data.len(),
        });
        Ok(())
    }

    fn request_readback(&self, desc: &ReadbackDesc<'_>) -> Result<ReadbackHandle, HalError> {
        self.injected_create_failure()?;
        self.check(ObjectKind::Buffer, desc.buffer.to_bits(), "buffer")?;
        if let Some(wait) = desc.after {
            self.check(ObjectKind::Semaphore, wait.semaphore.to_bits(), "semaphore")?;
        }
        // Re-resolved under a fresh lock, so a concurrent `destroy_buffer` in
        // the gap since `check` is an `InvalidHandle` rather than a panic:
        // `Device` is `&self + Send + Sync`, so that gap is reachable.
        let (memory, buffer_size) = {
            let state = self.recorder.lock();
            let Some(object) = state.get(ObjectKind::Buffer, desc.buffer.to_bits()) else {
                return Err(HalError::invalid_handle("buffer", desc.buffer));
            };
            let Detail::Buffer { size, memory, .. } = &object.detail else {
                unreachable!("a buffer handle always carries buffer detail");
            };
            (*memory, *size)
        };
        if memory != MemoryLocation::HostReadback {
            return Err(HalError::InvalidDescriptor(format!(
                "readback needs HostReadback memory, buffer is {memory:?}"
            )));
        }
        let end = desc
            .offset
            .checked_add(desc.size)
            .ok_or_else(|| HalError::InvalidDescriptor("offset + size overflows".to_string()))?;
        if end > buffer_size {
            return Err(HalError::InvalidDescriptor(format!(
                "readback of {} bytes at {} exceeds the {buffer_size}-byte buffer",
                desc.size, desc.offset
            )));
        }
        let mut state = self.recorder.lock();
        let polls_remaining = state.readback_latency;
        let handle = state.insert_owned(
            ObjectKind::Readback,
            self.device_id,
            desc.label.map(ToOwned::to_owned),
            Detail::Readback {
                buffer: desc.buffer,
                offset: desc.offset,
                size: desc.size,
                polls_remaining,
            },
        );
        state.events.push(Event::ReadbackRequested {
            buffer: desc.buffer,
            offset: desc.offset,
            size: desc.size,
        });
        Ok(handle)
    }

    fn poll_readback(
        &self,
        readback: ReadbackHandle,
        out: &mut [u8],
    ) -> Result<ReadbackState, HalError> {
        self.check(ObjectKind::Readback, readback.to_bits(), "readback")?;
        let (buffer, offset, ready) = {
            let mut state = self.recorder.lock();
            let Some(object) = state.get_mut(ObjectKind::Readback, readback.to_bits()) else {
                return Err(HalError::invalid_handle("readback", readback));
            };
            let Detail::Readback {
                buffer,
                offset,
                size,
                polls_remaining,
            } = &mut object.detail
            else {
                unreachable!("a readback handle always carries readback detail");
            };
            // The descriptor check happens *before* the simulated latency
            // advances. A rejected poll must not consume one: a caller whose
            // slice is the wrong length would otherwise see the configured
            // latency shortened by however many times it got the length wrong,
            // which makes the latency it is being tested against a lie.
            if out.len() as u64 != *size {
                return Err(HalError::InvalidDescriptor(format!(
                    "poll_readback needs a {size}-byte slice, got {}",
                    out.len()
                )));
            }
            let ready = *polls_remaining == 0;
            if !ready {
                *polls_remaining -= 1;
            }
            (*buffer, *offset, ready)
        };
        if !ready {
            return Ok(ReadbackState::Pending);
        }
        // The source buffer may have been destroyed between request and poll,
        // which is a caller bug and must be reported rather than read.
        self.check(ObjectKind::Buffer, buffer.to_bits(), "buffer")?;
        let mut state = self.recorder.lock();
        let Some(object) = state.get(ObjectKind::Buffer, buffer.to_bits()) else {
            return Err(HalError::invalid_handle("buffer", buffer));
        };
        let Detail::Buffer { bytes, .. } = &object.detail else {
            unreachable!("a buffer handle always carries buffer detail");
        };
        let start = usize::try_from(offset)
            .map_err(|_| HalError::InvalidDescriptor("offset exceeds usize".to_string()))?;
        out.copy_from_slice(&bytes[start..start + out.len()]);
        let len = out.len();
        state.events.push(Event::BufferRead {
            buffer,
            offset,
            len,
        });
        Ok(ReadbackState::Ready)
    }

    fn destroy_readback(&self, readback: ReadbackHandle) {
        self.remove(ObjectKind::Readback, readback.to_bits());
    }

    fn create_image(&self, desc: &ImageDesc<'_>) -> Result<ImageHandle, HalError> {
        self.injected_create_failure()?;
        // Every rule this used to spell out inline is now `ImageDesc::check`,
        // on the seam, so a backend that wants them does not copy them. The
        // messages are the ones that were here; this backend is the reference
        // the others are compared against, so they had to stay exact.
        desc.check(&self.caps.limits)?;
        // `depth_or_layers` is the *depth* of a 3D image and the array-layer
        // count of every other type, so a volume has one array layer however
        // deep it is. Filing the raw field would make every 3D image look
        // `depth` layers deep to `ImageViewDesc::check`, which is the one
        // reading of this field that turns the rule into nonsense.
        let layers = if desc.image_type == ImageType::D3 {
            1
        } else {
            desc.extent.depth_or_layers
        };
        Ok(self.insert(
            ObjectKind::Image,
            desc.label,
            Detail::Image {
                format: desc.format,
                mip_levels: desc.mip_levels,
                layers,
            },
        ))
    }

    fn destroy_image(&self, image: ImageHandle) {
        self.remove(ObjectKind::Image, image.to_bits());
    }

    fn create_image_view(&self, desc: &ImageViewDesc<'_>) -> Result<ImageViewHandle, HalError> {
        self.injected_create_failure()?;
        self.check(ObjectKind::Image, desc.image.to_bits(), "image")?;
        // The seam's subresource rule, which this backend could not state
        // before: `create_image` filed `Detail::None`, so neither count was
        // anywhere to be read and a view of mips the image never had was
        // served here while `crcbl-mtl` and `crcbl-dx12` refused it.
        let (image_format, mip_levels, layers) = {
            let state = self.recorder.lock();
            let Some(object) = state.get(ObjectKind::Image, desc.image.to_bits()) else {
                return Err(HalError::invalid_handle("image", desc.image));
            };
            let Detail::Image {
                format,
                mip_levels,
                layers,
            } = &object.detail
            else {
                unreachable!("an image handle always carries image detail");
            };
            (*format, *mip_levels, *layers)
        };
        desc.check(image_format, mip_levels, layers)?;
        Ok(self.insert(ObjectKind::ImageView, desc.label, Detail::None))
    }

    fn destroy_image_view(&self, view: ImageViewHandle) {
        self.remove(ObjectKind::ImageView, view.to_bits());
    }

    fn create_sampler(&self, desc: &SamplerDesc<'_>) -> Result<SamplerHandle, HalError> {
        self.injected_create_failure()?;
        // The ceiling is the rule this backend already had, now stated once on
        // the seam with the message that was here. The floor is the one it did
        // not: `crcbl-vk`, `crcbl-mtl` and `crcbl-dx12` all refused an
        // anisotropy below the value that disables it while this backend — the
        // reference the others are compared against — served it.
        desc.check_anisotropy_floor()?;
        desc.check_anisotropy_ceiling(&self.caps.limits)?;
        Ok(self.insert(ObjectKind::Sampler, desc.label, Detail::None))
    }

    fn destroy_sampler(&self, sampler: SamplerHandle) {
        self.remove(ObjectKind::Sampler, sampler.to_bits());
    }

    // --- shaders and pipelines ---

    /// Accepts every format the seam defines and records which ones it was
    /// handed.
    ///
    /// The null backend compiles nothing, so it is the one backend with no
    /// reason to prefer a format — and that is what makes it the place a test
    /// asserts what a *caller* supplied. See
    /// [`Recorder::shader_modules_created`](crate::null::Recorder::shader_modules_created).
    fn create_shader_module(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        self.injected_create_failure()?;
        let sources = desc.provided();
        if sources.is_empty() {
            // Every real backend rejects this too; saying so here means the
            // no-GPU suite catches a call site that stopped passing artifacts.
            return Err(desc.unusable(ShaderSources::all()));
        }
        // The SPIR-V magic number. Checking it costs nothing and catches the
        // classic "passed bytes where words were wanted" mistake, which
        // otherwise surfaces as a driver error at P1. Only when SPIR-V was
        // offered at all: a WGSL-only module is legal and has no magic number.
        const SPIRV_MAGIC: u32 = 0x0723_0203;
        if let Some(&word) = desc.spirv.first()
            && word != SPIRV_MAGIC
        {
            return Err(HalError::ShaderCompilation(format!(
                "not SPIR-V: first word is {word:#010x}, expected {SPIRV_MAGIC:#010x}"
            )));
        }
        self.recorder
            .lock()
            .shader_modules_created
            .push((desc.label.map(ToOwned::to_owned), sources));
        Ok(self.insert(
            ObjectKind::ShaderModule,
            desc.label,
            Detail::ShaderModule {
                dxil: desc
                    .dxil
                    .iter()
                    .map(|(entry_point, bytes)| ((*entry_point).to_owned(), bytes.to_vec()))
                    .collect(),
            },
        ))
    }

    fn destroy_shader_module(&self, module: ShaderModuleHandle) {
        self.remove(ObjectKind::ShaderModule, module.to_bits());
    }

    fn create_bind_group_layout(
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

    fn destroy_bind_group_layout(&self, layout: BindGroupLayoutHandle) {
        self.remove(ObjectKind::BindGroupLayout, layout.to_bits());
    }

    fn create_bind_group(&self, desc: &BindGroupDesc<'_>) -> Result<BindGroupHandle, HalError> {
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

    fn update_bind_group(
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

    fn destroy_bind_group(&self, group: BindGroupHandle) {
        self.remove(ObjectKind::BindGroup, group.to_bits());
    }

    fn create_pipeline_layout(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        self.injected_create_failure()?;
        for layout in desc.bind_group_layouts {
            self.check(
                ObjectKind::BindGroupLayout,
                layout.to_bits(),
                "bind group layout",
            )?;
        }
        if desc.bind_group_layouts.len() > self.caps.limits.max_bind_groups as usize {
            return Err(HalError::InvalidDescriptor(format!(
                "{} bind groups exceeds max_bind_groups {}",
                desc.bind_group_layouts.len(),
                self.caps.limits.max_bind_groups
            )));
        }
        if let Some(range) = desc.push_constants {
            if !self.caps.features.contains(Features::PUSH_CONSTANTS) {
                // Loudly, at layout creation — not by silently dropping the
                // writes later. This is the trap the seam exists to make
                // visible.
                return Err(self.unsupported("push constants"));
            }
            range
                .stages
                .check_supported(self.caps.features, BackendKind::Null)?;
            // Saturating, not wrapping: `PushConstantRange { offset: u32::MAX,
            // size: 1 }` panicked in debug and wrapped to 0 in release, and 0
            // then *passed* the check it was supposed to fail.
            let end = range.offset.saturating_add(range.size);
            if end > self.caps.limits.max_push_constant_size {
                return Err(HalError::InvalidDescriptor(format!(
                    "push constant range ends at {end} but max_push_constant_size is {}",
                    self.caps.limits.max_push_constant_size
                )));
            }
        }
        let sets = desc
            .bind_group_layouts
            .iter()
            .map(|layout| self.layout_of(*layout).map(|record| record.entries))
            .collect::<Result<_, _>>()?;
        Ok(self.insert(
            ObjectKind::PipelineLayout,
            desc.label,
            Detail::PipelineLayout {
                sets,
                push_constants: desc.push_constants,
            },
        ))
    }

    fn destroy_pipeline_layout(&self, layout: PipelineLayoutHandle) {
        self.remove(ObjectKind::PipelineLayout, layout.to_bits());
    }

    fn create_graphics_pipeline(
        &self,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.injected_create_failure()?;
        self.check_stage(desc.vertex)?;
        self.check_raster_state(
            desc.layout,
            desc.fragment,
            desc.color_targets,
            desc.primitive,
            desc.depth_stencil,
        )?;
        let mut stages = vec![(ShaderStages::VERTEX, desc.vertex)];
        stages.extend(desc.fragment.map(|entry| (ShaderStages::FRAGMENT, entry)));
        self.record_pipeline(desc.label, desc.layout, &stages);
        // **The vertex stage is filed rather than dropped**, which is what makes
        // "this pass runs that entry point" a question with a no-GPU answer —
        // see [`Detail::GraphicsPipeline`], which carries the argument.
        Ok(self.insert(
            ObjectKind::GraphicsPipeline,
            desc.label,
            Detail::GraphicsPipeline {
                vertex_entry: desc.vertex.entry_point.to_owned(),
            },
        ))
    }

    fn create_mesh_pipeline(
        &self,
        desc: &MeshPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.injected_create_failure()?;
        // Before anything else, so a device modelling the absent capability
        // refuses for the reason the caller needs to hear rather than tripping
        // over a stale handle first.
        if !self.caps.features.contains(Features::MESH_SHADER) {
            return Err(self.unsupported("mesh shading without Features::MESH_SHADER"));
        }
        if desc.task.is_some() && !self.caps.features.contains(Features::TASK_SHADER) {
            return Err(self.unsupported("a task stage without Features::TASK_SHADER"));
        }
        // The half of a workgroup-size check that needs no device, which this
        // recorder is exactly the shape to perform; see
        // `MeshPipelineDesc::check_workgroup_sizes`.
        desc.check_workgroup_sizes()?;
        self.check_stage(desc.mesh)?;
        if let Some(task) = desc.task {
            self.check_stage(task)?;
        }
        self.check_raster_state(
            desc.layout,
            desc.fragment,
            desc.color_targets,
            desc.primitive,
            desc.depth_stencil,
        )?;
        let mut stages: Vec<_> = desc
            .task
            .map(|entry| (ShaderStages::TASK, entry))
            .into_iter()
            .collect();
        stages.push((ShaderStages::MESH, desc.mesh));
        stages.extend(desc.fragment.map(|entry| (ShaderStages::FRAGMENT, entry)));
        self.record_pipeline(desc.label, desc.layout, &stages);
        // The same pool as a raster pipeline, because the seam gives the two
        // one handle type — see `MeshPipelineDesc`'s decision note. `Detail::None`
        // beside the raster arm's `Detail::GraphicsPipeline` and it is not an
        // omission: this pipeline has no vertex stage to record.
        Ok(self.insert(ObjectKind::GraphicsPipeline, desc.label, Detail::None))
    }

    fn destroy_graphics_pipeline(&self, pipeline: GraphicsPipelineHandle) {
        self.remove(ObjectKind::GraphicsPipeline, pipeline.to_bits());
    }

    fn create_compute_pipeline(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        self.injected_create_failure()?;
        if !self.caps.features.contains(Features::COMPUTE) {
            return Err(self.unsupported("compute shaders"));
        }
        self.check(
            ObjectKind::PipelineLayout,
            desc.layout.to_bits(),
            "pipeline layout",
        )?;
        self.check_stage(desc.compute)?;
        // This recorder has no module contents to compare the declared size
        // against, so it checks the half that needs none: a size the device's
        // own limits could not launch.
        desc.check_workgroup_size(&self.caps.limits)?;
        self.record_pipeline(
            desc.label,
            desc.layout,
            &[(ShaderStages::COMPUTE, desc.compute)],
        );
        Ok(self.insert(ObjectKind::ComputePipeline, desc.label, Detail::None))
    }

    fn destroy_compute_pipeline(&self, pipeline: ComputePipelineHandle) {
        self.remove(ObjectKind::ComputePipeline, pipeline.to_bits());
    }

    // --- queries ---

    fn create_query_set(&self, desc: &QuerySetDesc<'_>) -> Result<QuerySetHandle, HalError> {
        self.injected_create_failure()?;
        desc.kind.check_supported(BackendKind::Null)?;
        let required = match desc.kind {
            QueryKind::Timestamp => Features::TIMESTAMP_QUERY,
            QueryKind::Occlusion => Features::OCCLUSION_QUERY,
            QueryKind::PipelineStatistics => Features::PIPELINE_STATISTICS_QUERY,
        };
        if !self.caps.features.contains(required) {
            return Err(self.unsupported("this query kind"));
        }
        if desc.count == 0 {
            return Err(HalError::InvalidDescriptor(
                "query set must hold at least one query".to_string(),
            ));
        }
        Ok(self.insert(
            ObjectKind::QuerySet,
            desc.label,
            Detail::QuerySet { count: desc.count },
        ))
    }

    fn destroy_query_set(&self, set: QuerySetHandle) {
        self.remove(ObjectKind::QuerySet, set.to_bits());
    }

    fn query_results(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<(), HalError> {
        self.check(ObjectKind::QuerySet, set.to_bits(), "query set")?;
        let count = {
            let state = self.recorder.lock();
            let Some(object) = state.get(ObjectKind::QuerySet, set.to_bits()) else {
                return Err(HalError::invalid_handle("query set", set));
            };
            let Detail::QuerySet { count } = &object.detail else {
                unreachable!("a query set handle always carries query set detail");
            };
            *count
        };
        // The range check `Device::query_results` documents. It was impossible
        // before: `first_query` was ignored and the set's size was not even
        // stored, so the null backend accepted ranges `crcbl-vk` rejects.
        let end = u64::from(first_query) + out.len() as u64;
        if end > u64::from(count) {
            return Err(HalError::InvalidDescriptor(format!(
                "query range {first_query}..{end} exceeds the set's {count} queries"
            )));
        }
        // Zeros, as a device without timestamp support would report: the
        // profiler HUD degrades rather than breaking.
        out.fill(0);
        Ok(())
    }

    // --- synchronisation ---

    fn create_semaphore(&self, desc: &SemaphoreDesc<'_>) -> Result<SemaphoreHandle, HalError> {
        self.injected_create_failure()?;
        if matches!(desc.kind, SemaphoreKind::Timeline { .. })
            && !self.caps.features.contains(Features::TIMELINE_SEMAPHORE)
        {
            return Err(self.unsupported("timeline semaphores"));
        }
        let (timeline, value) = match desc.kind {
            SemaphoreKind::Timeline { initial_value } => (true, initial_value),
            SemaphoreKind::Binary => (false, 0),
        };
        Ok(self.insert(
            ObjectKind::Semaphore,
            desc.label,
            Detail::Semaphore { timeline, value },
        ))
    }

    fn destroy_semaphore(&self, semaphore: SemaphoreHandle) {
        self.remove(ObjectKind::Semaphore, semaphore.to_bits());
    }

    /// The value this timeline has reached, starting at the one it was created
    /// with.
    ///
    /// Both a host signal and a *submission's* signal move it. A submission
    /// moves it the instant it is recorded, because work that does not execute
    /// takes no time to complete — see this backend's `submit`, which is where
    /// that choice is argued.
    fn semaphore_value(&self, semaphore: SemaphoreHandle) -> Result<u64, HalError> {
        self.check(ObjectKind::Semaphore, semaphore.to_bits(), "semaphore")?;
        let state = self.recorder.lock();
        let Some(Detail::Semaphore { timeline, value }) = state
            .get(ObjectKind::Semaphore, semaphore.to_bits())
            .map(|object| &object.detail)
        else {
            // `check` above released the lock, so another thread could have
            // destroyed it in between. That is the same outcome as passing a
            // dead handle, and it is reported as one.
            return Err(HalError::invalid_handle("semaphore", semaphore));
        };
        if !*timeline {
            return Err(self.unsupported("a binary semaphore has no value to read"));
        }
        Ok(*value)
    }

    /// Signals the timeline from the host, and refuses a value that does not
    /// move it forwards.
    ///
    /// The one call on this backend whose *rule* is executed rather than
    /// recorded, and it has to be: the seam's guarantee is that a caller which
    /// signals backwards is told so on every backend, and a recorder that
    /// accepted it would be the one place the mistake is invisible.
    fn signal_semaphore(&self, semaphore: SemaphoreHandle, value: u64) -> Result<(), HalError> {
        self.check(ObjectKind::Semaphore, semaphore.to_bits(), "semaphore")?;
        let mut state = self.recorder.lock();
        let Some(Detail::Semaphore {
            timeline,
            value: held,
        }) = state
            .get_mut(ObjectKind::Semaphore, semaphore.to_bits())
            .map(|object| &mut object.detail)
        else {
            return Err(HalError::invalid_handle("semaphore", semaphore));
        };
        if !*timeline {
            return Err(self.unsupported("a binary semaphore has no value to signal"));
        }
        if value <= *held {
            return Err(timeline_goes_backwards(value, *held));
        }
        *held = value;
        Ok(())
    }

    /// Answers against the values the timelines have actually reached, and
    /// never blocks.
    ///
    /// `timeout_ns` is ignored because there is nothing to wait *for*: a
    /// submission's signals land the moment it is recorded, so every value that
    /// is ever going to arrive has already arrived by the time this is called.
    /// The answer is therefore immediate in both directions — `Ok(true)` once
    /// every wait's value has been reached, and `Ok(false)` — the seam's
    /// spelling of `vkWaitSemaphores`' `VK_TIMEOUT` — for a value nothing has
    /// signalled.
    ///
    /// It used to answer `Ok(true)` unconditionally, on the grounds that
    /// nothing is ever outstanding here. That is the one answer a caller cannot
    /// check its own sequencing against: a wait on a value no signal will ever
    /// produce — the mistake that deadlocks a real device — read as satisfied.
    fn wait_semaphores(&self, waits: &[SemaphoreWait], _timeout_ns: u64) -> Result<bool, HalError> {
        // Every `check` before the lock, never under it: `check` takes the
        // recorder itself, and this mutex is not reentrant. `signal_semaphore`
        // one method up is written in this order for the same reason.
        for wait in waits {
            self.check(ObjectKind::Semaphore, wait.semaphore.to_bits(), "semaphore")?;
        }
        let mut state = self.recorder.lock();
        let mut reached = true;
        for wait in waits {
            let Some(Detail::Semaphore { timeline, value }) = state
                .get(ObjectKind::Semaphore, wait.semaphore.to_bits())
                .map(|object| &object.detail)
            else {
                return Err(HalError::invalid_handle("semaphore", wait.semaphore));
            };
            // The refusal every real backend makes, and the one this backend
            // already makes in `signal_semaphore`: a binary semaphore carries no
            // value, so a CPU wait has nothing to compare against. Answering
            // `Ok(true)` said a wait no device will accept had been satisfied.
            if !*timeline {
                return Err(self.unsupported("a binary semaphore cannot be waited on from the CPU"));
            }
            // Not an early `return`: a wait list holding both an unreached
            // timeline and a binary semaphore has to report the refusal, and
            // returning the verdict here would decide the call on whichever
            // came first in the slice.
            if wait.value > *value {
                reached = false;
            }
        }
        state.events.push(Event::SemaphoresWaited {
            waits: waits.to_vec(),
            reached,
        });
        Ok(reached)
    }

    /// Records the wait and returns at once — nothing here is ever outstanding.
    ///
    /// The one method that names no handle and can still fail, which is why the
    /// device-loss gate is spelled out here rather than reached through
    /// [`NullDevice::check_lost`]'s two funnels. `vkDeviceWaitIdle` reports
    /// `VK_ERROR_DEVICE_LOST` for the same reason: waiting for a dead device to
    /// finish is not something that can succeed.
    fn wait_idle(&self) -> Result<(), HalError> {
        self.check_lost()?;
        self.recorder.lock().events.push(Event::WaitedIdle);
        Ok(())
    }

    // --- commands ---

    fn create_command_encoder(&self, desc: &CommandEncoderDesc<'_>) -> Box<dyn CommandEncoder> {
        let serial = {
            let mut state = self.recorder.lock();
            let serial = state.encoders_created;
            state.encoders_created += 1;
            state
                .newest_encoder
                .insert(self.device_id, (serial, desc.label.map(ToOwned::to_owned)));
            serial
        };
        Box::new(NullEncoder {
            serial,
            overtaken: false,
            recorder: self.recorder.clone(),
            device_id: self.device_id,
            limits: self.caps.limits,
            label: desc.label.map(ToOwned::to_owned),
            commands: Vec::new(),
            scope: Scope::Outside,
            // There is no error path out of `create_command_encoder`, so a
            // queue that is not this device's is remembered and reported by
            // `finish` — exactly what `crcbl-vk` does when its command pool
            // cannot be created.
            failed: self.check_queue(desc.queue).err(),
        })
    }

    fn destroy_command_buffer(&self, buffer: CommandBufferHandle) {
        self.remove(ObjectKind::CommandBuffer, buffer.to_bits());
    }

    /// Records the submission and applies its signals at once.
    ///
    /// **A device that runs no work completes it instantly**, so the timeline
    /// values `submit.signals` names are reached before this returns — the same
    /// place a real queue reaches them, compressed to zero. The alternative,
    /// recording the signal and leaving the counter behind, would make every
    /// value a submission produces one that never arrives, which is the
    /// `SilentlyIgnored` verdict
    /// [`Capability::TimelineSemaphore`] exists to catch and which this backend
    /// claims not to be.
    ///
    /// The queue-side [`SubmitInfo::waits`] are recorded and not evaluated:
    /// [`Capability::TimelineWaitBeforeSignal`] says a submission may wait on a
    /// value nothing has signalled yet, so a wait here is not a rule to check.
    ///
    /// # Errors
    ///
    /// The handle checks, and [`HalError::InvalidDescriptor`] for a signal that
    /// does not move a timeline forwards — the rule
    /// [`Device::signal_semaphore`] already enforces, applied to the other way a
    /// timeline can be driven so that `submit` is not the one path that can move
    /// one backwards. Every signal is validated before any is applied, so a
    /// refused submission records no event and leaves every counter where it
    /// was.
    fn submit(&self, queue: QueueHandle, submit: &SubmitInfo<'_>) -> Result<(), HalError> {
        self.check_queue(queue)?;
        for buffer in submit.command_buffers {
            self.check(
                ObjectKind::CommandBuffer,
                buffer.to_bits(),
                "command buffer",
            )?;
        }
        for wait in submit.waits {
            self.check(ObjectKind::Semaphore, wait.semaphore.to_bits(), "semaphore")?;
        }
        for signal in submit.signals {
            self.check(
                ObjectKind::Semaphore,
                signal.semaphore.to_bits(),
                "semaphore",
            )?;
        }
        let mut state = self.recorder.lock();
        // Resolved and checked first, so a refused submission records nothing
        // and changes nothing — the order `reconfigure_swapchain` puts its own
        // failure in, for the same reason.
        let mut advanced: Vec<(u64, u64)> = Vec::new();
        for signal in submit.signals {
            let bits = signal.semaphore.to_bits();
            let Some(Detail::Semaphore {
                timeline: true,
                value: held,
            }) = state
                .get(ObjectKind::Semaphore, bits)
                .map(|object| &object.detail)
            else {
                // A binary semaphore — the swapchain's acquire/present pair is
                // where they come from — carries no value, so it is signalled
                // by being recorded and there is nothing to advance.
                continue;
            };
            // A second signal on the same semaphore in one batch measures
            // against the first, not against the counter both started from,
            // or an out-of-order pair would pass and land backwards anyway.
            let held = advanced
                .iter()
                .rev()
                .find(|(seen, _)| *seen == bits)
                .map_or(*held, |(_, pending)| *pending);
            if signal.value <= held {
                return Err(timeline_goes_backwards(signal.value, held));
            }
            advanced.push((bits, signal.value));
        }
        for (bits, value) in advanced {
            let Some(Detail::Semaphore { value: held, .. }) = state
                .get_mut(ObjectKind::Semaphore, bits)
                .map(|object| &mut object.detail)
            else {
                unreachable!("the pass above resolved these bits to a timeline semaphore");
            };
            *held = value;
        }
        state.events.push(Event::Submitted {
            queue,
            command_buffers: submit.command_buffers.to_vec(),
            waits: submit.waits.to_vec(),
            signals: submit.signals.to_vec(),
        });
        Ok(())
    }

    // --- presentation ---

    fn create_swapchain(&self, desc: &SwapchainDesc<'_>) -> Result<SwapchainHandle, SurfaceError> {
        self.check_instance_owned(ObjectKind::Surface, desc.surface.to_bits(), "surface")
            .map_err(SurfaceError::Hal)?;
        if desc.extent.0 == 0 || desc.extent.1 == 0 {
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                "swapchain extent must be non-zero".to_string(),
            )));
        }
        let ring = self.build_ring(desc)?;
        Ok(self.insert(ObjectKind::Swapchain, desc.label, ring))
    }

    fn reconfigure_swapchain(
        &self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> Result<(), SurfaceError> {
        // First, so a faulted call records nothing and changes nothing — the
        // property `GpuContext::set_pacing`'s rollback asserts on.
        if self.recorder.take_reconfigure_failure() {
            return Err(SurfaceError::Hal(HalError::OutOfDeviceMemory));
        }
        if desc.extent.0 == 0 || desc.extent.1 == 0 {
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                "swapchain extent must be non-zero".to_string(),
            )));
        }
        self.check(ObjectKind::Swapchain, swapchain.to_bits(), "swapchain")
            .map_err(SurfaceError::Hal)?;

        // Reissue the whole ring — images, views *and* semaphores — which is
        // what a real backend does, since `crcbl-vk` recreates the
        // `VkSwapchainKHR`. A caller that wrongly held one of those handles
        // across a resize therefore fails here, on the backend that needs no
        // GPU, rather than on the one that does.
        //
        // Built **before** anything old is destroyed. The other order looks
        // tidier and is wrong: `build_ring` can fail (an extent past
        // `max_image_2d`), and a failed reconfigure that had already destroyed
        // the old ring would leave the swapchain naming dead handles — a call
        // that returned `Err` having broken the object it was given.
        let fresh = self.build_ring(desc)?;

        let stale = {
            let mut state = self.recorder.lock();
            let Some(object) = state.get_mut(ObjectKind::Swapchain, swapchain.to_bits()) else {
                return Err(SurfaceError::Hal(HalError::invalid_handle(
                    "swapchain",
                    swapchain,
                )));
            };
            let previous = core::mem::replace(&mut object.detail, fresh);
            // The rebuild is what clears the out-of-date latch, so a caller
            // that handles the resize gets a working swapchain back and one
            // that ignores it keeps being told. Here rather than at the top of
            // the method: a reconfigure that failed rebuilt nothing.
            state.swapchain_out_of_date = false;
            state.events.push(Event::Reconfigured {
                swapchain,
                extent: desc.extent,
            });
            previous
        };

        let Detail::Swapchain {
            images,
            views,
            acquire_semaphores,
            present_semaphores,
            ..
        } = stale
        else {
            unreachable!("a swapchain handle always carries swapchain detail");
        };
        // Views before images: a view must not outlive what it views.
        for view in views {
            self.destroy_image_view(view);
        }
        for image in images {
            self.destroy_image(image);
        }
        for semaphore in acquire_semaphores
            .into_iter()
            .chain(present_semaphores)
            .flatten()
        {
            self.destroy_semaphore(semaphore);
        }
        Ok(())
    }

    fn destroy_swapchain(&self, swapchain: SwapchainHandle) {
        let owned = {
            let state = self.recorder.lock();
            match state
                .get(ObjectKind::Swapchain, swapchain.to_bits())
                .map(|object| &object.detail)
            {
                Some(Detail::Swapchain {
                    images,
                    views,
                    acquire_semaphores,
                    present_semaphores,
                    ..
                }) => Some((
                    images.clone(),
                    views.clone(),
                    acquire_semaphores.clone(),
                    present_semaphores.clone(),
                )),
                _ => None,
            }
        };
        if let Some((images, views, acquires, presents)) = owned {
            // Views before images: the seam says every view of an image must
            // already be destroyed when the image is.
            for view in views {
                self.destroy_image_view(view);
            }
            for image in images {
                self.destroy_image(image);
            }
            for semaphore in acquires.into_iter().chain(presents).flatten() {
                self.destroy_semaphore(semaphore);
            }
        }
        self.remove(ObjectKind::Swapchain, swapchain.to_bits());
    }

    fn acquire_next_frame(
        &self,
        swapchain: SwapchainHandle,
    ) -> Result<AcquiredFrame, SurfaceError> {
        self.check_current(swapchain)?;
        // Before the lock, like the `check` helpers above it and for the same
        // reason — the recorder's mutex is not reentrant, and the borrow of the
        // swapchain object below holds it until the frame is built. Reading it
        // here also spends the injection only on an acquire that got this far,
        // which is what leaves a refused one recording and consuming nothing.
        let suboptimal = self.recorder.take_suboptimal_acquire();
        let mut state = self.recorder.lock();
        let Some(object) = state.get_mut(ObjectKind::Swapchain, swapchain.to_bits()) else {
            return Err(SurfaceError::Hal(HalError::invalid_handle(
                "swapchain",
                swapchain,
            )));
        };
        let Detail::Swapchain {
            extent,
            images,
            views,
            acquire_semaphores,
            present_semaphores,
            next,
            acquired,
        } = &mut object.detail
        else {
            unreachable!("a swapchain handle always carries swapchain detail");
        };
        let index = *next;
        // The seam does not make an acquire exclusive — Vulkan lets a mailbox
        // ring hold several at once — so a second acquire overwrites rather
        // than being refused, exactly as every other backend's single slot
        // does. What the slot is for is the *present*, which needs to have been
        // given a frame at all.
        *acquired = Some(index);
        let slot = index as usize;
        // `.max(1)`, not `unwrap_or(1)`: `u32::try_from(0usize)` is `Ok(0)`, so
        // the fallback never fired for the one input it looked like it guarded
        // against, and an empty ring divided by zero.
        *next = (index + 1) % u32::try_from(images.len()).unwrap_or(u32::MAX).max(1);
        let frame = AcquiredFrame {
            image: images[slot],
            view: views[slot],
            // The extent the ring was actually built at, which is the
            // requested one unless `Recorder::clamp_acquired_extent_to` gave
            // this backend a platform opinion — the thing that makes
            // obligation 3's branch reachable at all.
            extent: *extent,
            index,
            acquire_semaphore: acquire_semaphores[slot],
            present_semaphore: present_semaphores[slot],
            suboptimal,
        };
        state.events.push(Event::Acquired { swapchain, index });
        Ok(frame)
    }

    fn present(&self, queue: QueueHandle, present: &PresentInfo<'_>) -> Result<(), SurfaceError> {
        self.check_queue(queue).map_err(SurfaceError::Hal)?;
        self.check_current(present.swapchain)?;
        for semaphore in present.waits {
            self.check(ObjectKind::Semaphore, semaphore.to_bits(), "semaphore")
                .map_err(SurfaceError::Hal)?;
        }
        let mut state = self.recorder.lock();
        // **A present needs a frame to present**, which this backend could not
        // say until it had somewhere to remember the acquire. The wording is
        // the one `crcbl-vk`, `crcbl-mtl` and `crcbl-dx12` already answer, so
        // one agnostic test holds every backend to the same sentence.
        let Some(Detail::Swapchain { acquired, .. }) = state
            .get_mut(ObjectKind::Swapchain, present.swapchain.to_bits())
            .map(|object| &mut object.detail)
        else {
            unreachable!("check_current resolved this swapchain a moment ago");
        };
        if acquired.take().is_none() {
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(
                "present without a matching acquire_next_frame".to_string(),
            )));
        }
        state.events.push(Event::Presented {
            swapchain: present.swapchain,
            present_id: present.present_id,
        });
        Ok(())
    }

    /// Records the request and returns at once, unless a timeout was injected.
    ///
    /// There is no display under this backend, so there is nothing a wait could
    /// observe and nothing that could make one late. On a device that does not
    /// advertise [`Features::PRESENT_FEEDBACK`] the seam requires exactly that
    /// answer anyway — an immediate `Ok`, never a refusal — so such a device
    /// needs no injection to be honest and is given none: it consumes nothing
    /// from [`Recorder::report_present_wait_timeouts`], leaving what was asked
    /// for owed to a device that can honour it. A device built with
    /// [`NullInstance::with_present_feedback`] claims the other half of the
    /// contract, and that is where an injected timeout comes out.
    ///
    /// The handle is still checked, because a caller waiting on a swapchain it
    /// already destroyed has a bug whether or not anyone was going to block —
    /// and so is the out-of-date latch, because a pacing wait is one of the
    /// three calls a resize makes fail. See [`check_current`](Self::check_current).
    fn wait_until_presented(
        &self,
        swapchain: SwapchainHandle,
        present_id: u64,
        _timeout: Duration,
    ) -> Result<(), SurfaceError> {
        self.check_current(swapchain)?;
        // After the checks and before the lock, exactly as `acquire_next_frame`
        // takes its own injection and for both of that call's reasons: the
        // recorder's mutex is not reentrant, and a wait the checks above
        // refused must spend nothing.
        let timed_out = self.caps.features.contains(Features::PRESENT_FEEDBACK)
            && self.recorder.take_present_wait_timeout();
        let mut state = self.recorder.lock();
        // Recorded either way. The wait was asked for and answered; which of
        // the two answers it got is the part the event has to carry.
        state.events.push(Event::PresentWaited {
            swapchain,
            present_id,
            timed_out,
        });
        if timed_out {
            Err(SurfaceError::Timeout)
        } else {
            Ok(())
        }
    }

    /// Always [`DisplayTiming::Unknown`], and the handle is checked first.
    ///
    /// There is no display under this backend to have a cadence, so this device
    /// never advertises [`Features::PRESENT_TIMING`] and the seam's answer for
    /// a device without it is the honest one here. The check is the same
    /// obligation-3 lookup every other method does: asking about a destroyed or
    /// foreign swapchain is a caller bug whether or not there was an answer to
    /// give.
    fn display_timing(&self, swapchain: SwapchainHandle) -> Result<DisplayTiming, SurfaceError> {
        self.check(ObjectKind::Swapchain, swapchain.to_bits(), "swapchain")
            .map_err(SurfaceError::Hal)?;
        Ok(DisplayTiming::Unknown)
    }
}

impl NullDevice {
    /// Builds a complete swapchain ring: one image, one view and — unless this
    /// device models an implicit acquire — one acquire and one present
    /// semaphore per ring slot.
    ///
    /// Shared by create and reconfigure so the four vectors can never end up
    /// with different lengths. They did once: reconfigure used to replace only
    /// the images and views, so reconfiguring from two images to three left
    /// two-element semaphore vectors and the third acquire indexed past the end
    /// of them. The lengths are an invariant, so one constructor establishes it.
    fn build_ring(&self, desc: &SwapchainDesc<'_>) -> Result<Detail, SurfaceError> {
        // `SwapchainDesc::format` must be one of `SurfaceCaps::formats`, and
        // this backend used to accept anything at all — including `D32Float`,
        // which no surface can present.
        if !SURFACE_FORMATS.contains(&desc.format) {
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(format!(
                "{:?} is not one of this surface's formats {SURFACE_FORMATS:?}",
                desc.format
            ))));
        }
        // The same rule for `SwapchainDesc::composite_alpha`, against the list
        // `surface_caps` reports for this device's adapter. This backend used
        // to accept any mode, while `crcbl-vk`, `crcbl-dx12` and `crcbl-mtl`
        // refused one their surface did not offer.
        let offered = self.recorder.composite_alpha_on(self.adapter);
        if !offered.contains(&desc.composite_alpha) {
            return Err(SurfaceError::Hal(HalError::InvalidDescriptor(format!(
                "SwapchainDesc::composite_alpha is {:?}, which this surface does not offer; \
                 SurfaceCaps::composite_alpha has {offered:?}",
                desc.composite_alpha
            ))));
        }
        // Clamped to what `surface_caps` reports, not to a pair of literals
        // that happened to agree with it.
        let image_count = desc.image_count.clamp(RING_MIN_IMAGES, RING_MAX_IMAGES);
        // The platform's say over the extent, if a test has given this backend
        // one — see `Recorder::clamp_acquired_extent_to`. Applied here rather
        // than at acquire so the ring's *images* are the clamped size too: a
        // swapchain reporting one extent and holding images of another is a
        // fixture no window system produces, and a render area derived from
        // those images would disagree with the acquired extent for a reason
        // that is the fixture's rather than the caller's.
        let extent = self.recorder.clamped_extent().unwrap_or(desc.extent);
        let mut images = Vec::with_capacity(image_count as usize);
        let mut views = Vec::with_capacity(image_count as usize);
        let mut acquire_semaphores = Vec::with_capacity(image_count as usize);
        let mut present_semaphores = Vec::with_capacity(image_count as usize);
        for index in 0..image_count {
            let image = self
                .create_image(&ImageDesc {
                    label: Some("swapchain image"),
                    image_type: ImageType::D2,
                    extent: crate::Extent3d::d2(extent.0, extent.1),
                    format: desc.format,
                    mip_levels: 1,
                    samples: 1,
                    usage: ImageUsage::COLOR_ATTACHMENT | ImageUsage::PRESENT,
                })
                .map_err(SurfaceError::Hal)?;
            images.push(image);
            // The swapchain owns its images, so it owns their views — see
            // `crate::swapchain`. A caller never creates or destroys one.
            views.push(
                self.create_image_view(&ImageViewDesc {
                    label: Some("swapchain image view"),
                    image,
                    view_type: crate::ImageViewType::D2,
                    format: desc.format,
                    range: crate::ImageSubresourceRange::all(desc.format),
                })
                .map_err(SurfaceError::Hal)?,
            );
            if self.implicit_acquire {
                // The WebGPU shape: no semaphores at all, so the renderer's
                // wait/signal splice is a no-op rather than a branch.
                acquire_semaphores.push(None);
                present_semaphores.push(None);
            } else {
                let label = format!("swapchain acquire {index}");
                acquire_semaphores.push(Some(self.insert::<crate::Semaphore>(
                    ObjectKind::Semaphore,
                    Some(&label),
                    Detail::None,
                )));
                let label = format!("swapchain present {index}");
                present_semaphores.push(Some(self.insert::<crate::Semaphore>(
                    ObjectKind::Semaphore,
                    Some(&label),
                    Detail::None,
                )));
            }
        }
        Ok(Detail::Swapchain {
            extent,
            images,
            views,
            acquire_semaphores,
            present_semaphores,
            acquired: None,
            next: 0,
        })
    }

    /// Snapshots a bind-group layout, so validation can run without holding the
    /// recorder lock across the resource lookups it also needs.
    fn layout_of(&self, handle: BindGroupLayoutHandle) -> Result<LayoutRecord, HalError> {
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
struct LayoutRecord {
    entries: Vec<crate::BindGroupLayoutEntry>,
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
