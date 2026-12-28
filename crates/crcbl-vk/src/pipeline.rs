//! Shader modules, descriptor layouts, bind groups, samplers and pipelines —
//! milestone 2 of stage 2's ladder.
//!
//! # No vertex input state, anywhere
//!
//! [`vk::PipelineVertexInputStateCreateInfo`] is created empty and stays empty.
//! That is not a simplification: `crcbl-hal`'s pipeline module has no
//! vertex-buffer layout and there is no `bind_vertex_buffer`, because **vertex
//! pulling is the only geometry path** (topic 03
//! §3.1: "Vertex pulling everywhere (established in stage 2): position/attr
//! streams as storage buffers, no pipeline vertex-input state to vary per
//! mesh"). A pipeline that varied with the mesh is the thing that stops ten
//! objects and ten thousand objects recording the same commands.
//!
//! # Dynamic rendering, so there is no render pass to be compatible with
//!
//! Pipelines declare attachment *formats* through
//! [`vk::PipelineRenderingCreateInfo`], never a `VkRenderPass`. The seam is
//! shaped that way on purpose, and it is why
//! [`GraphicsPipelineDesc`] carries
//! `color_targets` while the attachments themselves arrive at
//! `begin_render_pass`.
//!
//! # One descriptor pool per bind group
//!
//! Coarse, and deliberately so for P1.2. A `VkDescriptorPool` sized exactly for
//! one set cannot fragment, cannot run out, and cannot be recycled wrong — and
//! recycling is what stage 2 §2.2 wants ("Per-frame:
//! … descriptor recycling"), which needs the frame ring the render graph will
//! own at P1.3. Guessing that ring's shape here, to save a driver allocation on
//! a path that runs a handful of times at startup, is the wrong trade. It is
//! the same argument `command.rs` makes for one command pool per encoder.
//!
//! # Bindless is declared here and exercised at P3
//!
//! [`BindingFlags`] is translated in full —
//! `PARTIALLY_BOUND`, `UPDATE_AFTER_BIND` and `VARIABLE_COUNT` all reach the
//! driver — and a Tier B device **rejects** them rather than ignoring them,
//! which is what the seam requires: "a bindless array quietly downgraded to a
//! fixed one reads garbage at index 4097". What is not here is a bindless array
//! at scale; that is topic 03's, at P3.
//!
//! # The driver compiles outside the device lock
//!
//! `vkCreateGraphicsPipelines` and `vkCreateComputePipelines` are where the
//! driver compiles the shaders — hundreds of milliseconds per pipeline on a
//! cold cache — and Vulkan lets any number of threads make them at once. So
//! every pipeline path here works in three steps: under the state lock it
//! validates the descriptor and resolves every handle the create-info names to
//! a raw Vulkan object, and pins those objects ([`CompilePin`]); it releases the
//! lock for the driver call; and it retakes the lock to insert the pipeline.
//! Another thread's `create_buffer` or `submit` therefore runs during the
//! compile rather than after it, and so do other compiles.
//!
//! The pin is what makes releasing the lock sound. The modules and the layout
//! must stay alive until the driver returns, and another thread may destroy
//! either in the meantime. `destroy_*` parks them in the deletion queue as
//! usual — the handle is dead at once — and `poll_retire` refuses to free a
//! pinned object however far the timeline has run, so the `vkDestroy*` waits
//! for the first pass after the compile has finished. See `crate::deletion`.

use std::sync::{
    Arc,
    MutexGuard,
};

use ash::vk;
use ash::vk::Handle as _;

use crcbl_hal::{
    BindGroupLayoutEntry,
    BindGroupLayoutHandle,
    BindingKind,
    ComputePipelineDesc,
    ComputePipelineHandle,
    Features,
    HalError,
    PipelineLayoutDesc,
    PipelineLayoutHandle,
    SamplerDesc,
    SamplerHandle,
    ShaderEntry,
    ShaderModuleDesc,
    ShaderModuleHandle,
    ShaderSources,
    ShaderStages,
};
#[cfg(doc)]
use crcbl_hal::{
    BindingFlags,
    GraphicsPipelineDesc,
};

use crate::conv;
use crate::device::{
    DeviceInner,
    DeviceState,
    VkDevice,
    lookup,
};
use crate::spirv;

mod bindings;
mod graphics;

pub(crate) use bindings::variable_count_from_entries;

/// A compiled shader module, and what it contains.
#[derive(Debug)]
pub(crate) struct ShaderModuleEntry {
    pub(crate) owner: u64,
    pub(crate) raw: vk::ShaderModule,
    /// The module's own words, kept so pipeline creation can check an entry
    /// point *before* the driver does. A few kilobytes per module, once.
    pub(crate) words: Vec<u32>,
}

/// A descriptor-set layout, plus everything a bind group needs to know about
/// it that Vulkan will not hand back.
#[derive(Debug)]
pub(crate) struct BindGroupLayoutEntryRecord {
    pub(crate) owner: u64,
    pub(crate) raw: vk::DescriptorSetLayout,
    /// The declared bindings, in the order the caller gave them.
    pub(crate) entries: Vec<BindGroupLayoutEntry>,
    /// Whether any binding is `UPDATE_AFTER_BIND`, which the pool must also be
    /// created with — a mismatch is `VUID-vkAllocateDescriptorSets-pSetLayouts-03044`.
    pub(crate) update_after_bind: bool,
    /// The binding number carrying `VARIABLE_COUNT`, if any.
    pub(crate) variable_binding: Option<u32>,
}

/// A descriptor set and the pool it was allocated from.
#[derive(Debug)]
pub(crate) struct BindGroupEntryRecord {
    pub(crate) owner: u64,
    pub(crate) raw: vk::DescriptorSet,
    /// Freed as a unit; see the module docs on one pool per group.
    pub(crate) pool: vk::DescriptorPool,
    pub(crate) layout: BindGroupLayoutHandle,
    /// Whether the layout allows writes while command buffers are pending.
    pub(crate) update_after_bind: bool,
}

/// A pipeline layout.
#[derive(Debug)]
pub(crate) struct PipelineLayoutEntry {
    pub(crate) owner: u64,
    pub(crate) raw: vk::PipelineLayout,
    /// Push-constant stages, so `push_constants` can pass the right mask
    /// without the caller's `stages` having to agree exactly.
    pub(crate) push_constant_stages: vk::ShaderStageFlags,
    pub(crate) push_constant_size: u32,
    /// Every storage buffer the sets declare, with the stride each declares —
    /// what `entry_name` holds every stage's module to. Kept here because a
    /// pipeline names its layout, not its sets.
    pub(crate) storage_strides: Vec<spirv::StorageBuffer>,
}

/// A graphics or compute pipeline.
#[derive(Debug)]
pub(crate) struct PipelineEntry {
    pub(crate) owner: u64,
    pub(crate) raw: vk::Pipeline,
}

/// A sampler.
#[derive(Debug)]
pub(crate) struct SamplerEntry {
    pub(crate) owner: u64,
    pub(crate) raw: vk::Sampler,
}

// --- creation --------------------------------------------------------------

impl VkDevice {
    pub(crate) fn create_shader_module_impl(
        &self,
        desc: &ShaderModuleDesc<'_>,
    ) -> Result<ShaderModuleHandle, HalError> {
        // Vulkan consumes SPIR-V and nothing else. `desc.wgsl` is ignored
        // rather than translated: a WGSL→SPIR-V frontend inside the Vulkan
        // backend would be a second shader compiler in the hot path to fix a
        // problem no Vulkan driver has, and the engine's SPIR-V is the artifact
        // this backend was designed around — including the `DrawParameters`
        // capability that vertex pulling needs and that naga cannot read.
        if desc.spirv.is_empty() {
            return Err(desc.unusable(ShaderSources::SPIRV));
        }

        // Parsed before the driver sees it, so "these are bytes, not words" and
        // "this module has no entry points" are reported by name rather than as
        // a driver error at pipeline creation.
        let entry_points = spirv::entry_points(desc.spirv).map_err(HalError::ShaderCompilation)?;
        if entry_points.is_empty() {
            return Err(HalError::ShaderCompilation(
                "the module declares no OpEntryPoint, so no pipeline could ever use it".to_string(),
            ));
        }

        let info = vk::ShaderModuleCreateInfo::default().code(desc.spirv);
        // SAFETY: `desc.spirv` is a `&[u32]`, so it is word-aligned and its
        // length is a whole number of words — the two things
        // `vkCreateShaderModule` requires of `pCode`/`codeSize`. The magic
        // number and instruction stream were checked above.
        let raw = unsafe { self.inner().raw.create_shader_module(&info, None) }
            .map_err(|error| conv::hal_error("vkCreateShaderModule", error))?;
        self.inner().set_object_name(raw, desc.label);

        Ok(self.inner().stamp(
            self.inner()
                .state()
                .shader_modules
                .insert(ShaderModuleEntry {
                    owner: self.inner().id,
                    raw,
                    words: desc.spirv.to_vec(),
                }),
        ))
    }

    pub(crate) fn create_pipeline_layout_impl(
        &self,
        desc: &PipelineLayoutDesc<'_>,
    ) -> Result<PipelineLayoutHandle, HalError> {
        let inner = Arc::clone(self.inner());
        let caps = inner.caps;
        let mut state = inner.state();

        if desc.bind_group_layouts.len() > caps.limits.max_bind_groups as usize {
            return Err(HalError::InvalidDescriptor(format!(
                "{} bind groups exceeds max_bind_groups {}",
                desc.bind_group_layouts.len(),
                caps.limits.max_bind_groups
            )));
        }
        let mut set_layouts = Vec::with_capacity(desc.bind_group_layouts.len());
        let mut storage_strides = Vec::new();
        for (set, handle) in (0_u32..).zip(desc.bind_group_layouts) {
            let entry = lookup(
                &state.bind_group_layouts,
                "bind group layout",
                *handle,
                &inner,
            )?;
            set_layouts.push(entry.raw);
            storage_strides.extend(
                entry
                    .entries
                    .iter()
                    .filter_map(|binding| match binding.kind {
                        BindingKind::StorageBuffer { stride, .. } => Some(spirv::StorageBuffer {
                            set,
                            binding: binding.binding,
                            stride,
                        }),
                        _ => None,
                    }),
            );
        }

        let mut ranges = Vec::new();
        let (push_constant_stages, push_constant_size) = match desc.push_constants {
            Some(range) => {
                if !caps.features.contains(Features::PUSH_CONSTANTS) {
                    // Loudly at layout creation, never by dropping the writes
                    // later — the seam calls this out as the Tier B trap it
                    // exists to make visible.
                    return Err(HalError::Unsupported {
                        backend: crcbl_hal::BackendKind::Vulkan,
                        what: "push constants on a device without PUSH_CONSTANTS",
                    });
                }
                let end = range.offset.saturating_add(range.size);
                if end > caps.limits.max_push_constant_size {
                    return Err(HalError::InvalidDescriptor(format!(
                        "push constant range ends at {end} but max_push_constant_size is {}",
                        caps.limits.max_push_constant_size
                    )));
                }
                if range.size == 0 || range.size % 4 != 0 || range.offset % 4 != 0 {
                    return Err(HalError::InvalidDescriptor(format!(
                        "push constant range {}..{end} must be a non-empty multiple of 4 bytes \
                         at a 4-byte offset",
                        range.offset
                    )));
                }
                range
                    .stages
                    .check_supported(caps.features, crcbl_hal::BackendKind::Vulkan)?;
                let stages = conv::shader_stages(range.stages);
                if stages.is_empty() {
                    return Err(HalError::InvalidDescriptor(
                        "a push constant range must name at least one stage".to_string(),
                    ));
                }
                ranges.push(vk::PushConstantRange {
                    stage_flags: stages,
                    offset: range.offset,
                    size: range.size,
                });
                (stages, range.size)
            }
            None => (vk::ShaderStageFlags::empty(), 0),
        };

        let info = vk::PipelineLayoutCreateInfo::default()
            .set_layouts(&set_layouts)
            .push_constant_ranges(&ranges);
        // SAFETY: `info` borrows two locals that outlive the call, and every
        // set layout was resolved against this device's table above.
        let raw = unsafe { inner.raw.create_pipeline_layout(&info, None) }
            .map_err(|error| conv::hal_error("vkCreatePipelineLayout", error))?;
        inner.set_object_name(raw, desc.label);

        Ok(
            inner.stamp(state.pipeline_layouts.insert(PipelineLayoutEntry {
                owner: inner.id,
                raw,
                push_constant_stages,
                push_constant_size,
                storage_strides,
            })),
        )
    }

    pub(crate) fn create_compute_pipeline_impl(
        &self,
        desc: &ComputePipelineDesc<'_>,
    ) -> Result<ComputePipelineHandle, HalError> {
        let inner = Arc::clone(self.inner());
        let state = inner.state();

        let layout = lookup(
            &state.pipeline_layouts,
            "pipeline layout",
            desc.layout,
            &inner,
        )?;
        let layout_raw = layout.raw;
        let strides = layout.storage_strides.clone();

        let (name, module) = entry_name(
            &state,
            &inner,
            desc.compute,
            ShaderStages::COMPUTE,
            &strides,
        )?;

        // The seam's workgroup size exists for Metal, which takes it at the
        // dispatch call and has no declaration to compare it with. This backend
        // is compiling the module that declares one, so it is where a
        // disagreement can be caught at all. Both halves: a size no device could
        // launch, and a size that is not the one the module asks for.
        desc.check_workgroup_size(&inner.caps.limits)?;
        let entry = lookup(
            &state.shader_modules,
            "shader module",
            desc.compute.module,
            &inner,
        )?;
        spirv::require_workgroup_size(&entry.words, desc.compute.entry_point, desc.workgroup_size)
            .map_err(HalError::ShaderCompilation)?;
        let pin = CompilePin::new(&inner, state, vec![layout_raw.as_raw(), module.as_raw()]);

        let stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(module)
            .name(&name);
        let mut info = vk::ComputePipelineCreateInfo::default()
            .stage(stage)
            .layout(layout_raw);
        if inner.shader_stats_ext.is_some() {
            info = info.flags(vk::PipelineCreateFlags::CAPTURE_STATISTICS_KHR);
        }

        compile_window();
        // SAFETY: as `create_rendering_pipeline`.
        let created = unsafe {
            inner
                .raw
                .create_compute_pipelines(vk::PipelineCache::null(), &[info], None)
        };
        // On the error path below, `pin` drops on return and releases its hold.
        let raw = match created {
            Ok(pipelines) => pipelines[0],
            Err((pipelines, error)) => {
                for pipeline in pipelines {
                    if pipeline != vk::Pipeline::null() {
                        // SAFETY: as above.
                        unsafe { inner.raw.destroy_pipeline(pipeline, None) };
                    }
                }
                return Err(HalError::PipelineCreation(format!(
                    "vkCreateComputePipelines: {error:?}"
                )));
            }
        };
        inner.set_object_name(raw, desc.label);
        if let Some(ext) = &inner.shader_stats_ext {
            crate::shader_stats::log(ext, raw, desc.label);
        }

        let handle = pin.release().pipelines.insert(PipelineEntry {
            owner: inner.id,
            raw,
        });
        Ok(inner.stamp(handle))
    }

    pub(crate) fn create_sampler_impl(
        &self,
        desc: &SamplerDesc<'_>,
    ) -> Result<SamplerHandle, HalError> {
        let caps = self.inner().caps;
        // Both rules this used to spell out inline are now the seam's, with the
        // messages that were here — this backend was the one enforcing both, so
        // they had to stay exact. The floor also gained the NaN case the `<`
        // here let through: `NAN < 1.0` is `false`, as is `NAN > max`, so a NaN
        // anisotropy passed both of these and reached `max_anisotropy` below.
        desc.check_anisotropy_floor()?;
        let anisotropy_enabled = desc.anisotropy > 1.0;
        // **Before the ceiling, and the order is the contract.** A device
        // without the feature reports a ceiling of 1.0 — honestly, since 1.0 is
        // the only value it accepts — so every anisotropic request is also over
        // that ceiling, and checking the ceiling first would answer
        // `InvalidDescriptor`: "your descriptor is wrong", which sends a caller
        // looking for a number to correct. What is actually wrong is that this
        // device cannot do it at all, and the seam spells that `Unsupported` —
        // the variant a caller matches on to pick a fallback path.
        //
        // Asked in this order, the ceiling check below only ever sees a device
        // that *has* the feature, which is exactly when a number above its
        // ceiling is a bad descriptor and nothing more.
        if anisotropy_enabled && !caps.features.contains(Features::SAMPLER_ANISOTROPY) {
            return Err(HalError::Unsupported {
                backend: crcbl_hal::BackendKind::Vulkan,
                what: "anisotropic sampling on a device without SAMPLER_ANISOTROPY",
            });
        }
        desc.check_anisotropy_ceiling(&caps.limits)?;

        let info = vk::SamplerCreateInfo::default()
            .mag_filter(conv::filter(desc.mag_filter))
            .min_filter(conv::filter(desc.min_filter))
            .mipmap_mode(conv::mipmap_mode(desc.mip_filter))
            .address_mode_u(conv::address_mode(desc.address_mode[0]))
            .address_mode_v(conv::address_mode(desc.address_mode[1]))
            .address_mode_w(conv::address_mode(desc.address_mode[2]))
            .min_lod(desc.lod_min)
            // `f32::MAX` is the seam's "no ceiling"; Vulkan spells that
            // `VK_LOD_CLAMP_NONE`, which is the same value, but going through
            // the constant is what makes the intent survive a reader.
            .max_lod(if desc.lod_max >= vk::LOD_CLAMP_NONE {
                vk::LOD_CLAMP_NONE
            } else {
                desc.lod_max
            })
            .anisotropy_enable(anisotropy_enabled)
            .max_anisotropy(desc.anisotropy)
            .compare_enable(desc.compare.is_some())
            .compare_op(desc.compare.map_or(vk::CompareOp::NEVER, conv::compare_op))
            // Transparent black, which is what the seam's `ClampToBorder`
            // promises and what a shadow atlas needs; opaque black would put a
            // black frame around every clamped sample.
            .border_color(vk::BorderColor::FLOAT_TRANSPARENT_BLACK);

        // SAFETY: `info` is fully populated with no chained structs.
        let raw = unsafe { self.inner().raw.create_sampler(&info, None) }
            .map_err(|error| conv::hal_error("vkCreateSampler", error))?;
        self.inner().set_object_name(raw, desc.label);

        Ok(self
            .inner()
            .stamp(self.inner().state().samplers.insert(SamplerEntry {
                owner: self.inner().id,
                raw,
            })))
    }
}

// --- helpers ---------------------------------------------------------------

/// The modules and the layout one pipeline compile reads, held out of the
/// deletion queue's reach while the driver runs without the state lock.
///
/// [`new`](Self::new) consumes the state guard: it pins under the lock and then
/// releases it, so no `destroy_*` can slip in between resolving a handle and
/// pinning it, and no pin can exist while its creator still holds the guard —
/// which is what lets [`Drop`] take the lock without deadlocking, on an unwind
/// included. [`release`](Self::release) unpins and hands back the guard in one
/// acquisition, for the insert; dropping a pin instead (the error paths)
/// unpins on its own, so a compile can never leave an object pinned.
struct CompilePin<'a> {
    inner: &'a DeviceInner,
    raws: Vec<u64>,
}

impl<'a> CompilePin<'a> {
    /// Pins `raws` and releases the lock `state` holds.
    fn new(inner: &'a DeviceInner, mut state: MutexGuard<'_, DeviceState>, raws: Vec<u64>) -> Self {
        state.compile_pins.pin(&raws);
        drop(state);
        Self { inner, raws }
    }

    /// Retakes the lock, releases the hold, and returns the guard.
    fn release(mut self) -> MutexGuard<'a, DeviceState> {
        let mut state = self.inner.state();
        state.compile_pins.unpin(&core::mem::take(&mut self.raws));
        // `self` drops here holding nothing, which `Drop` skips without
        // touching the lock this function is returning.
        state
    }
}

impl Drop for CompilePin<'_> {
    fn drop(&mut self) {
        if !self.raws.is_empty() {
            self.inner.state().compile_pins.unpin(&self.raws);
        }
    }
}

#[cfg(feature = "vk-e2e")]
thread_local! {
    static DURING_NEXT_COMPILE: core::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { core::cell::Cell::new(None) };
}

/// Runs `hook` inside the next pipeline compile this thread makes, at the
/// point where the state lock has been released and the compile's modules
/// and layout are pinned — immediately before the driver call.
///
/// A test hook, for `tests/vk_e2e`: it is what lets the suite show that
/// another thread's device calls run during a compile, and that a module
/// destroyed then survives until the driver has returned, without timing
/// anything. Built only with the `vk-e2e` feature, and inert unless armed.
///
/// The hook stays armed until a compile runs it or the returned guard drops,
/// so a create call that fails before reaching the driver cannot leave it to
/// fire inside some later test on the same thread.
#[cfg(feature = "vk-e2e")]
#[must_use = "dropping the guard disarms the hook"]
pub fn during_next_pipeline_compile(hook: impl FnOnce() + 'static) -> CompileHookGuard {
    DURING_NEXT_COMPILE.set(Some(Box::new(hook)));
    CompileHookGuard(core::marker::PhantomData)
}

/// Disarms [`during_next_pipeline_compile`]'s hook on drop, if no compile has
/// run it. Tied to the arming thread, whose thread-local it clears.
#[cfg(feature = "vk-e2e")]
#[derive(Debug)]
pub struct CompileHookGuard(core::marker::PhantomData<*const ()>);

#[cfg(feature = "vk-e2e")]
impl Drop for CompileHookGuard {
    fn drop(&mut self) {
        drop(DURING_NEXT_COMPILE.take());
    }
}

/// The unlocked, pinned window before the driver call: where the hook
/// `during_next_pipeline_compile` armed runs, and nothing otherwise.
fn compile_window() {
    #[cfg(feature = "vk-e2e")]
    if let Some(hook) = DURING_NEXT_COMPILE.take() {
        hook();
    }
}

/// Resolves a stage's entry point, checking it exists in the module first.
///
/// Returns the `VkShaderModule` alongside the name because every caller needs
/// both, and looking the same handle up twice was the shape that produced it.
fn entry_name(
    state: &DeviceState,
    inner: &DeviceInner,
    entry: ShaderEntry<'_>,
    stage: ShaderStages,
    strides: &[spirv::StorageBuffer],
) -> Result<(std::ffi::CString, vk::ShaderModule), HalError> {
    let module = lookup(&state.shader_modules, "shader module", entry.module, inner)?;
    spirv::require_entry_point(&module.words, entry.entry_point, stage)
        .map_err(HalError::ShaderCompilation)?;
    // The declared storage-buffer strides, held to this module the way
    // `require_workgroup_size` holds a declared workgroup size: D3D12 builds
    // its structured views from the number, and this backend is compiling the
    // module that says what it should be.
    spirv::require_storage_strides(&module.words, strides).map_err(|reason| {
        HalError::ShaderCompilation(format!("{:?} for {stage:?}: {reason}", entry.entry_point))
    })?;
    let name = std::ffi::CString::new(entry.entry_point).map_err(|_| {
        HalError::ShaderCompilation(format!(
            "entry point {:?} contains a NUL byte",
            entry.entry_point
        ))
    })?;
    Ok((name, module.raw))
}

#[cfg(test)]
mod tests {
    use super::bindings::check_resource_kind;
    use super::*;
    use crcbl_hal::{
        BindGroupEntry,
        BindingResource,
        ImageViewType,
        SampleType,
    };

    // The layout rules themselves are tested where they now live —
    // `BindGroupLayoutDesc::check_entries` in `crcbl-hal`. That this backend
    // *calls* it is what `vk_e2e::pipeline`'s bindless probe asserts, on a real
    // device, because that is the only place the two can be told apart.

    /// The inference documented on [`variable_count_from_entries`], pinned so
    /// the gap it works around stays visible.
    #[test]
    fn the_variable_count_is_inferred_from_the_highest_slot_written() {
        let mut pool: crcbl_core::Pool<u8> = crcbl_core::Pool::new();
        let buffer: crcbl_hal::BufferHandle = pool.insert(0).cast();
        let at = |binding, array_index| BindGroupEntry {
            binding,
            array_index,
            resource: BindingResource::whole_buffer(buffer),
        };

        assert_eq!(
            variable_count_from_entries(1, &[at(1, 0), at(1, 3), at(1, 1)]),
            4,
            "one past the highest index written"
        );
        // Entries for another binding must not inflate it.
        assert_eq!(variable_count_from_entries(1, &[at(0, 99), at(1, 0)]), 1);
        // Nothing written is still a legal, allocatable set.
        assert_eq!(variable_count_from_entries(1, &[]), 1);
    }

    /// A resource of the wrong shape must be named at the seam's own binding
    /// number, not left to a validation message about descriptor types.
    #[test]
    fn a_mismatched_resource_names_the_binding_it_could_not_fill() {
        let mut pool: crcbl_core::Pool<u8> = crcbl_core::Pool::new();
        let buffer: crcbl_hal::BufferHandle = pool.insert(0).cast();
        let sampler: SamplerHandle = pool.insert(0).cast();

        check_resource_kind(
            BindingKind::StorageBuffer {
                read_only: true,
                dynamic: false,
                stride: 4,
            },
            &BindingResource::whole_buffer(buffer),
            7,
        )
        .expect("a buffer fills a buffer binding");

        let error = check_resource_kind(
            BindingKind::SampledImage {
                view_type: ImageViewType::D2,
                sample_type: SampleType::Float,
            },
            &BindingResource::whole_buffer(buffer),
            7,
        )
        .expect_err("a buffer cannot fill an image binding");
        assert!(error.to_string().contains('7'), "{error}");

        check_resource_kind(
            BindingKind::Sampler { comparison: false },
            &BindingResource::Sampler(sampler),
            0,
        )
        .expect("a sampler fills a sampler binding");
        assert!(
            check_resource_kind(
                BindingKind::SampledImage {
                    view_type: ImageViewType::D2,
                    sample_type: SampleType::Float,
                },
                &BindingResource::Sampler(sampler),
                0
            )
            .is_err(),
            "separate samplers: a sampler is not an image"
        );
    }
}
