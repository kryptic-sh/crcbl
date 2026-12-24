//! Resource creation and destruction encoders on [`StreamWriter`].

use crcbl_hal::{
    BindGroupDesc, BindGroupHandle, BindGroupLayoutDesc, BindGroupLayoutHandle, BufferDesc,
    BufferHandle, CommandBufferHandle, ComputePipelineDesc, ComputePipelineHandle,
    GraphicsPipelineDesc, GraphicsPipelineHandle, ImageDesc, ImageHandle, ImageViewDesc,
    ImageViewHandle, PipelineLayoutDesc, PipelineLayoutHandle, QuerySetDesc, QuerySetHandle,
    ReadbackHandle, SamplerDesc, SamplerHandle, ShaderModuleDesc, ShaderModuleHandle,
    SurfaceHandle,
};

use super::StreamWriter;
use crate::tag;

impl StreamWriter {
    // ── Creation ─────────────────────────────────────────────────────────────

    /// [`Device::create_buffer`](crcbl_hal::Device::create_buffer), with the
    /// handle the caller allocated for it.
    ///
    /// A stream cannot answer during the call, so identity is positional: wasm
    /// takes the id from its own pool, writes it alongside the descriptor, and
    /// returns `Ok(handle)` at once. JS creates the object at replay time and
    /// stores it in the table at that id. Failure arrives out of band through
    /// [`Device::take_error`](crcbl_hal::Device::take_error).
    pub fn create_buffer(&mut self, buffer: BufferHandle, desc: &BufferDesc<'_>) -> u64 {
        let sequence = self.push_tag(tag::CREATE_BUFFER_TAG);
        self.bytes.put_handle(buffer);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_u64(desc.size);
        self.bytes.put_u32(desc.usage.bits());
        self.bytes.put_u8(tag::memory_location_code(desc.memory));
        sequence
    }

    /// [`Instance::create_surface`](crcbl_hal::Instance::create_surface), with
    /// the handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason, and the surface is created against the canvas `canvas_id` names
    /// in the shell's JS-side registry.
    ///
    /// **The `u32` is the whole target.** A
    /// [`SurfaceTarget`](crcbl_core::SurfaceTarget) is not taken and cannot be:
    /// four of its variants carry `NonNull` pointers to platform objects, and a
    /// pointer transmitted as an integer is the one thing this seam refuses
    /// outright. Only `Web { canvas_id }` is reachable in a browser, so the
    /// caller unwraps it and the pointer variants stop at the HAL boundary
    /// rather than here.
    pub fn create_surface(&mut self, surface: SurfaceHandle, canvas_id: u32) -> u64 {
        let sequence = self.push_tag(tag::CREATE_SURFACE_TAG);
        self.bytes.put_handle(surface);
        self.bytes.put_u32(canvas_id);
        sequence
    }

    /// [`Instance::create_surface`](crcbl_hal::Instance::create_surface) for
    /// [`SurfaceTarget::Offscreen`](crcbl_core::SurfaceTarget::Offscreen), with
    /// the handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason. **The handle is the whole body**, where
    /// [`create_surface`](Self::create_surface) also writes a `canvas_id`: an
    /// offscreen target names no canvas key, and it has no extent or format to
    /// carry either — those belong to the swapchain, not the surface, and reach
    /// the replayer through [`create_swapchain`](Self::create_swapchain). See
    /// [`Command::CreateOffscreenSurface`](crate::Command::CreateOffscreenSurface).
    pub fn create_offscreen_surface(&mut self, surface: SurfaceHandle) -> u64 {
        let sequence = self.push_tag(tag::CREATE_OFFSCREEN_SURFACE_TAG);
        self.bytes.put_handle(surface);
        sequence
    }

    /// [`Device::create_image`](crcbl_hal::Device::create_image), with the
    /// handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason. Fields go on the wire in the order
    /// [`ImageDesc`] declares them, behind the handle, so
    /// the two cannot drift apart unnoticed.
    ///
    /// **Nothing in the descriptor is validated here, and `mip_levels` and
    /// `samples` are the two that invite it**: zero is meaningless for both,
    /// and both cross verbatim anyway. The encoder takes what the caller gives
    /// it, the decoder is where a malformed *stream* is caught, and a
    /// descriptor that no device will accept is a creation failure — which this
    /// seam already has a route for, out of band through
    /// [`Device::take_error`](crcbl_hal::Device::take_error). Refusing here
    /// would have to be a panic, since the call returns `Ok(handle)` before the
    /// replayer has seen anything.
    ///
    /// **There is no memory location on the wire** because
    /// [`ImageDesc`] has no such field: every image the
    /// seam creates is device-local.
    pub fn create_image(&mut self, image: ImageHandle, desc: &ImageDesc<'_>) -> u64 {
        let sequence = self.push_tag(tag::CREATE_IMAGE_TAG);
        self.bytes.put_handle(image);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_u8(tag::image_type_code(desc.image_type));
        self.bytes.put_extent(desc.extent);
        self.bytes.put_u8(tag::format_code(desc.format));
        self.bytes.put_u32(desc.mip_levels);
        self.bytes.put_u32(desc.samples);
        self.bytes.put_u32(desc.usage.bits());
        sequence
    }

    /// [`Device::create_image_view`](crcbl_hal::Device::create_image_view), with
    /// the handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason, and fields follow the descriptor's declaration order for
    /// [`create_image`](Self::create_image)'s.
    ///
    /// **`view` and `desc.image` are two handles a body could transpose**, and
    /// they mean opposite things: the first is the id being *filled in*, the
    /// second the id being *read*. The parameter is separate from the
    /// descriptor for the same reason it is on every other creation method
    /// here, so a call site cannot supply one where the other belongs.
    pub fn create_image_view(&mut self, view: ImageViewHandle, desc: &ImageViewDesc<'_>) -> u64 {
        let sequence = self.push_tag(tag::CREATE_IMAGE_VIEW_TAG);
        self.bytes.put_handle(view);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_handle(desc.image);
        self.bytes.put_u8(tag::image_view_type_code(desc.view_type));
        self.bytes.put_u8(tag::format_code(desc.format));
        self.bytes.put_subresource_range(desc.range);
        sequence
    }

    /// [`Device::create_sampler`](crcbl_hal::Device::create_sampler), with the
    /// handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason, and fields follow the descriptor's declaration order for
    /// [`create_image`](Self::create_image)'s — which matters more here than
    /// anywhere else on this stream, because three [`FilterMode`](crcbl_hal::FilterMode)
    /// bytes and three [`SamplerAddressMode`](crcbl_hal::SamplerAddressMode)
    /// bytes go over back to back and every one of the six is a value the other
    /// five could hold.
    ///
    /// **Every float crosses as its bit pattern**, through
    /// [`f32::to_le_bytes`], which is what [`ClearValue`](crcbl_hal::ClearValue) already does on this
    /// stream and what [`Limits`](crcbl_hal::Limits) does on the reply one. Not
    /// a decimal string and not a widening through `f64`: both are lossy in one
    /// direction or the other, and a mip clamp that arrived a half-ulp off is a
    /// sampler nobody can tell is wrong.
    ///
    /// **Nothing is resolved and nothing is validated.**
    /// [`SamplerDesc::lod_max`](crcbl_hal::SamplerDesc::lod_max) is
    /// [`f32::MAX`] by default and that is a *sentinel*, so it crosses as
    /// itself — the rule `docs/browser.md` sets for
    /// `WHOLE_BUFFER`. [`anisotropy`](crcbl_hal::SamplerDesc::anisotropy) is
    /// whatever the caller passed, fractional values and values past the
    /// device's cap included: WebGPU's `maxAnisotropy` is an integer and the
    /// narrowing belongs to the half that faces WebGPU, exactly as the usage
    /// words' does. See [`Command::CreateSampler`](crate::Command::CreateSampler).
    pub fn create_sampler(&mut self, sampler: SamplerHandle, desc: &SamplerDesc<'_>) -> u64 {
        let sequence = self.push_tag(tag::CREATE_SAMPLER_TAG);
        self.bytes.put_handle(sampler);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_u8(tag::filter_mode_code(desc.mag_filter));
        self.bytes.put_u8(tag::filter_mode_code(desc.min_filter));
        self.bytes.put_u8(tag::filter_mode_code(desc.mip_filter));
        for mode in desc.address_mode {
            self.bytes.put_u8(tag::sampler_address_mode_code(mode));
        }
        self.bytes.put_f32(desc.lod_min);
        self.bytes.put_f32(desc.lod_max);
        self.bytes.put_f32(desc.anisotropy);
        // A presence byte, because `CompareOp` is not a handle and has no niche
        // to spare — the house rule for every optional field that is not one.
        // Folding it into the code table as a reserved "absent" byte would make
        // a corrupt stream's `None` indistinguishable from a drifted table's.
        match desc.compare {
            None => self.bytes.put_u8(tag::ABSENT),
            Some(op) => {
                self.bytes.put_u8(tag::PRESENT);
                self.bytes.put_u8(tag::compare_op_code(op));
            }
        }
        sequence
    }

    /// [`Device::create_bind_group_layout`](crcbl_hal::Device::create_bind_group_layout),
    /// with the handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason, and fields follow the descriptor's declaration order for
    /// [`create_image`](Self::create_image)'s.
    ///
    /// **The entries go over in the descriptor's own order and are not sorted.**
    /// [`BindGroupLayoutDesc::entries`] is order-sensitive — a
    /// [`BindingFlags::VARIABLE_COUNT`](crcbl_hal::BindingFlags::VARIABLE_COUNT)
    /// entry must be both last in the slice and highest-numbered — so the order
    /// is part of the value rather than a presentation of it.
    ///
    /// **Nothing is validated here, and this descriptor has the most to
    /// validate on the seam.**
    /// [`BindGroupLayoutDesc::check_entries`] is what
    /// enforces the ordering rule, the duplicate-binding rule, the zero-count
    /// rule, the bindless ceiling and the stage-capability rule — **and it is
    /// the caller's to run, before it ever reaches this method**. Every one of
    /// those is a value a `u32` or a `bits()` word legitimately holds, so a
    /// decoder refusing one would be refusing a buffer this writer produced,
    /// and this writer asserts only what the reader enforces. The replayer
    /// cannot run `check_entries` either — it has no `DeviceCaps` and no
    /// `crcbl-hal` — so `web/engine/gpu-replay.js` states, at the arm that
    /// builds the layout, which of these rules it re-checks for itself and
    /// which it leaves to the browser. An unenforced rule both sides assume the
    /// other checks is the failure this pair of comments exists to prevent.
    pub fn create_bind_group_layout(
        &mut self,
        layout: BindGroupLayoutHandle,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> u64 {
        let sequence = self.push_tag(tag::CREATE_BIND_GROUP_LAYOUT_TAG);
        self.bytes.put_handle(layout);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_count(desc.entries.len());
        for entry in desc.entries {
            self.bytes.put_bind_group_layout_entry(entry);
        }
        sequence
    }

    /// [`Device::create_bind_group`](crcbl_hal::Device::create_bind_group), with
    /// the handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason, and fields follow the descriptor's declaration order for
    /// [`create_image`](Self::create_image)'s.
    ///
    /// **The entries go over in the descriptor's own order and are not sorted or
    /// keyed by binding.** [`array_index`](crcbl_hal::BindGroupEntry::array_index)
    /// is the bindless write path, so two entries may share a
    /// [`binding`](crcbl_hal::BindGroupEntry::binding) and a decoder that rebuilt
    /// the list from binding numbers would lose one.
    ///
    /// **Nothing is resolved and nothing is validated.** A
    /// [`BindingResource::Buffer`](crcbl_hal::BindingResource::Buffer) whose `size` is
    /// [`BindingResource::WHOLE_BUFFER`](crcbl_hal::BindingResource::WHOLE_BUFFER) (`u64::MAX`) is a *sentinel* and crosses
    /// as itself — the rule
    /// `docs/browser.md` sets — because only the replayer can turn
    /// it into WebGPU's absent `GPUBufferBinding.size`. A non-zero `array_index`,
    /// and a `Some` [`variable_count`](crcbl_hal::BindGroupDesc::variable_count),
    /// are both values a `u32` legitimately holds, so refusing them is the
    /// replayer's job — WebGPU can express neither — not this writer's, which
    /// asserts only what the reader enforces. See
    /// [`Command::CreateBindGroup`](crate::Command::CreateBindGroup).
    pub fn create_bind_group(&mut self, group: BindGroupHandle, desc: &BindGroupDesc<'_>) -> u64 {
        let sequence = self.push_tag(tag::CREATE_BIND_GROUP_TAG);
        self.bytes.put_handle(group);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_handle(desc.layout);
        self.bytes.put_count(desc.entries.len());
        for entry in desc.entries {
            self.bytes.put_bind_group_entry(entry);
        }
        // A presence byte, because `variable_count` is an optional scalar and not
        // a handle — the house rule for every optional field with no niche to
        // spare, exactly as `create_sampler`'s `compare` does.
        match desc.variable_count {
            None => self.bytes.put_u8(tag::ABSENT),
            Some(count) => {
                self.bytes.put_u8(tag::PRESENT);
                self.bytes.put_u32(count);
            }
        }
        sequence
    }

    /// [`Device::create_shader_module`](crcbl_hal::Device::create_shader_module),
    /// with the handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason, and **every field of [`ShaderModuleDesc`] crosses in the order the
    /// descriptor declares them** — `label`, `spirv`, `wgsl`, `msl`, `dxil` —
    /// because the encoding is the seam's rather than WebGPU's, and a decoder must
    /// traverse all four artifacts to reach the end of the command even though a
    /// browser reads only WGSL. Each carries its own absence convention over the
    /// wire, verbatim: `spirv` empty is absent, `wgsl`/`msl` keep `Some("")` apart
    /// from `None` through the shared `put_opt_str` primitive, and `dxil`'s empty
    /// list is absence while a pair with an empty container is a
    /// truncated artifact — see [`Command::CreateShaderModule`](crate::Command::CreateShaderModule).
    ///
    /// **Nothing is validated here**, which is [`create_image`](Self::create_image)'s
    /// rule: a descriptor carrying no format at all, or only formats a backend
    /// cannot compile, is a creation failure the replayer raises through
    /// [`Device::take_error`](crcbl_hal::Device::take_error) — see
    /// [`ShaderModuleDesc::unusable`](crcbl_hal::ShaderModuleDesc::unusable) — not
    /// a malformed stream this writer refuses.
    pub fn create_shader_module(
        &mut self,
        module: ShaderModuleHandle,
        desc: &ShaderModuleDesc<'_>,
    ) -> u64 {
        let sequence = self.push_tag(tag::CREATE_SHADER_MODULE_TAG);
        self.bytes.put_handle(module);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_words(desc.spirv);
        self.bytes.put_opt_str(desc.wgsl);
        self.bytes.put_opt_str(desc.msl);
        self.bytes.put_dxil(desc.dxil);
        sequence
    }

    /// [`Device::create_pipeline_layout`](crcbl_hal::Device::create_pipeline_layout),
    /// with the handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason, and fields follow the descriptor's declaration order for
    /// [`create_image`](Self::create_image)'s.
    ///
    /// **The bind-group layouts go over as a counted list of bare handles, in
    /// set order and not sorted.** That is the
    /// shape — a `u32` count then that many `to_bits` words — and set order is
    /// part of the value: it is what a shader's `@group(n)` indexes, so a
    /// decoder that reordered it would build a layout binding the wrong set to
    /// the wrong slot. Each id names an existing bind-group layout the replayer
    /// looks up, not one it fills in.
    ///
    /// **Nothing is resolved and nothing is validated.** A
    /// [`Some`] [`push_constants`](crcbl_hal::PipelineLayoutDesc::push_constants)
    /// crosses whole — the [`PushConstantRange`](crcbl_hal::PushConstantRange)'s
    /// `stages`, `offset` and `size` — even though WebGPU has no push constants
    /// and the replayer refuses it: the writer carries what the caller gives,
    /// the replayer refuses what WebGPU can't do, exactly as a
    /// [`BufferUsage::DEVICE_ADDRESS`](crcbl_hal::BufferUsage::DEVICE_ADDRESS)
    /// buffer or a `VARIABLE_COUNT` layout does. `stages` rides the
    /// [`ShaderStages`](crcbl_hal::ShaderStages) bitflags primitive every other stage field on this
    /// stream uses, so a stage this build has no name for is refused by the
    /// reader rather than truncated. See
    /// [`Command::CreatePipelineLayout`](crate::Command::CreatePipelineLayout).
    pub fn create_pipeline_layout(
        &mut self,
        layout: PipelineLayoutHandle,
        desc: &PipelineLayoutDesc<'_>,
    ) -> u64 {
        let sequence = self.push_tag(tag::CREATE_PIPELINE_LAYOUT_TAG);
        self.bytes.put_handle(layout);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_count(desc.bind_group_layouts.len());
        for bind_group_layout in desc.bind_group_layouts {
            self.bytes.put_handle(*bind_group_layout);
        }
        // A presence byte, because `PushConstantRange` is not a handle and has no
        // niche to spare — the house rule for every optional field that is not
        // one, exactly as `create_sampler`'s `compare` and `create_bind_group`'s
        // `variable_count` do.
        match desc.push_constants {
            None => self.bytes.put_u8(tag::ABSENT),
            Some(range) => {
                self.bytes.put_u8(tag::PRESENT);
                self.bytes.put_u32(range.stages.bits());
                self.bytes.put_u32(range.offset);
                self.bytes.put_u32(range.size);
            }
        }
        sequence
    }

    /// [`Device::create_compute_pipeline`](crcbl_hal::Device::create_compute_pipeline),
    /// with the handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason, and fields follow the descriptor's declaration order for
    /// [`create_image`](Self::create_image)'s.
    ///
    /// **Two handles cross into two *different* tables, and they are not
    /// interchangeable.** `desc.layout` names a pipeline layout and
    /// `desc.compute.module` a shader module — the first command on this stream to
    /// resolve handles into two distinct non-buffer tables. A handle carries no
    /// kind, so the parameter and the two descriptor handles are all eight bytes
    /// the others could hold; the opcode and their position are what say which
    /// table each indexes. The replayer routes a miss on either to the error queue
    /// naming which one it was — see
    /// [`Command::CreateComputePipeline`](crate::Command::CreateComputePipeline).
    ///
    /// **[`ComputePipelineDesc::workgroup_size`]
    /// crosses whole, all three components**, even though a WebGPU replayer drops
    /// it: `GPUComputePipelineDescriptor` reads the workgroup size from the
    /// module's `@workgroup_size` attribute and has no member for it, but
    /// [`ComputePipelineDesc`] carries it because
    /// Metal has nowhere else to declare it. The writer carries what the caller
    /// gives; the replayer drops what WebGPU reads from the shader — and dropping
    /// it changes nothing, so unlike a push-constant range it is not refused. It
    /// round-trips in Rust so a transposition of the three components is visible.
    ///
    /// **`entry_point` is a bare length-prefixed string**, always written — the
    /// seam always supplies one rather than leaning on WebGPU's default-to-the-
    /// sole-entry-point rule. Nothing is validated here, which is
    /// [`create_image`](Self::create_image)'s rule: the workgroup-size and
    /// handle-resolution checks are the replayer's, because only it faces WebGPU.
    pub fn create_compute_pipeline(
        &mut self,
        pipeline: ComputePipelineHandle,
        desc: &ComputePipelineDesc<'_>,
    ) -> u64 {
        let sequence = self.push_tag(tag::CREATE_COMPUTE_PIPELINE_TAG);
        self.bytes.put_handle(pipeline);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_handle(desc.layout);
        self.bytes.put_handle(desc.compute.module);
        self.bytes.put_bytes(desc.compute.entry_point.as_bytes());
        for extent in desc.workgroup_size {
            self.bytes.put_u32(extent);
        }
        sequence
    }

    /// [`Device::create_graphics_pipeline`](crcbl_hal::Device::create_graphics_pipeline),
    /// with the handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason, and fields follow the descriptor's declaration order for
    /// [`create_image`](Self::create_image)'s. **The largest descriptor on the
    /// seam**, and the one whose depth-stencil chain
    /// `docs/browser.md` names as the deepest: the whole tree is
    /// written out through the field writers in `fields`, so a stride wrong by a byte
    /// anywhere in it lands the cursor inside the next field rather than
    /// truncating.
    ///
    /// **The vertex stage is a module handle and an entry point and nothing
    /// else** — no vertex-buffer layout, because the engine pulls geometry from
    /// storage buffers, so `GPUVertexState.buffers` is the empty array and there
    /// is nothing on the wire for it. The fragment stage rides a presence byte:
    /// `None` is a depth-only pass and writes just [`ABSENT`](tag::ABSENT), a
    /// `Some` writes its module and entry point. The four state blocks —
    /// primitive, the optional depth-stencil, multisample, and the counted list
    /// of colour targets — follow.
    ///
    /// **Nothing is resolved and nothing is validated**, which is
    /// [`create_image`](Self::create_image)'s rule met by the deepest descriptor.
    /// A [`PolygonMode::Line`](crcbl_hal::PolygonMode::Line), a
    /// [`depth_clamp`](crcbl_hal::PrimitiveState::depth_clamp) the device cannot
    /// serve, a `samples` count WebGPU forbids, a fractional
    /// [`DepthBias.constant`](crcbl_hal::DepthBias::constant) — all
    /// cross verbatim, because each is a value the wire form claims and the
    /// replayer is the half that faces WebGPU. See
    /// [`Command::CreateGraphicsPipeline`](crate::Command::CreateGraphicsPipeline).
    pub fn create_graphics_pipeline(
        &mut self,
        pipeline: GraphicsPipelineHandle,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> u64 {
        let sequence = self.push_tag(tag::CREATE_GRAPHICS_PIPELINE_TAG);
        self.bytes.put_handle(pipeline);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_handle(desc.layout);
        self.bytes.put_handle(desc.vertex.module);
        self.bytes.put_bytes(desc.vertex.entry_point.as_bytes());
        // A presence byte, because a fragment stage is an optional field that is
        // not a handle — the house rule, exactly as `create_sampler`'s `compare`
        // uses. `None` is a depth-only pass and the replayer omits the whole
        // `GPUFragmentState` member.
        match &desc.fragment {
            None => self.bytes.put_u8(tag::ABSENT),
            Some(fragment) => {
                self.bytes.put_u8(tag::PRESENT);
                self.bytes.put_handle(fragment.module);
                self.bytes.put_bytes(fragment.entry_point.as_bytes());
            }
        }
        self.bytes.put_primitive_state(&desc.primitive);
        match &desc.depth_stencil {
            None => self.bytes.put_u8(tag::ABSENT),
            Some(depth_stencil) => {
                self.bytes.put_u8(tag::PRESENT);
                self.bytes.put_depth_stencil_state(depth_stencil);
            }
        }
        self.bytes.put_multisample_state(&desc.multisample);
        self.bytes.put_count(desc.color_targets.len());
        for target in desc.color_targets {
            self.bytes.put_color_target_state(target);
        }
        sequence
    }

    /// [`Device::create_query_set`](crcbl_hal::Device::create_query_set), with
    /// the handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason, and fields follow [`QuerySetDesc`]'s
    /// declaration order behind the handle. **Every
    /// [`QueryKind`](crcbl_hal::QueryKind) encodes**, including the two the
    /// replayer refuses: the writer carries what the caller gives, and the
    /// refusal belongs where the WebGPU vocabulary is. See
    /// [`Command::CreateQuerySet`](crate::Command::CreateQuerySet).
    pub fn create_query_set(&mut self, set: QuerySetHandle, desc: &QuerySetDesc<'_>) -> u64 {
        let sequence = self.push_tag(tag::CREATE_QUERY_SET_TAG);
        self.bytes.put_handle(set);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_u8(tag::query_kind_code(desc.kind));
        self.bytes.put_u32(desc.count);
        sequence
    }

    // ── Destruction ──────────────────────────────────────────────────────────

    /// [`Device::destroy_buffer`](crcbl_hal::Device::destroy_buffer).
    pub fn destroy_buffer(&mut self, buffer: BufferHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_BUFFER_TAG);
        self.bytes.put_handle(buffer);
        sequence
    }

    /// [`Instance::destroy_surface`](crcbl_hal::Instance::destroy_surface).
    pub fn destroy_surface(&mut self, surface: SurfaceHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_SURFACE_TAG);
        self.bytes.put_handle(surface);
        sequence
    }

    /// [`Device::destroy_image`](crcbl_hal::Device::destroy_image).
    pub fn destroy_image(&mut self, image: ImageHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_IMAGE_TAG);
        self.bytes.put_handle(image);
        sequence
    }

    /// [`Device::destroy_image_view`](crcbl_hal::Device::destroy_image_view).
    ///
    /// Its own opcode rather than a kind byte on one destroy, because the
    /// opcode is what says which table an id indexes: a view and the image it
    /// views are separate objects with separate ids, and the two tables
    /// genuinely issue identical bits.
    pub fn destroy_image_view(&mut self, view: ImageViewHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_IMAGE_VIEW_TAG);
        self.bytes.put_handle(view);
        sequence
    }

    /// [`Device::destroy_sampler`](crcbl_hal::Device::destroy_sampler).
    ///
    /// Its own opcode for [`destroy_image_view`](Self::destroy_image_view)'s
    /// reason: the opcode is what says which table an id indexes, and a sampler
    /// shares its eight bytes with every other kind quite legitimately.
    pub fn destroy_sampler(&mut self, sampler: SamplerHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_SAMPLER_TAG);
        self.bytes.put_handle(sampler);
        sequence
    }

    /// [`Device::destroy_bind_group_layout`](crcbl_hal::Device::destroy_bind_group_layout).
    ///
    /// Its own opcode for [`destroy_image_view`](Self::destroy_image_view)'s
    /// reason, and the one destroy here whose **empty slot is ordinary rather
    /// than exceptional**: the replayer refuses a layout it cannot express — a
    /// bindless entry, a stage WebGPU has no bit for — so the handle the caller
    /// pre-allocated is destroyed with nothing behind it every time that
    /// happens. That is the pattern the crate docs describe, met on the normal
    /// path.
    pub fn destroy_bind_group_layout(&mut self, layout: BindGroupLayoutHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_BIND_GROUP_LAYOUT_TAG);
        self.bytes.put_handle(layout);
        sequence
    }

    /// [`Device::destroy_bind_group`](crcbl_hal::Device::destroy_bind_group).
    ///
    /// Its own opcode for [`destroy_image_view`](Self::destroy_image_view)'s
    /// reason: the opcode is what says which table an id indexes, and a bind
    /// group shares its eight bytes with every other kind quite legitimately.
    pub fn destroy_bind_group(&mut self, group: BindGroupHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_BIND_GROUP_TAG);
        self.bytes.put_handle(group);
        sequence
    }

    /// [`Device::destroy_shader_module`](crcbl_hal::Device::destroy_shader_module).
    ///
    /// Its own opcode for [`destroy_image_view`](Self::destroy_image_view)'s
    /// reason: the opcode is what says which table an id indexes, and a shader
    /// module shares its eight bytes with every other kind quite legitimately.
    pub fn destroy_shader_module(&mut self, module: ShaderModuleHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_SHADER_MODULE_TAG);
        self.bytes.put_handle(module);
        sequence
    }

    /// [`Device::destroy_pipeline_layout`](crcbl_hal::Device::destroy_pipeline_layout).
    ///
    /// Its own opcode for [`destroy_image_view`](Self::destroy_image_view)'s
    /// reason, and the second destroy here whose **empty slot is ordinary rather
    /// than exceptional** — like [`destroy_bind_group_layout`](Self::destroy_bind_group_layout):
    /// the replayer refuses a layout it cannot express — a `Some` push-constant
    /// range, a bind-group layout that resolves to nothing — so the handle the
    /// caller pre-allocated is destroyed with nothing behind it every time that
    /// happens.
    pub fn destroy_pipeline_layout(&mut self, layout: PipelineLayoutHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_PIPELINE_LAYOUT_TAG);
        self.bytes.put_handle(layout);
        sequence
    }

    /// [`Device::destroy_compute_pipeline`](crcbl_hal::Device::destroy_compute_pipeline).
    ///
    /// Its own opcode for [`destroy_image_view`](Self::destroy_image_view)'s
    /// reason, and the third destroy here whose **empty slot is ordinary rather
    /// than exceptional** — like [`destroy_pipeline_layout`](Self::destroy_pipeline_layout):
    /// the replayer refuses a pipeline it cannot build (an unresolvable layout or
    /// module), so the handle the caller pre-allocated is destroyed with nothing
    /// behind it every time that happens.
    pub fn destroy_compute_pipeline(&mut self, pipeline: ComputePipelineHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_COMPUTE_PIPELINE_TAG);
        self.bytes.put_handle(pipeline);
        sequence
    }

    /// [`Device::destroy_graphics_pipeline`](crcbl_hal::Device::destroy_graphics_pipeline).
    ///
    /// Its own opcode for [`destroy_image_view`](Self::destroy_image_view)'s
    /// reason, and — like the compute-pipeline destroy — the one whose **empty
    /// slot is ordinary rather than exceptional**: the replayer refuses a pipeline
    /// it cannot build (a `Line` polygon mode, an unresolvable layout or module, a
    /// forbidden `samples` count), so the handle the caller pre-allocated is
    /// destroyed with nothing behind it every time that happens.
    pub fn destroy_graphics_pipeline(&mut self, pipeline: GraphicsPipelineHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_GRAPHICS_PIPELINE_TAG);
        self.bytes.put_handle(pipeline);
        sequence
    }

    /// [`Device::destroy_command_buffer`](crcbl_hal::Device::destroy_command_buffer).
    ///
    /// Its own opcode for [`destroy_image_view`](Self::destroy_image_view)'s
    /// reason: the opcode is what says which table an id indexes, and a command
    /// buffer shares its eight bytes with every other kind quite legitimately.
    pub fn destroy_command_buffer(&mut self, command_buffer: CommandBufferHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_COMMAND_BUFFER_TAG);
        self.bytes.put_handle(command_buffer);
        sequence
    }

    /// [`Device::destroy_readback`](crcbl_hal::Device::destroy_readback).
    ///
    /// Its own opcode for [`destroy_image_view`](Self::destroy_image_view)'s
    /// reason. On WebGPU the replayer's release of this id is the `unmap`.
    pub fn destroy_readback(&mut self, readback: ReadbackHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_READBACK_TAG);
        self.bytes.put_handle(readback);
        sequence
    }

    /// [`Device::destroy_query_set`](crcbl_hal::Device::destroy_query_set).
    ///
    /// Its own opcode for [`destroy_image_view`](Self::destroy_image_view)'s
    /// reason. Releasing a `GPUQuerySet` is its `destroy()`.
    pub fn destroy_query_set(&mut self, set: QuerySetHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_QUERY_SET_TAG);
        self.bytes.put_handle(set);
        sequence
    }
}
