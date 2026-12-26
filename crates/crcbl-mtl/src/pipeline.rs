//! Shader modules, pipeline layouts and pipeline state — the rung that turns a
//! clear into a triangle.
//!
//! # A shader module is an `MTLLibrary` compiled from MSL *source*
//!
//! `crcbl-shaders` commits `msl/*.metal`, and
//! [`create_shader_module`](crcbl_hal::Device::create_shader_module) hands it
//! straight to `MTLDevice::newLibraryWithSource:options:error:`. There is no
//! offline step: Apple's `metal` compiler ships only with Xcode, so a
//! pre-linked `.metallib` could not be produced by the artifact script that
//! every leg of CI runs. The crate-level docs of `crcbl-shaders` argue that in
//! full.
//!
//! **The `NSError` is not swallowed.** A module that fails to compile produces
//! [`HalError::ShaderCompilation`] carrying Metal's own diagnostic — file, line
//! and message — because that text is the only debugging aid a caller gets, and
//! a generic "shader compilation failed" would send them to read an artifact
//! they cannot see the compiler's opinion of.
//!
//! Entry points are matched **by name**: `newFunctionWithName:` is a lookup in
//! the compiled library, and the names in the MSL are the ones
//! `spirv/manifest.txt` recorded from the SPIR-V's `OpEntryPoint`. That
//! agreement is not assumed here — `crcbl-shaders`' own
//! `every_shipped_shader_has_msl_naming_the_same_entry_points` checks it with
//! no Mac in the loop — but a mismatch still surfaces here, by name, rather
//! than as a nil function pointer reaching the pipeline descriptor.
//!
//! # A pipeline layout is where the argument tables are laid out
//!
//! Metal has no pipeline-layout object, so [`PipelineLayoutEntry`] holds the
//! only thing a layout is good for here: **where each set starts in Metal's
//! flat argument tables**. `crcbl_mtl::binding` owns that rule and the evidence
//! behind it; this module is where it is applied, because
//! [`create_pipeline_layout`](crcbl_hal::Device::create_pipeline_layout) is the
//! call that sees every set at once.
//!
//! The empty layout is still legal and still useful: a pipeline whose shaders
//! read no resources needs no bindings at all, which is what makes the
//! hand-written triangle in `device.rs`'s tests a real draw through the real
//! seam.
//!
//! A **push-constant range is one more buffer argument**, because that is what
//! Slang lowers it to: [`crate::argument`] decides the index it takes and the
//! bytes it spans, and `crate::command`'s `push_constants` feeds it with
//! `setBytes:length:atIndex:`. See that module on why the index is the one
//! *after* every binding rather than a number chosen here, and on why the whole
//! block is re-sent on every write.
//!
//! There is no Metal object for it either, so a layout entry carries the
//! [`Block`](crate::argument::Block) itself: the index and the length *are* the
//! binding.
//!
//! # Metal splits pipeline state in two, so a pipeline entry carries both
//!
//! An `MTLRenderPipelineState` is only *half* of what [`GraphicsPipelineDesc`]
//! describes. Metal puts the shader functions, attachment formats, blend state
//! and sample count in the pipeline object, and leaves the rasteriser knobs —
//! cull mode, winding, fill mode, depth clip, depth bias — plus the
//! depth/stencil test itself on the **encoder**, as calls made between draws.
//!
//! Vulkan bakes all of it into one `VkPipeline`, and the seam is Vulkan-shaped,
//! so this backend stores the encoder half in [`RasterState`] beside the
//! pipeline object and replays it in
//! [`bind_graphics_pipeline`](crcbl_hal::CommandEncoder::bind_graphics_pipeline).
//! The result is that binding a pipeline sets *everything* the descriptor asked
//! for, which is what the seam promises — rather than the subset Metal happens
//! to keep in a pipeline object.
//!
//! The primitive topology is in that half too, and one step further out:
//! Metal takes it at the **draw call**. So [`RasterState::primitive`] survives
//! until `draw` reads it, and a draw with nothing bound is refused rather than
//! guessing at triangles.
//!
//! # A mesh pipeline is the same object from a different descriptor
//!
//! `MTLMeshRenderPipelineDescriptor` produces an `MTLRenderPipelineState` like
//! any other, bound with `setRenderPipelineState:` and destroyed the same way —
//! which is what makes `crcbl_hal::MeshPipelineDesc`'s decision to share
//! [`GraphicsPipelineHandle`] true on this backend and not only on the other
//! two. So [`GraphicsPipelineEntry`] is one type with one extra field:
//! [`MeshThreadgroups`], `Some` on the mesh path and `None` on the raster one.
//!
//! **That field is doing two jobs, and the second is a check.** It carries the
//! two threadgroup sizes `drawMeshThreadgroups:` takes — Metal's third place of
//! taking at the call something the other APIs bake into the module — and its
//! presence is the only thing that can tell a mesh pipeline from a raster one
//! at the draw, which `crcbl_mtl::command`'s `mesh_draw_target` needs because
//! Metal answers the mismatch by raising.
//!
//! **Nothing below has run on a device.** The crate docs say what that means
//! for what this backend reports; here it means the doc comments say what the
//! code does and never that it works.
//!
//! # Reversed-Z crosses unchanged
//!
//! [`CompareOp::Greater`](crcbl_hal::CompareOp) reaches
//! `MTLCompareFunction::Greater` through `conv::compare_function`, and the
//! depth range on the viewport is left alone. Both are the engine's locked
//! convention (`crcbl_hal::depth`), produced by the projection matrix above
//! this seam; a backend that "corrected" either would apply it twice.

use crcbl_hal::{
    BackendKind, ComputePipelineDesc, ComputePipelineHandle, DepthStencilState, Features,
    GraphicsPipelineDesc, GraphicsPipelineHandle, HalError, MultisampleState, PipelineLayoutDesc,
    PipelineLayoutHandle, PolygonMode, PrimitiveState, ShaderEntry, ShaderModuleDesc,
    ShaderModuleHandle, ShaderSources, StencilState,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_foundation::{NSProcessInfo, NSString};
use objc2_metal::{
    MTLBinding, MTLBindingType, MTLCompareFunction, MTLComputePipelineDescriptor,
    MTLComputePipelineState, MTLCullMode, MTLDepthClipMode, MTLDepthStencilDescriptor,
    MTLDepthStencilState, MTLDevice, MTLFunction, MTLGPUFamily, MTLLibrary,
    MTLMeshRenderPipelineDescriptor, MTLPipelineOption, MTLPixelFormat, MTLPrimitiveType,
    MTLRenderPipelineColorAttachmentDescriptorArray, MTLRenderPipelineDescriptor,
    MTLRenderPipelineReflection, MTLRenderPipelineState, MTLSize, MTLStencilDescriptor,
    MTLStencilOperation, MTLTriangleFillMode, MTLWinding,
};

use crate::bind_cache::Stage;
use crate::binding_mask::{BindingMask, Reflected, Table};
use crate::conv;
use crate::device::{DeviceInner, MetalDevice, Owned, lookup, owned, to_ns};

/// A compiled `MTLLibrary`, and the functions a pipeline pulls out of it.
#[derive(Debug)]
pub(crate) struct ShaderModuleEntry {
    pub(crate) owner: u64,
    pub(crate) raw: Retained<ProtocolObject<dyn MTLLibrary>>,
}

/// A pipeline layout: where each of its sets starts in Metal's argument tables.
///
/// There is no Metal object behind it — no descriptor set layout to combine and
/// no root signature to build — so what it holds is the *flattening*
/// `crcbl_mtl::binding` computes: the per-table base index each set's bindings
/// are offset by. That is the whole reason
/// [`bind_group`](crcbl_hal::CommandEncoder::bind_group) takes a pipeline
/// layout at all, and it is why the empty layout is still a pool entry rather
/// than a synthesised handle: obligation 3 requires a pipeline naming another
/// device's layout to be caught as [`HalError::ForeignObject`], which a handle
/// nobody allocated could not provide.
#[derive(Debug)]
pub(crate) struct PipelineLayoutEntry {
    pub(crate) owner: u64,
    /// In set order, so `sets[n]` is what `bind_group(n, …)` binds into.
    pub(crate) sets: Vec<crate::binding::SetPlacement>,
    /// The push-constant block, if the descriptor declared a range: which
    /// buffer-table entry it occupies, how many bytes it spans and which stages
    /// read it. `None` is a layout with no range, and a `push_constants` call
    /// naming one is refused rather than dropped.
    pub(crate) push_constants: Option<crate::argument::Block>,
}

/// The half of a graphics pipeline Metal keeps on the encoder rather than in
/// the pipeline object. See the module docs.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RasterState {
    /// What `drawPrimitives:` is told to assemble. Metal takes this per draw,
    /// so it lives here until the draw reads it.
    pub(crate) primitive: MTLPrimitiveType,
    pub(crate) cull: MTLCullMode,
    pub(crate) winding: MTLWinding,
    pub(crate) fill: MTLTriangleFillMode,
    pub(crate) clip: MTLDepthClipMode,
    /// `setDepthBias:slopeScale:clamp:`, in that order. Zeroes when the
    /// pipeline has no depth state, which is what Metal's own default is.
    ///
    /// Floats because that is what the selector takes, including for the
    /// constant the seam counts as an `i32` — the widening is exact for every
    /// integer an `f32`'s significand holds. See `crcbl_hal::DepthBias`.
    pub(crate) bias: [f32; 3],
}

/// The two threadgroup sizes `drawMeshThreadgroups:` takes, which Metal will
/// not take any earlier.
///
/// The mesh path's twin of [`ComputePipelineEntry::threads_per_threadgroup`],
/// and here for the same reason: MSL declares no thread count, the draw call is
/// where Metal asks for one, and the encoder has only the *bound* pipeline to
/// ask. See
/// [`MeshPipelineDesc::mesh_workgroup_size`](crcbl_hal::MeshPipelineDesc::mesh_workgroup_size).
#[derive(Clone, Copy, Debug)]
pub(crate) struct MeshThreadgroups {
    /// `threadsPerObjectThreadgroup`. Metal ignores it when the pipeline has no
    /// object function, and a pipeline with none carries the descriptor's value
    /// anyway rather than a second `Option` nothing reads.
    pub(crate) object: MTLSize,
    /// `threadsPerMeshThreadgroup`.
    pub(crate) mesh: MTLSize,
}

/// A graphics pipeline: the Metal object, plus the state Metal would not take.
#[derive(Debug)]
pub(crate) struct GraphicsPipelineEntry {
    pub(crate) owner: u64,
    pub(crate) raw: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    /// Never absent. A pipeline that declares no depth/stencil state carries
    /// the device's [`DeviceInner::default_depth_stencil`] instead, which is
    /// what keeps `setDepthStencilState:` from ever being handed nil — see
    /// [`default_depth_stencil_state`].
    pub(crate) depth_stencil: Retained<ProtocolObject<dyn MTLDepthStencilState>>,
    pub(crate) raster: RasterState,
    /// `Some` for a pipeline built from an `MTLMeshRenderPipelineDescriptor`,
    /// and `None` for a raster one.
    ///
    /// **Also what tells the two apart at the draw.** The seam gives both kinds
    /// one [`GraphicsPipelineHandle`] — `crcbl_hal::MeshPipelineDesc` argues
    /// why — so this is the only thing `draw_mesh_tasks` has to check before
    /// it makes a call Metal would otherwise answer by raising.
    pub(crate) mesh: Option<MeshThreadgroups>,
    /// Which argument-table slots this pipeline's stages actually read, as
    /// Metal's own reflection reported them. See [`raster_mask`] for how it is
    /// obtained and when it falls back to
    /// [`BindingMask::all`](crate::binding_mask::BindingMask::all).
    pub(crate) mask: BindingMask,
}

/// A compute pipeline, and the threadgroup size Metal will not take until the
/// dispatch.
#[derive(Debug)]
pub(crate) struct ComputePipelineEntry {
    pub(crate) owner: u64,
    pub(crate) raw: Retained<ProtocolObject<dyn MTLComputePipelineState>>,
    /// [`ComputePipelineDesc::workgroup_size`](crcbl_hal::ComputePipelineDesc::workgroup_size),
    /// as the `MTLSize` every `dispatchThreadgroups:threadsPerThreadgroup:` on
    /// this pipeline passes.
    ///
    /// Carried here rather than re-derived at the dispatch because the dispatch
    /// call has only the *bound* pipeline to ask, and Metal's encoder does not
    /// hand its pipeline state back.
    pub(crate) threads_per_threadgroup: MTLSize,
    /// As [`GraphicsPipelineEntry::mask`], over the compute stage's one set of
    /// argument tables.
    pub(crate) mask: BindingMask,
}

owned!(
    ShaderModuleEntry,
    PipelineLayoutEntry,
    GraphicsPipelineEntry,
    ComputePipelineEntry,
);

/// A graphics pipeline resolved to everything the render encoder must be told.
///
/// Cloned out from under the device lock, exactly as
/// [`DeviceInner::buffer_raw`] does and for the same reason: the encoder
/// resolves handles with the lock held and then encodes without it.
pub(crate) struct BoundPipeline {
    pub(crate) raw: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
    /// Never absent, as [`GraphicsPipelineEntry::depth_stencil`] says.
    pub(crate) depth_stencil: Retained<ProtocolObject<dyn MTLDepthStencilState>>,
    pub(crate) raster: RasterState,
    /// As [`GraphicsPipelineEntry::mesh`].
    pub(crate) mesh: Option<MeshThreadgroups>,
    /// As [`GraphicsPipelineEntry::mask`], and what `crcbl_mtl::binding`'s
    /// `apply` is handed at every bind group this pipeline is in force for.
    pub(crate) mask: BindingMask,
}

/// A compute pipeline resolved to everything the compute encoder must be told,
/// cloned out from under the device lock exactly as [`BoundPipeline`] is.
pub(crate) struct BoundComputePipeline {
    pub(crate) raw: Retained<ProtocolObject<dyn MTLComputePipelineState>>,
    /// As [`ComputePipelineEntry::threads_per_threadgroup`].
    pub(crate) threads_per_threadgroup: MTLSize,
    /// As [`ComputePipelineEntry::mask`].
    pub(crate) mask: BindingMask,
}

impl DeviceInner {
    /// The pipeline a handle names, with the encoder-side state beside it.
    pub(crate) fn graphics_pipeline_raw(
        &self,
        handle: GraphicsPipelineHandle,
    ) -> Result<BoundPipeline, HalError> {
        let state = self.state();
        let entry = lookup(&state.graphics_pipelines, "graphics pipeline", handle, self)?;
        Ok(BoundPipeline {
            raw: entry.raw.clone(),
            depth_stencil: entry.depth_stencil.clone(),
            raster: entry.raster,
            mesh: entry.mesh,
            mask: entry.mask,
        })
    }

    /// The compute pipeline a handle names, with the threadgroup size the
    /// dispatch after it will need.
    pub(crate) fn compute_pipeline_raw(
        &self,
        handle: ComputePipelineHandle,
    ) -> Result<BoundComputePipeline, HalError> {
        let state = self.state();
        let entry = lookup(&state.compute_pipelines, "compute pipeline", handle, self)?;
        Ok(BoundComputePipeline {
            raw: entry.raw.clone(),
            threads_per_threadgroup: entry.threads_per_threadgroup,
            mask: entry.mask,
        })
    }

    /// The push-constant block a pipeline layout declares.
    ///
    /// Resolved with the device lock held and applied without it, exactly as
    /// [`bind_group_raw`](DeviceInner::bind_group_raw) is and for the same
    /// reason: the encoder reads device state before it records, never during.
    ///
    /// # Errors
    ///
    /// As [`lookup`] for the layout, plus [`HalError::InvalidDescriptor`] when
    /// the layout declares no range at all — the seam requires a write to fail
    /// loudly rather than be dropped, and a caller here is holding a layout it
    /// did not declare push constants on.
    pub(crate) fn push_constant_block(
        &self,
        layout: PipelineLayoutHandle,
    ) -> Result<crate::argument::Block, HalError> {
        let state = self.state();
        let entry = lookup(&state.pipeline_layouts, "pipeline layout", layout, self)?;
        entry.push_constants.ok_or_else(|| {
            HalError::InvalidDescriptor(
                "push_constants through a pipeline layout that declares no push-constant range: \
                 the block is a buffer argument this backend places from the range, so there is \
                 no argument-table index to write it at"
                    .to_string(),
            )
        })
    }
}

impl MetalDevice {
    /// Compiles MSL into an `MTLLibrary`.
    ///
    /// See the module docs for why the artifact is source, and why Metal's own
    /// error text is carried through verbatim.
    pub(crate) fn create_shader_module_impl(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        // MSL and nothing else. `desc.spirv` and `desc.wgsl` are ignored rather
        // than translated: a SPIR-V→MSL frontend inside this backend would be a
        // second shader compiler solving a problem `crcbl-shaders` already
        // solved offline, with a pinned compiler and a hashed artifact.
        let Some(msl) = desc.msl else {
            return Err(desc.unusable(ShaderSources::MSL));
        };
        let label = desc.label.unwrap_or("<unlabelled>");
        let library = self
            .inner
            .raw
            .newLibraryWithSource_options_error(&NSString::from_str(msl), None)
            .map_err(|error| {
                HalError::ShaderCompilation(format!(
                    "MTLDevice::newLibraryWithSource:options:error: rejected `{label}`: {error}"
                ))
            })?;
        if let Some(label) = desc.label {
            library.setLabel(Some(&NSString::from_str(label)));
        }
        let handle = self.state().shader_modules.insert(ShaderModuleEntry {
            owner: self.inner.id,
            raw: library,
        });
        Ok(self.stamp(handle))
    }

    /// Places every set of a pipeline layout in Metal's argument tables, and the
    /// push-constant block after them.
    ///
    /// See `crcbl_mtl::binding` for the flattening rule and the evidence behind
    /// it, and `crcbl_mtl::argument` for the block. **The order of the two calls
    /// below is the whole push-constant rule**: Slang lowers the block to an
    /// ordinary buffer argument numbered in declaration order, and
    /// `crcbl-shaders` requires every source to declare its push constant last —
    /// so its index is the buffer total the sets leave behind, which is why
    /// `plan` is handed that total rather than a number written down here.
    pub(crate) fn create_pipeline_layout_impl(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        let ceiling = self.inner.caps.limits.max_bind_groups as usize;
        if desc.bind_group_layouts.len() > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "{} bind group layouts exceed this device's limit of {ceiling}",
                desc.bind_group_layouts.len()
            )));
        }
        let (sets, occupied) = {
            let state = self.state();
            let mut totals = Vec::with_capacity(desc.bind_group_layouts.len());
            for handle in desc.bind_group_layouts {
                let record = lookup(
                    &state.bind_group_layouts,
                    "bind group layout",
                    *handle,
                    &*self.inner,
                )?;
                totals.push((*handle, record.plan.totals));
            }
            crate::binding::plan_layout(&totals)?
        };
        let push_constants = crate::argument::plan(
            desc.push_constants,
            occupied[crate::binding_mask::Table::Buffer.slot()],
            &self.inner.caps,
        )?;
        let handle = self.state().pipeline_layouts.insert(PipelineLayoutEntry {
            owner: self.inner.id,
            sets,
            push_constants,
        });
        Ok(self.stamp(handle))
    }

    /// Builds an `MTLRenderPipelineState`, and keeps the state Metal left on
    /// the encoder.
    pub(crate) fn create_graphics_pipeline_impl(
        &self,
        desc: &GraphicsPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        self.check_pipeline_layout(desc.layout)?;
        self.check_color_targets(desc.fragment.is_some(), desc.color_targets)?;
        // The other half of `crcbl_mtl::quirk`'s withheld `Features::DEPTH_CLAMP`,
        // and the half without which withholding it would be worse than not: a
        // backend that declares the capability absent and then sets
        // `MTLDepthClipMode::Clamp` anyway has moved the untruth from the
        // adapter to the encoder, where nothing observes it.
        crate::quirk::check_depth_clamp(desc.primitive, self.inner.caps.features)?;
        check_polygon_mode(desc.primitive, self.inner.caps.features)?;
        let samples = raster_sample_count(&desc.multisample);

        let descriptor = MTLRenderPipelineDescriptor::new();
        if let Some(label) = desc.label {
            descriptor.setLabel(Some(&NSString::from_str(label)));
        }
        let vertex = self.function(desc.vertex, "vertex")?;
        descriptor.setVertexFunction(Some(&vertex));
        let fragment = match desc.fragment {
            Some(entry) => Some(self.function(entry, "fragment")?),
            None => None,
        };
        descriptor.setFragmentFunction(fragment.as_deref());
        descriptor.setRasterSampleCount(to_ns(u64::from(samples)));
        descriptor.setAlphaToCoverageEnabled(desc.multisample.alpha_to_coverage);
        fill_color_attachments(&descriptor.colorAttachments(), desc.color_targets);

        let plan = self.depth_stencil_plan(desc.depth_stencil, desc.label)?;
        if let Some(format) = plan.depth {
            descriptor.setDepthAttachmentPixelFormat(format);
        }
        if let Some(format) = plan.stencil {
            descriptor.setStencilAttachmentPixelFormat(format);
        }

        let label = desc.label.unwrap_or("<unlabelled>");
        // The reflecting form of the selector, for [`raster_mask`]: the vertex
        // and fragment binding lists are the only thing that can say which
        // argument-table slots the compiled functions read, and
        // `crcbl_mtl::binding_mask` argues why a layout cannot.
        let mut reflection = None;
        let raw = self
            .inner
            .raw
            .newRenderPipelineStateWithDescriptor_options_reflection_error(
                &descriptor,
                MTLPipelineOption::BindingInfo,
                Some(&mut reflection),
            )
            .map_err(|error| {
                HalError::PipelineCreation(format!(
                    "MTLDevice::newRenderPipelineStateWithDescriptor:options:reflection:error: \
                     rejected `{label}`: {error}"
                ))
            })?;
        let mask = raster_mask(label, reflection.as_deref());

        let handle = self
            .state()
            .graphics_pipelines
            .insert(GraphicsPipelineEntry {
                owner: self.inner.id,
                raw,
                depth_stencil: plan.state,
                raster: raster_state(desc.primitive, desc.depth_stencil),
                mesh: None,
                mask,
            });
        Ok(self.stamp(handle))
    }

    /// Builds an `MTLRenderPipelineState` from an
    /// `MTLMeshRenderPipelineDescriptor` — the object/mesh path.
    ///
    /// **Everything after the geometry stages is
    /// [`create_graphics_pipeline_impl`](Self::create_graphics_pipeline_impl)'s,
    /// through the same helpers**, because Metal's two descriptors agree
    /// about all of it: the colour attachment array is literally the same
    /// `MTLRenderPipelineColorAttachmentDescriptorArray` type, the depth and
    /// stencil formats are the same two properties, and the result is one
    /// `MTLRenderPipelineState` bound with `setRenderPipelineState:` like any
    /// other. What differs is the two or three functions, the two threadgroup
    /// ceilings below, and the creation selector.
    ///
    /// # The threadgroup sizes are declared here and taken at the draw
    ///
    /// [`MeshPipelineDesc::mesh_workgroup_size`](crcbl_hal::MeshPipelineDesc::mesh_workgroup_size)
    /// argues why the seam carries them at all. This is what the numbers are
    /// for on the way in: `maxTotalThreadsPer{Object,Mesh}Threadgroup` default
    /// to whatever `[[max_total_threads_per_threadgroup(N)]]` the function
    /// declares, **and Slang's Metal target emits no such attribute** — the
    /// committed `msl/mesh_shader.metal` has none on either `[[mesh]]` entry
    /// point — so leaving them at zero would give Metal nothing to validate the
    /// draw against. Setting them makes an over-large size an `NSError` from
    /// this call rather than a raise at `drawMeshThreadgroups:`, and a raise
    /// aborts the process; it is the same trade `create_compute_pipeline_impl`
    /// makes with `maxTotalThreadsPerThreadgroup`.
    ///
    /// # A depth-only mesh pipeline is built and not refused
    ///
    /// Apple's header says of the mesh descriptor's `fragmentFunction` that "to
    /// create a pipeline, you must either set fragmentFunction to non-nil, or
    /// set rasterizationEnabled to NO" — a sentence the classic
    /// `MTLRenderPipelineDescriptor` does not carry, and one this workspace has
    /// no Mac to test. It is **not** acted on here: `rasterizationEnabled = NO`
    /// drops every primitive before rasterisation, so obeying it literally
    /// would turn `crcbl-render`'s shadow and depth-prepass mesh pipelines into
    /// passes that write no depth — a wrong picture with a clean log. A nil
    /// fragment function is passed through instead, and if Metal does reject it
    /// the refusal arrives as [`HalError::PipelineCreation`] carrying Metal's
    /// own message, which is a loud failure a reader can act on.
    pub(crate) fn create_mesh_pipeline_impl(
        &self,
        desc: &crcbl_hal::MeshPipelineDesc<'_>,
    ) -> Result<GraphicsPipelineHandle, HalError> {
        // First, and before any handle is resolved: a caller on a device or an
        // OS that has no mesh stage needs to hear which of the two it was, not
        // which handle was stale. `crcbl_mtl::quirk` owns both questions.
        crate::quirk::check_mesh_support(
            self.inner.raw.supportsFamily(MTLGPUFamily::Metal3),
            NSProcessInfo::processInfo()
                .operatingSystemVersion()
                .majorVersion as i64,
        )?;
        // The half of the workgroup-size check that needs no device. The other
        // half is against the built pipeline's own ceilings, below.
        desc.check_workgroup_sizes()?;
        self.check_pipeline_layout(desc.layout)?;
        self.check_color_targets(desc.fragment.is_some(), desc.color_targets)?;
        crate::quirk::check_depth_clamp(desc.primitive, self.inner.caps.features)?;
        check_polygon_mode(desc.primitive, self.inner.caps.features)?;
        let samples = raster_sample_count(&desc.multisample);

        let descriptor = MTLMeshRenderPipelineDescriptor::new();
        if let Some(label) = desc.label {
            descriptor.setLabel(Some(&NSString::from_str(label)));
        }
        // "object" and "mesh" rather than "task" and "mesh", because the
        // message names the slot Metal was asked for and MSL calls the first
        // one `[[object]]`.
        let object = match desc.task {
            Some(entry) => Some(self.function(entry, "object")?),
            None => None,
        };
        let mesh = self.function(desc.mesh, "mesh")?;
        let fragment = match desc.fragment {
            Some(entry) => Some(self.function(entry, "fragment")?),
            None => None,
        };
        // SAFETY: `objc2` marks these three unsafe because a function put in a
        // stage's slot must be one that stage can run and Metal does not check
        // it at the setter. Each came from `function`, which resolved it by
        // name out of an `MTLLibrary` this device compiled, and a name that is
        // not a function of that library is the `None` that call already turned
        // into an error. A function of the wrong *kind* — `fragmentMain` in the
        // mesh slot — is what `newRenderPipelineStateWithMeshDescriptor:` below
        // returns an `NSError` for, which is where the seam reports it.
        unsafe {
            descriptor.setObjectFunction(object.as_deref());
            descriptor.setMeshFunction(Some(&mesh));
            descriptor.setFragmentFunction(fragment.as_deref());
        }
        // SAFETY: `objc2` marks this unsafe because Metal does not bounds-check
        // the sample count. `raster_sample_count` answers the seam's own
        // `MultisampleState::samples`, which `check_color_targets` above shares
        // with the raster path and which the classic descriptor takes through
        // the identical property.
        unsafe { descriptor.setRasterSampleCount(to_ns(u64::from(samples))) };
        descriptor.setAlphaToCoverageEnabled(desc.multisample.alpha_to_coverage);
        fill_color_attachments(&descriptor.colorAttachments(), desc.color_targets);

        let plan = self.depth_stencil_plan(desc.depth_stencil, desc.label)?;
        if let Some(format) = plan.depth {
            descriptor.setDepthAttachmentPixelFormat(format);
        }
        if let Some(format) = plan.stencil {
            descriptor.setStencilAttachmentPixelFormat(format);
        }

        // `check_workgroup_sizes` above ruled out the zero and the overflow, so
        // both products are a positive `u32` and the casts widen.
        let object_threads = threadgroup_size(desc.task_workgroup_size);
        let mesh_threads = threadgroup_size(desc.mesh_workgroup_size);
        if desc.task.is_some() {
            descriptor.setMaxTotalThreadsPerObjectThreadgroup(to_ns(u64::from(
                threadgroup_product(desc.task_workgroup_size),
            )));
        }
        descriptor.setMaxTotalThreadsPerMeshThreadgroup(to_ns(u64::from(threadgroup_product(
            desc.mesh_workgroup_size,
        ))));

        let label = desc.label.unwrap_or("<unlabelled>");
        let mut reflection = None;
        let raw = self
            .inner
            .raw
            .newRenderPipelineStateWithMeshDescriptor_options_reflection_error(
                &descriptor,
                MTLPipelineOption::BindingInfo,
                Some(&mut reflection),
            )
            .map_err(|error| {
                HalError::PipelineCreation(format!(
                    "MTLDevice::newRenderPipelineStateWithMeshDescriptor:options:reflection:error: \
                     rejected `{label}`: {error}"
                ))
            })?;

        // The other half of the size check, against what this device compiled
        // the functions into — the mesh twin of the compute path's
        // `maxTotalThreadsPerThreadgroup` guard, and it exists for the same
        // reason: Metal answers an over-large threadgroup at the draw by
        // raising, and a raise aborts the process.
        check_threadgroup_ceiling(
            label,
            "Mesh",
            desc.mesh_workgroup_size,
            raw.maxTotalThreadsPerMeshThreadgroup() as u64,
        )?;
        if desc.task.is_some() {
            check_threadgroup_ceiling(
                label,
                "Object",
                desc.task_workgroup_size,
                raw.maxTotalThreadsPerObjectThreadgroup() as u64,
            )?;
        }

        let handle = self
            .state()
            .graphics_pipelines
            .insert(GraphicsPipelineEntry {
                owner: self.inner.id,
                raw,
                depth_stencil: plan.state,
                // The topology in here is **not** read by a mesh draw — the
                // mesh shader's own `[outputtopology(…)]` decides it, which is
                // what `MeshPipelineDesc::primitive` says — but every other
                // field is: cull mode, winding, fill mode, depth clip and depth
                // bias are encoder state on Metal whichever stage produced the
                // primitive.
                raster: raster_state(desc.primitive, desc.depth_stencil),
                mesh: Some(MeshThreadgroups {
                    object: object_threads,
                    mesh: mesh_threads,
                }),
                mask: mesh_mask(label, reflection.as_deref()),
            });
        Ok(self.stamp(handle))
    }
}

/// The mask a raster pipeline's reflection describes, over both raster stages.
///
/// `None` — Metal declining to hand back a reflection at all — is
/// [`BindingMask::all`], which is `crcbl_mtl::binding_mask`'s one-directional
/// rule: a mask that over-reports costs a redundant `set*`, and one that
/// under-reports drops a bind nothing reports as missing.
///
/// The tile stage is not read. This backend builds no tile pipeline — there is
/// no `MTLTileRenderPipelineDescriptor` anywhere in it — so `tileBindings`
/// would always be empty, and a stage `crcbl_mtl::bind_cache` has no argument
/// tables for has nowhere to put a bit.
fn raster_mask(label: &str, reflection: Option<&MTLRenderPipelineReflection>) -> BindingMask {
    let Some(reflection) = reflection else {
        missing_reflection(label);
        return BindingMask::all();
    };
    BindingMask::from_reflection(
        reflection
            .vertexBindings()
            .iter()
            .map(|binding| reflected(Stage::Vertex, &binding))
            .chain(
                reflection
                    .fragmentBindings()
                    .iter()
                    .map(|binding| reflected(Stage::Fragment, &binding)),
            ),
    )
}

/// Object and mesh functions have independent native argument tables.
fn mesh_mask(label: &str, reflection: Option<&MTLRenderPipelineReflection>) -> BindingMask {
    let Some(reflection) = reflection else {
        missing_reflection(label);
        return BindingMask::all();
    };
    BindingMask::from_reflection(
        reflection
            .objectBindings()
            .iter()
            .map(|binding| reflected(Stage::Object, &binding))
            .chain(
                reflection
                    .meshBindings()
                    .iter()
                    .map(|binding| reflected(Stage::Mesh, &binding)),
            )
            .chain(
                reflection
                    .fragmentBindings()
                    .iter()
                    .map(|binding| reflected(Stage::Fragment, &binding)),
            ),
    )
}

/// Says which pipeline fell back to binding everything, so the fallback is
/// visible rather than silent.
///
/// `warn` rather than `debug`, and the level is the point: nothing is wrong
/// with the picture such a pipeline draws, but every slot it binds that its
/// functions do not read is a debug-layer finding per draw, and the one place
/// those findings are read is CI's `mtl e2e` log, whose filter admits `warn`
/// and not `debug` (`crcbl_core::log`'s default). A reader chasing an
/// `unused binding in encoder` count there has to be able to rule this out.
fn missing_reflection(label: &str) {
    crcbl_core::log::warn!(
        "crcbl-mtl: `{label}` was created with MTLPipelineOption::BindingInfo and Metal returned \
         no reflection, so every argument-table slot its layout permits will be bound"
    );
}

/// One `MTLBinding` as `crcbl_mtl::binding_mask` takes it.
///
/// `MTLBindingType` is wider than Metal's three argument tables — threadgroup
/// memory, imageblocks, an object payload, a visible-function or intersection
/// table, an acceleration structure, a tensor — and every one of those numbers
/// in a space of its own. Each becomes `table: None`, which sets no bit at all
/// rather than one belonging to a buffer of the same index.
fn reflected(stage: Stage, binding: &ProtocolObject<dyn MTLBinding>) -> Reflected {
    let kind = binding.r#type();
    let table = if kind == MTLBindingType::Buffer {
        Some(Table::Buffer)
    } else if kind == MTLBindingType::Texture {
        Some(Table::Texture)
    } else if kind == MTLBindingType::Sampler {
        Some(Table::Sampler)
    } else {
        None
    };
    Reflected {
        stage,
        table,
        // `NSUInteger` is `usize` here, and an argument-table index is bounded
        // by `Table::capacity` — so the narrowing has nothing real to lose. The
        // saturating fallback is safe anyway: `BindingMask::uses` answers
        // `true` for anything past its width, which is the direction a
        // truncated index has to be wrong in.
        index: u32::try_from(binding.index()).unwrap_or(u32::MAX),
        used: binding.isUsed(),
    }
}

impl MetalDevice {
    /// The colour-target rules both pipeline kinds obey, checked before either
    /// descriptor is touched.
    ///
    /// Three of them, and all three are Metal's rather than the seam's:
    ///
    /// * **A nil fragment function may sit beside no colour attachment.** That
    ///   pairing is Metal's depth-only pipeline, and a colour format beside a
    ///   nil fragment function raises. The seam already calls the combination
    ///   out (`fragment` is "`None` for a depth-only pass"), so this is a
    ///   caller bug caught before it becomes an abort.
    /// * **The attachment count fits the array.** What makes
    ///   [`fill_color_attachments`]'s unchecked subscript sound.
    /// * **No target is a depth/stencil format**, which
    ///   `setPixelFormat:` on a colour slot has no meaning for.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`], naming which rule and which target.
    fn check_color_targets(
        &self,
        has_fragment: bool,
        targets: &[crcbl_hal::ColorTargetState],
    ) -> Result<(), HalError> {
        if !has_fragment && !targets.is_empty() {
            return Err(HalError::InvalidDescriptor(format!(
                "a pipeline with no fragment stage declares {} colour target(s); Metal permits a \
                 nil fragment function only for a depth-only pipeline",
                targets.len()
            )));
        }
        let ceiling = self.inner.caps.limits.max_color_attachments as usize;
        if targets.len() > ceiling {
            return Err(HalError::InvalidDescriptor(format!(
                "{} colour targets exceed this device's limit of {ceiling}",
                targets.len()
            )));
        }
        for (index, target) in targets.iter().enumerate() {
            if target.format.is_depth_stencil() {
                return Err(HalError::InvalidDescriptor(format!(
                    "colour target {index} is {:?}, which is a depth/stencil format",
                    target.format
                )));
            }
        }
        Ok(())
    }

    /// The depth/stencil object a pipeline binds, and the attachment formats
    /// its descriptor must declare.
    ///
    /// Shared by both pipeline kinds because Metal's two descriptors carry the
    /// same two format properties; the caller sets whichever of them this
    /// answers `Some` for, since the property is the one thing the two types do
    /// not share a Rust name for.
    ///
    /// # Errors
    ///
    /// [`HalError::InvalidDescriptor`] for a `format` with no depth plane, or a
    /// stencil state on a format with no stencil plane —
    /// `setStencilAttachmentPixelFormat:` with such a format raises.
    fn depth_stencil_plan(
        &self,
        state: Option<DepthStencilState>,
        label: Option<&str>,
    ) -> Result<DepthStencilPlan, HalError> {
        let Some(state) = state else {
            // The device's shared always-pass state, not nil. Which object a
            // no-depth pipeline binds is decided here, once per pipeline,
            // rather than at every bind — see
            // [`DeviceInner::default_depth_stencil`].
            return Ok(DepthStencilPlan {
                state: self.inner.default_depth_stencil.clone(),
                depth: None,
                stencil: None,
            });
        };
        if !state.format.is_depth_stencil() {
            return Err(HalError::InvalidDescriptor(format!(
                "DepthStencilState::format is {:?}, which has no depth plane",
                state.format
            )));
        }
        // Keyed off the format exactly as `begin_render_pass` is: a `D32Float`
        // pipeline has no stencil plane to declare, and declaring one whose
        // format has no stencil raises.
        let stencil = if state.format.has_stencil() {
            Some(conv::pixel_format(state.format))
        } else if state.stencil.is_some() {
            return Err(HalError::InvalidDescriptor(format!(
                "a stencil state on a {:?} pipeline, which has no stencil plane to test",
                state.format
            )));
        } else {
            None
        };
        Ok(DepthStencilPlan {
            state: self.depth_stencil_state(&state, label)?,
            depth: Some(conv::pixel_format(state.format)),
            stencil,
        })
    }

    /// Builds an `MTLComputePipelineState`.
    ///
    /// The descriptor form rather than
    /// `newComputePipelineStateWithFunction:error:`, because only the
    /// descriptor carries a label — which is what names the pipeline in an
    /// Xcode GPU capture, and this backend labels every object it can.
    ///
    /// # The workgroup size is checked here, twice
    ///
    /// This is the backend
    /// [`ComputePipelineDesc::workgroup_size`](crcbl_hal::ComputePipelineDesc::workgroup_size)
    /// exists for, and the one that cannot see what the shader declared: MSL's
    /// `[[kernel]]` says nothing about thread counts. So both checks that *are*
    /// possible happen at creation, where an error can still be returned —
    /// against the seam's limits, and against the compiled kernel's own
    /// `maxTotalThreadsPerThreadgroup`, which Metal derives from its register
    /// use and which a dispatch exceeding raises on. A raise from Objective-C
    /// aborts the process, so catching it here is the difference between an
    /// error a caller handles and a dead one.
    pub(crate) fn create_compute_pipeline_impl(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        self.check_pipeline_layout(desc.layout)?;
        desc.check_workgroup_size(&self.inner.caps.limits)?;
        let descriptor = MTLComputePipelineDescriptor::new();
        let function = self.function(desc.compute, "compute")?;
        descriptor.setComputeFunction(Some(&function));
        if let Some(label) = desc.label {
            descriptor.setLabel(Some(&NSString::from_str(label)));
        }
        let label = desc.label.unwrap_or("<unlabelled>");
        let mut reflection = None;
        let raw = self
            .inner
            .raw
            .newComputePipelineStateWithDescriptor_options_reflection_error(
                &descriptor,
                MTLPipelineOption::BindingInfo,
                Some(&mut reflection),
            )
            .map_err(|error| {
                HalError::PipelineCreation(format!(
                    "MTLDevice::newComputePipelineStateWithDescriptor:options:reflection:error: \
                     rejected `{label}`: {error}"
                ))
            })?;

        let [x, y, z] = desc.workgroup_size;
        let invocations = u64::from(x) * u64::from(y) * u64::from(z);
        let allowed = raw.maxTotalThreadsPerThreadgroup() as u64;
        if invocations > allowed {
            return Err(HalError::PipelineCreation(format!(
                "`{label}` asks for {invocations} threads per threadgroup ({:?}), and this \
                 kernel's maxTotalThreadsPerThreadgroup is {allowed} — Metal raises at the \
                 dispatch rather than reporting it, and a raise aborts the process",
                desc.workgroup_size
            )));
        }

        let mask = reflection.as_deref().map_or_else(
            || {
                missing_reflection(label);
                BindingMask::all()
            },
            |reflection| {
                BindingMask::from_reflection(
                    reflection
                        .bindings()
                        .iter()
                        .map(|binding| reflected(Stage::Compute, &binding)),
                )
            },
        );
        let handle = self.state().compute_pipelines.insert(ComputePipelineEntry {
            owner: self.inner.id,
            raw,
            threads_per_threadgroup: MTLSize {
                width: to_ns(u64::from(x)),
                height: to_ns(u64::from(y)),
                depth: to_ns(u64::from(z)),
            },
            mask,
        });
        Ok(self.stamp(handle))
    }

    /// Resolves a [`ShaderEntry`] to the named `MTLFunction`.
    ///
    /// Metal looks a function up by name and answers nil for a miss, with no
    /// diagnostic of its own — so the message here is the only thing that says
    /// *which* name was not found, and in which stage's slot it was wanted.
    fn function(
        &self,
        entry: ShaderEntry<'_>,
        stage: &str,
    ) -> Result<Retained<ProtocolObject<dyn MTLFunction>>, HalError> {
        let library = {
            let state = self.state();
            lookup(
                &state.shader_modules,
                "shader module",
                entry.module,
                &*self.inner,
            )?
            .raw
            .clone()
        };
        library
            .newFunctionWithName(&NSString::from_str(entry.entry_point))
            .ok_or_else(|| {
                HalError::ShaderCompilation(format!(
                    "the module has no function named `{}` for the {stage} stage; Metal resolves \
                     an entry point by name, and the MSL artifact's names are the ones \
                     spirv/manifest.txt recorded from OpEntryPoint",
                    entry.entry_point
                ))
            })
    }

    /// Turns the seam's depth/stencil state into the `MTLDepthStencilState` the
    /// encoder binds.
    fn depth_stencil_state(
        &self,
        state: &DepthStencilState,
        label: Option<&str>,
    ) -> Result<Retained<ProtocolObject<dyn MTLDepthStencilState>>, HalError> {
        let descriptor = MTLDepthStencilDescriptor::new();
        // `compare_function` performs no reversed-Z flip; see `conv`.
        descriptor.setDepthCompareFunction(conv::compare_function(state.depth_compare));
        descriptor.setDepthWriteEnabled(state.depth_write);
        if let Some(stencil) = state.stencil {
            descriptor.setFrontFaceStencil(Some(&stencil_face(&stencil, true)));
            descriptor.setBackFaceStencil(Some(&stencil_face(&stencil, false)));
        }
        if let Some(label) = label {
            descriptor.setLabel(Some(&NSString::from_str(label)));
        }
        self.inner
            .raw
            .newDepthStencilStateWithDescriptor(&descriptor)
            .ok_or_else(|| {
                HalError::PipelineCreation(
                    "MTLDevice::newDepthStencilStateWithDescriptor: returned nil".to_string(),
                )
            })
    }

    /// Checks that a pipeline layout handle is one this device issued.
    ///
    /// The layout carries nothing a pipeline needs while it can only be empty,
    /// so this is the whole of what a pipeline does with it — and it is not
    /// ceremony: obligation 3 says a handle from another device must be
    /// [`HalError::ForeignObject`] rather than silently accepted.
    fn check_pipeline_layout(&self, layout: PipelineLayoutHandle) -> Result<(), HalError> {
        let state = self.state();
        lookup(
            &state.pipeline_layouts,
            "pipeline layout",
            layout,
            &*self.inner,
        )?;
        Ok(())
    }

    /// Removes a pipeline-family object from its pool.
    pub(crate) fn destroy_shader_module_impl(&self, module: ShaderModuleHandle) {
        let mut state = self.state();
        crate::device::take_owned(&mut state.shader_modules, module, &*self.inner);
    }

    pub(crate) fn destroy_pipeline_layout_impl(&self, layout: PipelineLayoutHandle) {
        let mut state = self.state();
        crate::device::take_owned(&mut state.pipeline_layouts, layout, &*self.inner);
    }

    pub(crate) fn destroy_graphics_pipeline_impl(&self, pipeline: GraphicsPipelineHandle) {
        let mut state = self.state();
        crate::device::take_owned(&mut state.graphics_pipelines, pipeline, &*self.inner);
    }

    pub(crate) fn destroy_compute_pipeline_impl(&self, pipeline: ComputePipelineHandle) {
        let mut state = self.state();
        crate::device::take_owned(&mut state.compute_pipelines, pipeline, &*self.inner);
    }
}

/// The `MTLDepthStencilState` a pipeline that declares none is bound with, so
/// that `setDepthStencilState:` is never handed nil.
///
/// # Why nil is not an option
///
/// `setDepthStencilState:nil` **hangs** GitHub's `Apple Paravirtual device`:
/// every draw this backend recorded faulted there with
/// `kIOGPUCommandBufferCallbackErrorHang` while a render-pass clear read back
/// correctly, and a ten-probe bisect on `6a59e89` narrowed it to that one call
/// with that one argument. A hand-encoded pass plus `setDepthStencilState:nil`
/// hung; the same pass plus a real state object passed; each of the other five
/// rasteriser calls passed on its own. Metal documents nil as "reset to the
/// default", so this is a driver bug rather than misuse — but a bug on a device
/// the project ships to, and the substitution costs one object per device.
///
/// # Why it is a no-op for rendering
///
/// What nil is documented to restore is "the depth test always passes and depth
/// writes are disabled", and this builds exactly that — but it **sets** every
/// field rather than trusting a default. `objc2-metal` is a generated ABI
/// binding: `MTLDepthStencilDescriptor::new` is `[MTLDepthStencilDescriptor
/// new]` and nothing in the crate states what the fields come back as, so
/// leaving one unset would be relying on a value that is not written down
/// anywhere this workspace can read.
///
/// * `depthCompareFunction` is `Always` and `depthWriteEnabled` is false, which
///   is the documented no-state behaviour verbatim.
/// * Both facings compare `Always` and keep on all three outcomes, so the
///   stencil test rejects nothing and no stencil write happens. The read and
///   write masks are left alone deliberately: `Always` reads no bits and `Keep`
///   writes none, so neither mask can be observed whatever it defaults to.
///
/// Which makes the state unobservable in the image for every pipeline it is
/// bound for — and it is bound for exactly the pipelines whose
/// [`GraphicsPipelineDesc::depth_stencil`] is `None`, which declare no depth or
/// stencil attachment format at all.
///
/// # Errors
///
/// [`HalError::Backend`] when `newDepthStencilStateWithDescriptor:` returns
/// nil, which fails device creation rather than leaving a device that cannot
/// bind a pipeline.
pub(crate) fn default_depth_stencil_state(
    raw: &ProtocolObject<dyn MTLDevice>,
) -> Result<Retained<ProtocolObject<dyn MTLDepthStencilState>>, HalError> {
    let face = MTLStencilDescriptor::new();
    face.setStencilCompareFunction(MTLCompareFunction::Always);
    face.setStencilFailureOperation(MTLStencilOperation::Keep);
    face.setDepthFailureOperation(MTLStencilOperation::Keep);
    face.setDepthStencilPassOperation(MTLStencilOperation::Keep);

    let descriptor = MTLDepthStencilDescriptor::new();
    descriptor.setDepthCompareFunction(MTLCompareFunction::Always);
    descriptor.setDepthWriteEnabled(false);
    // Both setters copy, so one descriptor can serve both facings.
    descriptor.setFrontFaceStencil(Some(&face));
    descriptor.setBackFaceStencil(Some(&face));
    descriptor.setLabel(Some(&NSString::from_str(
        "crcbl-mtl default depth/stencil (always, no write)",
    )));

    raw.newDepthStencilStateWithDescriptor(&descriptor)
        .ok_or_else(|| {
            HalError::Backend(
                "MTLDevice::newDepthStencilStateWithDescriptor: returned nil for the default \
                 always-pass state, which every pipeline without a depth/stencil state binds"
                    .to_string(),
            )
        })
}

/// One facing's stencil state.
///
/// The seam carries the read and write masks once for both facings while Metal
/// carries them per facing, so both copies get the same pair — which is what
/// the seam's single field means.
fn stencil_face(stencil: &StencilState, front: bool) -> Retained<MTLStencilDescriptor> {
    let face = if front { stencil.front } else { stencil.back };
    let descriptor = MTLStencilDescriptor::new();
    descriptor.setStencilCompareFunction(conv::compare_function(face.compare));
    descriptor.setStencilFailureOperation(conv::stencil_operation(face.fail_op));
    descriptor.setDepthFailureOperation(conv::stencil_operation(face.depth_fail_op));
    descriptor.setDepthStencilPassOperation(conv::stencil_operation(face.pass_op));
    descriptor.setReadMask(stencil.read_mask);
    descriptor.setWriteMask(stencil.write_mask);
    descriptor
}

/// What [`MetalDevice::depth_stencil_plan`] answers: the object the encoder
/// binds, and the two attachment formats the pipeline descriptor declares.
///
/// The formats come back rather than being set, because they are the one part
/// of the depth/stencil decision `MTLRenderPipelineDescriptor` and
/// `MTLMeshRenderPipelineDescriptor` do not share a Rust method name for.
struct DepthStencilPlan {
    state: Retained<ProtocolObject<dyn MTLDepthStencilState>>,
    /// `None` for a pipeline with no depth attachment, which is
    /// `MTLPixelFormatInvalid` — the descriptor's own default, so it is left
    /// alone rather than written.
    depth: Option<MTLPixelFormat>,
    /// `None` for a depth format with no stencil plane, on the same terms.
    stencil: Option<MTLPixelFormat>,
}

/// Fills a pipeline descriptor's colour attachments from the seam's targets.
///
/// Shared by both pipeline kinds because `colorAttachments` is literally the
/// same `MTLRenderPipelineColorAttachmentDescriptorArray` on both descriptors.
///
/// Infallible, because every rule that could refuse a target is
/// [`MetalDevice::check_color_targets`]'s and runs before this — which is also
/// what makes the subscript below sound.
fn fill_color_attachments(
    attachments: &MTLRenderPipelineColorAttachmentDescriptorArray,
    targets: &[crcbl_hal::ColorTargetState],
) {
    for (index, target) in targets.iter().enumerate() {
        // SAFETY: `objc2` marks the subscript unsafe because Metal does not
        // bounds-check the attachment index. `check_color_targets` bounded
        // `targets.len()` by this device's `max_color_attachments`, which sits
        // at the seam's floor and so is at or below the array's own length —
        // the same argument `begin_render_pass` makes for the render pass
        // descriptor's identical array.
        let slot = unsafe { attachments.objectAtIndexedSubscript(index) };
        slot.setPixelFormat(conv::pixel_format(target.format));
        slot.setWriteMask(conv::color_write_mask(target.write_mask));
        if let Some(blend) = target.blend {
            slot.setBlendingEnabled(true);
            slot.setSourceRGBBlendFactor(conv::blend_factor(blend.color_src));
            slot.setDestinationRGBBlendFactor(conv::blend_factor(blend.color_dst));
            slot.setRgbBlendOperation(conv::blend_operation(blend.color_op));
            slot.setSourceAlphaBlendFactor(conv::blend_factor(blend.alpha_src));
            slot.setDestinationAlphaBlendFactor(conv::blend_factor(blend.alpha_dst));
            slot.setAlphaBlendOperation(conv::blend_operation(blend.alpha_op));
        }
    }
}

/// The half of a pipeline Metal keeps on the encoder, for either kind.
///
/// [`RasterState::primitive`] is meaningless on a mesh pipeline — the mesh
/// shader's `[outputtopology(…)]` decides the topology and no mesh draw reads
/// this — but every other field applies to both, so the conversion is one
/// function rather than two that agree today.
fn raster_state(
    primitive: crcbl_hal::PrimitiveState,
    depth_stencil: Option<DepthStencilState>,
) -> RasterState {
    RasterState {
        primitive: conv::primitive_type(primitive.topology),
        cull: conv::cull_mode(primitive.cull_mode),
        winding: conv::winding(primitive.front_face),
        fill: conv::fill_mode(primitive.polygon_mode),
        clip: conv::depth_clip_mode(primitive.depth_clamp),
        bias: depth_stencil.map_or([0.0; 3], |state| {
            [
                state.bias.constant as f32,
                state.bias.slope_scale,
                state.bias.clamp,
            ]
        }),
    }
}

/// A declared workgroup size as the `MTLSize` a draw or dispatch passes.
fn threadgroup_size([x, y, z]: [u32; 3]) -> MTLSize {
    MTLSize {
        width: to_ns(u64::from(x)),
        height: to_ns(u64::from(y)),
        depth: to_ns(u64::from(z)),
    }
}

/// Invocations one workgroup of that size holds.
///
/// Cannot overflow where this is called: `MeshPipelineDesc::check_workgroup_sizes`
/// has already refused a size whose product does not fit a `u32`, so the
/// saturating multiply is a total function rather than a swallowed failure —
/// and it saturates *upward*, so a size that somehow reached here without that
/// check would fail the ceiling comparison rather than pass it.
fn threadgroup_product([x, y, z]: [u32; 3]) -> u32 {
    x.saturating_mul(y).saturating_mul(z)
}

/// Refuses a mesh or object threadgroup Metal compiled the functions too large
/// for.
///
/// `selector` is spelled as Metal spells it — `Mesh` or `Object` — because the
/// message names the property a reader would go and look at.
///
/// # Errors
///
/// [`HalError::PipelineCreation`] naming both numbers. It is an error rather
/// than a debug assertion because Metal answers an over-large threadgroup at
/// the *draw* by raising, and a raise from Objective-C aborts the process.
fn check_threadgroup_ceiling(
    label: &str,
    selector: &str,
    size: [u32; 3],
    allowed: u64,
) -> Result<(), HalError> {
    let invocations = u64::from(threadgroup_product(size));
    if invocations > allowed {
        return Err(HalError::PipelineCreation(format!(
            "`{label}` asks for {invocations} threads per {} threadgroup ({size:?}), and this \
             pipeline's maxTotalThreadsPer{selector}Threadgroup is {allowed} — Metal raises at the \
             draw rather than reporting it, and a raise aborts the process",
            selector.to_lowercase()
        )));
    }
    Ok(())
}

/// Refuses a wireframe pipeline on a device that was not granted
/// [`Features::POLYGON_MODE_LINE`]: `setTriangleFillMode:` would draw it on any
/// Mac, on a device whose caps say it cannot.
///
/// # Errors
///
/// [`HalError::Unsupported`], the variant a caller matches on to take the
/// fallback.
fn check_polygon_mode(primitive: PrimitiveState, features: Features) -> Result<(), HalError> {
    if primitive.polygon_mode == PolygonMode::Line
        && !features.contains(Features::POLYGON_MODE_LINE)
    {
        return Err(HalError::Unsupported {
            backend: BackendKind::Metal,
            what: "PolygonMode::Line on a device without POLYGON_MODE_LINE",
        });
    }
    Ok(())
}

/// The sample count a pipeline rasterises at.
///
/// `setRasterSampleCount` rejects `0`, and the seam's `1` and Metal's `1` mean
/// the same thing — no multisampling — so a zero is read as the count it was
/// meant to be rather than refused.
///
/// There is nothing else here to check, and that is the point: Metal has no
/// per-pipeline sample mask, so [`MultisampleState`] does not carry one. Every
/// pipeline rasterises with all of its samples covered on every backend.
fn raster_sample_count(multisample: &MultisampleState) -> u32 {
    multisample.samples.max(1)
}
