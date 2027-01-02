//! Opening a device: its features and extensions, its queues and tables.

use core::sync::atomic::AtomicU64;
use std::sync::{
    Arc,
    Mutex,
    Once,
};

use ash::{
    ext,
    khr,
    vk,
};
use crcbl_hal::{
    DeviceCaps,
    DeviceDesc,
    Features,
    HalError,
};

use crate::adapter::AdapterRecord;
use crate::handle::owner_tag;
use crate::instance::{
    InstanceInner,
    next_owner_id,
};
use crate::{
    conv,
    present_timing,
};

use super::{
    DeviceInner,
    DeviceState,
    QueueSlot,
    VkDevice,
};

impl VkDevice {
    pub(crate) fn open(
        instance: Arc<InstanceInner>,
        record: &AdapterRecord,
        desc: &DeviceDesc<'_>,
        present_surface: Option<vk::SurfaceKHR>,
    ) -> Result<Self, HalError> {
        let graphics_family = preflight(&instance, record, desc, present_surface)?;

        // Only features the adapter actually has, intersected with what the
        // caller asked for, plus what those cannot be enabled without; see
        // `DeviceDesc::granted`. Enabling a feature a device lacks fails
        // `vkCreateDevice`; enabling one nobody asked for is a cost with no
        // caller.
        let granted = desc.granted(record.caps.features);

        let priorities = [1.0_f32];
        let queue_infos: Vec<vk::DeviceQueueCreateInfo<'_>> = record
            .families
            .distinct()
            .into_iter()
            .map(|family| {
                vk::DeviceQueueCreateInfo::default()
                    .queue_family_index(family)
                    .queue_priorities(&priorities)
            })
            .collect();

        let core_features = vk::PhysicalDeviceFeatures::default()
            .multi_draw_indirect(granted.contains(Features::MULTI_DRAW_INDIRECT))
            .draw_indirect_first_instance(granted.contains(Features::INDIRECT_FIRST_INSTANCE))
            .pipeline_statistics_query(granted.contains(Features::PIPELINE_STATISTICS_QUERY))
            // No `occlusionQueryPrecise` here, and it is not an omission:
            // that feature gates `VK_QUERY_CONTROL_PRECISE_BIT`, which nothing
            // in this backend passes because `crcbl_hal::CommandEncoder` has no
            // begin/end-query verb to pass it from. Enabling it would be the
            // cost with no caller the comment above rules out, and asking for
            // it on a device that lacks it fails `vkCreateDevice` outright.
            // Occlusion queries themselves need no feature at all — they are
            // core Vulkan, which is what `adapter::features_of` reports.
            .depth_clamp(granted.contains(Features::DEPTH_CLAMP))
            .depth_bias_clamp(granted.contains(Features::DEPTH_BIAS_CLAMP))
            .fill_mode_non_solid(granted.contains(Features::POLYGON_MODE_LINE))
            .texture_compression_bc(granted.contains(Features::TEXTURE_COMPRESSION_BC))
            .sampler_anisotropy(granted.contains(Features::SAMPLER_ANISOTROPY));

        let bindless = granted.contains(Features::DESCRIPTOR_INDEXING);
        let mut vulkan_1_2 = vk::PhysicalDeviceVulkan12Features::default()
            .descriptor_indexing(bindless)
            .runtime_descriptor_array(bindless)
            .descriptor_binding_partially_bound(bindless)
            .descriptor_binding_sampled_image_update_after_bind(bindless)
            .descriptor_binding_storage_buffer_update_after_bind(bindless)
            .descriptor_binding_variable_descriptor_count(bindless)
            .shader_sampled_image_array_non_uniform_indexing(bindless)
            .shader_storage_buffer_array_non_uniform_indexing(bindless)
            .buffer_device_address(granted.contains(Features::BUFFER_DEVICE_ADDRESS))
            .draw_indirect_count(granted.contains(Features::DRAW_INDIRECT_COUNT))
            // Not optional: the seam's whole sync model is timeline semaphores,
            // and the device floor already requires Vulkan 1.3.
            .timeline_semaphore(true);
        // Not optional, and not a seam `Feature`: `SV_VertexID` in Slang lowers
        // to `gl_VertexIndex - gl_BaseVertex`, which declares the SPIR-V
        // `DrawParameters` capability, and **every** vertex-pulling shader this
        // engine has uses it. It is Vulkan 1.1 core-optional and present on
        // radv, lavapipe and every desktop driver, so it joins `dynamicRendering`
        // and friends in this backend's floor rather than becoming a capability
        // the renderer would have to branch on. `AdapterRecord::core_1_3` is
        // where the floor is checked; this feature is checked by
        // `vkCreateDevice` failing, which is loud enough for something no
        // supported driver lacks.
        let mut vulkan_1_1 =
            vk::PhysicalDeviceVulkan11Features::default().shader_draw_parameters(true);
        let mut vulkan_1_3 = vk::PhysicalDeviceVulkan13Features::default()
            .dynamic_rendering(true)
            .synchronization2(true)
            .maintenance4(true);

        // `granted` already carries the probe's answer: `adapter::describe`
        // sets `PRESENT_FEEDBACK` only when `vkEnumerateDeviceExtensionProperties`
        // listed **both** extensions and `vkGetPhysicalDeviceFeatures2` returned
        // both feature bits, and `granted` is that intersected with what this
        // caller asked for. Requesting an absent extension fails
        // `vkCreateDevice` outright, so this pair must never be asked for on a
        // guess.
        let present_feedback = granted.contains(Features::PRESENT_FEEDBACK);
        // The same argument, for the four-extension chain `VK_EXT_present_timing`
        // sits at the end of: `adapter::describe` sets `PRESENT_TIMING` only
        // when every member of that chain was listed *and* both feature bits
        // came back true, so this is never a guess either. `VK_KHR_swapchain`
        // is already unconditional below and
        // `VK_KHR_get_surface_capabilities2` is an instance extension the
        // instance enabled, which leaves these two to add here.
        let present_timing = granted.contains(Features::PRESENT_TIMING);
        // The same argument once more for the mesh-shading and ray-tracing
        // extensions: `adapter::describe` reports each of these only when the
        // extension was listed *and* its feature bit came back true, so asking
        // is never a guess — and asking only when the caller wanted the
        // capability is what keeps device creation identical for everyone else.
        // One extension carries both mesh stages, so `MESH_SHADER` alone
        // decides it; `DeviceDesc::granted` has already put that flag
        // beside a lone `TASK_SHADER`.
        let mesh_shader = granted.contains(Features::MESH_SHADER);
        // Asked for only where a statistics pool could use it.
        let mesh_queries = mesh_shader
            && record.mesh_shader_queries
            && granted.contains(Features::PIPELINE_STATISTICS_QUERY);
        // `VK_KHR_acceleration_structure` depends on
        // `VK_KHR_deferred_host_operations`, which is not a seam capability at
        // all — it is the end of a chain, exactly like present timing's
        // `VK_KHR_calibrated_timestamps` above, and an extension chain is not
        // partially satisfiable.
        let acceleration_structure = granted.contains(Features::ACCELERATION_STRUCTURE);
        let ray_query = granted.contains(Features::RAY_QUERY);
        let ray_tracing_pipeline = granted.contains(Features::RAY_TRACING_PIPELINE);
        let (device_extensions, shader_stats) = device_extensions(&instance, record, granted);
        // The extension names alone enable nothing: chaining a `VkPresentIdKHR`
        // onto a present without `presentId` granted here is a validation
        // error, and `vkWaitForPresentKHR` without `presentWait` is undefined.
        let mut present_id_features =
            vk::PhysicalDevicePresentIdFeaturesKHR::default().present_id(true);
        let mut present_wait_features =
            vk::PhysicalDevicePresentWaitFeaturesKHR::default().present_wait(true);
        // As above, and with the dependency's `presentId2` asked for alongside
        // the extension's own `presentTiming`: enabling `VK_KHR_present_id2`
        // without granting its feature would leave the chain half-satisfied.
        let mut present_timing_features =
            present_timing::PhysicalDevicePresentTimingFeaturesEXT::enabling_timing();
        let mut present_id2_features =
            present_timing::PhysicalDevicePresentId2FeaturesKHR::enabling_present_id2();
        // And the same for these: the extension name admits the stage, the
        // feature bit is what turns it on. The task stage is asked for
        // separately because the seam reports it separately — a caller wanting
        // only the mesh stage gets only the mesh stage.
        let mut mesh_shader_features = vk::PhysicalDeviceMeshShaderFeaturesEXT::default()
            .mesh_shader(true)
            .task_shader(granted.contains(Features::TASK_SHADER))
            .mesh_shader_queries(mesh_queries);
        let mut acceleration_features =
            vk::PhysicalDeviceAccelerationStructureFeaturesKHR::default()
                .acceleration_structure(true);
        let mut ray_query_features =
            vk::PhysicalDeviceRayQueryFeaturesKHR::default().ray_query(true);
        let mut ray_pipeline_features =
            vk::PhysicalDeviceRayTracingPipelineFeaturesKHR::default().ray_tracing_pipeline(true);
        let mut create_info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queue_infos)
            .enabled_features(&core_features)
            .enabled_extension_names(&device_extensions)
            .push_next(&mut vulkan_1_1)
            .push_next(&mut vulkan_1_2)
            .push_next(&mut vulkan_1_3);
        if present_feedback {
            create_info = create_info
                .push_next(&mut present_id_features)
                .push_next(&mut present_wait_features);
        }
        if present_timing {
            create_info = create_info
                .push_next(&mut present_timing_features)
                .push_next(&mut present_id2_features);
        }
        if mesh_shader {
            create_info = create_info.push_next(&mut mesh_shader_features);
        }
        if acceleration_structure {
            create_info = create_info.push_next(&mut acceleration_features);
        }
        if ray_query {
            create_info = create_info.push_next(&mut ray_query_features);
        }
        if ray_tracing_pipeline {
            create_info = create_info.push_next(&mut ray_pipeline_features);
        }
        let mut executable_features =
            vk::PhysicalDevicePipelineExecutablePropertiesFeaturesKHR::default()
                .pipeline_executable_info(true);
        if shader_stats {
            create_info = create_info.push_next(&mut executable_features);
        }

        // SAFETY: `record.physical` came from `instance`; every pointer in
        // `create_info` borrows a local that outlives the call; the requested
        // features were checked against the adapter above.
        let raw = unsafe {
            instance
                .raw
                .create_device(record.physical, &create_info, None)
        }
        .map_err(|error| conv::hal_error("vkCreateDevice", error))?;

        let loaders = ExtensionLoaders::load(
            &instance,
            &raw,
            granted,
            shader_stats,
            #[cfg(target_os = "windows")]
            record.win32_interop,
        );
        let queues = open_queues(&raw, record, graphics_family, granted);
        let retire_timeline = create_retire_timeline(&raw)?;

        // SAFETY: `record.physical` came from `instance`.
        let memory_properties = unsafe {
            instance
                .raw
                .get_physical_device_memory_properties(record.physical)
        };

        let id = next_owner_id();
        let inner = Arc::new(DeviceInner {
            instance,
            raw,
            physical: record.physical,
            swapchain_ext: loaders.swapchain,
            present_wait_ext: loaders.present_wait,
            present_timing_ext: loaders.present_timing,
            mesh_shader_ext: loaders.mesh_shader,
            #[cfg(target_os = "windows")]
            win32_interop: loaders.win32_interop,
            shader_stats_ext: loaders.shader_stats,
            mesh_queries,
            first_display_timing: Once::new(),
            first_present_wait: Once::new(),
            first_validation_provocation: Once::new(),
            debug_ext: loaders.debug,
            caps: DeviceCaps {
                features: granted,
                // The adapter's limits, narrowed to what this device was
                // granted. Not the adapter's verbatim: those were gated on what
                // the adapter *supports*, so a caller that declined a feature
                // read a number here that the device it came from would then
                // refuse — `max_sampler_anisotropy` reported 16 on a device
                // whose `create_sampler` answered `Unsupported` above 1.0. See
                // `crate::adapter::gate_limits_on_features`.
                limits: {
                    let mut limits = record.caps.limits;
                    crate::adapter::gate_limits_on_features(&mut limits, granted);
                    limits
                },
            },
            // The adapter's, and zeroed there when the adapter had no
            // timestamps — not re-derived from `granted`, because a caller that
            // declined the optional feature still opened a device whose clock
            // ticks at the rate the adapter reported.
            timestamp_period_ns: record.timestamp_period_ns,
            calibration_ext: loaders.calibration,
            id,
            tag: owner_tag(id),
            memory_properties,
            #[cfg(target_os = "windows")]
            luid: record.info.luid,
            queues,
            state: Mutex::new(DeviceState::default()),
            retire_timeline,
            submissions: AtomicU64::new(0),
        });
        inner.set_object_name(inner.raw.handle(), desc.label);
        inner.set_object_name(retire_timeline, Some("crcbl retire timeline"));
        if present_feedback {
            crcbl_core::log::info!(
                "crcbl-vk: present feedback enabled ({} + {})",
                khr::present_id::NAME.to_string_lossy(),
                khr::present_wait::NAME.to_string_lossy(),
            );
        }
        if inner.present_timing_ext.is_some() {
            crcbl_core::log::info!(
                "crcbl-vk: present timing enabled ({} + {})",
                present_timing::PRESENT_TIMING_NAME.to_string_lossy(),
                present_timing::PRESENT_ID2_NAME.to_string_lossy(),
            );
        }
        crcbl_core::log::info!(
            "crcbl-vk: opened {:?} (geometry {:?}, binding {:?}, lighting {:?}), \
             graphics family {graphics_family}, async compute {:?}, transfer {:?}",
            record.info.name,
            inner.caps.geometry_path(),
            inner.caps.binding_model(),
            inner.caps.lighting_path(),
            record.families.async_compute,
            record.families.transfer,
        );
        Ok(Self { inner })
    }
}

fn preflight(
    instance: &InstanceInner,
    record: &AdapterRecord,
    desc: &DeviceDesc<'_>,
    present_surface: Option<vk::SurfaceKHR>,
) -> Result<u32, HalError> {
    if !record.core_1_3.is_complete() {
        // No fallback paths for missing features in the MVP: a device that
        // lacks them is refused with a clear error (`docs/backends.md`).
        return Err(HalError::Backend(format!(
            "adapter {:?} lacks Vulkan 1.3 {:?}, which crcbl-vk requires",
            record.info.name,
            record.core_1_3.missing()
        )));
    }
    let missing = record.caps.missing(desc.required_features);
    if !missing.is_empty() {
        return Err(HalError::UnsupportedFeatures { missing });
    }
    let Some(graphics_family) = record.families.graphics else {
        return Err(HalError::Backend(format!(
            "adapter {:?} has no graphics+compute queue family",
            record.info.name
        )));
    };

    // Vulkan wants a present-capable family chosen at device-creation time,
    // which is why `DeviceDesc` carries `compatible_surface` at all. A
    // graphics family that cannot present is real (multi-GPU laptops), and
    // finding out at swapchain creation instead would be far too late.
    if let Some(surface) = present_surface.filter(|raw| *raw != vk::SurfaceKHR::null())
        && let Some(surface_ext) = instance.surface_ext.as_ref()
    {
        // SAFETY: `record.physical` and `surface` both come from
        // `instance`, which is live.
        let supported = unsafe {
            surface_ext.get_physical_device_surface_support(
                record.physical,
                graphics_family,
                surface,
            )
        }
        .map_err(|error| conv::hal_error("vkGetPhysicalDeviceSurfaceSupportKHR", error))?;
        if !supported {
            return Err(HalError::Backend(format!(
                "adapter {:?}'s graphics queue family {graphics_family} cannot present \
                 to this surface",
                record.info.name
            )));
        }
    }

    Ok(graphics_family)
}

fn device_extensions(
    instance: &InstanceInner,
    record: &AdapterRecord,
    granted: Features,
) -> (Vec<*const core::ffi::c_char>, bool) {
    let present_feedback = granted.contains(Features::PRESENT_FEEDBACK);
    let present_timing = granted.contains(Features::PRESENT_TIMING);
    // `adapter::describe` reports `GPU_CLOCK` only when the extension is
    // listed and calibrates the device domain, so asking is never a guess.
    let gpu_clock = granted.contains(Features::GPU_CLOCK);
    let mesh_shader = granted.contains(Features::MESH_SHADER);
    let acceleration_structure = granted.contains(Features::ACCELERATION_STRUCTURE);
    let ray_query = granted.contains(Features::RAY_QUERY);
    let ray_tracing_pipeline = granted.contains(Features::RAY_TRACING_PIPELINE);

    // A named local, not a temporary in the chain: the builder stores the
    // pointer, so `&[…]` inline would dangle by the time `vkCreateDevice`
    // reads it.
    let mut device_extensions = vec![khr::swapchain::NAME.as_ptr()];
    if present_feedback {
        device_extensions.push(khr::present_id::NAME.as_ptr());
        device_extensions.push(khr::present_wait::NAME.as_ptr());
    }
    // Once, whichever of the two wanted it: present timing depends on it,
    // and the GPU clock is read through it.
    if present_timing || gpu_clock {
        device_extensions.push(khr::calibrated_timestamps::NAME.as_ptr());
    }
    if present_timing {
        device_extensions.push(present_timing::PRESENT_ID2_NAME.as_ptr());
        device_extensions.push(present_timing::PRESENT_TIMING_NAME.as_ptr());
    }
    if mesh_shader {
        device_extensions.push(ext::mesh_shader::NAME.as_ptr());
    }
    if acceleration_structure {
        device_extensions.push(khr::deferred_host_operations::NAME.as_ptr());
        device_extensions.push(khr::acceleration_structure::NAME.as_ptr());
    }
    if ray_query {
        device_extensions.push(khr::ray_query::NAME.as_ptr());
    }
    if ray_tracing_pipeline {
        device_extensions.push(khr::ray_tracing_pipeline::NAME.as_ptr());
    }
    // Not a seam feature: a profiling aid asked for by environment, and only
    // enabled where the driver lists it, so an ordinary device is created as
    // it always was.
    let shader_stats = crate::shader_stats::wanted()
        && crate::shader_stats::supported(&instance.raw, record.physical);
    if shader_stats {
        device_extensions.push(khr::pipeline_executable_properties::NAME.as_ptr());
    }
    // Enabled wherever the driver lists them, not only for a transparent
    // window: the device is created before any swapchain says what it
    // presents to. Only Windows drivers list them.
    #[cfg(target_os = "windows")]
    if record.win32_interop {
        device_extensions.extend(crate::win32_interop::EXTENSIONS.map(core::ffi::CStr::as_ptr));
    }

    (device_extensions, shader_stats)
}

struct ExtensionLoaders {
    swapchain: khr::swapchain::Device,
    present_wait: Option<khr::present_wait::Device>,
    present_timing: Option<present_timing::Device>,
    mesh_shader: Option<ext::mesh_shader::Device>,
    #[cfg(target_os = "windows")]
    win32_interop: Option<crate::win32_interop::Win32Interop>,
    shader_stats: Option<khr::pipeline_executable_properties::Device>,
    calibration: Option<khr::calibrated_timestamps::Device>,
    debug: Option<ext::debug_utils::Device>,
}

impl ExtensionLoaders {
    fn load(
        instance: &InstanceInner,
        raw: &ash::Device,
        granted: Features,
        shader_stats: bool,
        #[cfg(target_os = "windows")] win32_interop: bool,
    ) -> Self {
        let present_feedback = granted.contains(Features::PRESENT_FEEDBACK);
        let present_timing = granted.contains(Features::PRESENT_TIMING);
        let gpu_clock = granted.contains(Features::GPU_CLOCK);
        let mesh_shader = granted.contains(Features::MESH_SHADER);

        let swapchain = khr::swapchain::Device::new(&instance.raw, raw);
        // `Some` is the whole record that the capability is live: every present
        // and every wait branches on it rather than re-reading `caps`.
        let present_wait =
            present_feedback.then(|| khr::present_wait::Device::new(&instance.raw, raw));
        // Flattened, unlike the tables above: `ash` generates its own
        // infallibly, but this one is resolved by hand through
        // `vkGetDeviceProcAddr` and a null answer is possible in principle. It
        // degrades to the same `DisplayTiming::Unknown` a device without the
        // extension gives, rather than to a call through a null pointer.
        let present_timing = present_timing
            .then(|| present_timing::Device::load(&instance.raw, raw))
            .flatten();
        // Same idiom as `present_wait_ext`: `Some` *is* the record that the
        // extension is live, and every mesh dispatch branches on it rather than
        // re-reading `caps`.
        let mesh_shader = mesh_shader.then(|| ext::mesh_shader::Device::new(&instance.raw, raw));
        #[cfg(target_os = "windows")]
        let win32_interop =
            win32_interop.then(|| crate::win32_interop::Win32Interop::load(&instance.raw, raw));
        let shader_stats = shader_stats
            .then(|| khr::pipeline_executable_properties::Device::new(&instance.raw, raw));
        // Same idiom again: `Some` is the record that `gpu_clock` can read.
        let calibration =
            gpu_clock.then(|| khr::calibrated_timestamps::Device::new(&instance.raw, raw));
        let debug = instance
            .debug_ext
            .as_ref()
            .map(|_| ext::debug_utils::Device::new(&instance.raw, raw));

        Self {
            swapchain,
            present_wait,
            present_timing,
            mesh_shader,
            #[cfg(target_os = "windows")]
            win32_interop,
            shader_stats,
            calibration,
            debug,
        }
    }
}

fn open_queues(
    raw: &ash::Device,
    record: &AdapterRecord,
    graphics_family: u32,
    granted: Features,
) -> [Option<QueueSlot>; 3] {
    let queue_of = |family: Option<u32>| {
        family.map(|family| QueueSlot {
            family,
            // SAFETY: `family` was named in `queue_infos` above with one
            // queue, so index 0 exists.
            raw: unsafe { raw.get_device_queue(family, 0) },
        })
    };
    [
        queue_of(Some(graphics_family)),
        queue_of(
            record
                .families
                .async_compute
                .filter(|_| granted.contains(Features::ASYNC_COMPUTE_QUEUE)),
        ),
        queue_of(
            record
                .families
                .transfer
                .filter(|_| granted.contains(Features::TRANSFER_QUEUE)),
        ),
    ]
}

fn create_retire_timeline(raw: &ash::Device) -> Result<vk::Semaphore, HalError> {
    let mut timeline_info =
        vk::SemaphoreTypeCreateInfo::default().semaphore_type(vk::SemaphoreType::TIMELINE);
    let semaphore_info = vk::SemaphoreCreateInfo::default().push_next(&mut timeline_info);
    // SAFETY: `raw` is a live device with `timelineSemaphore` enabled.
    unsafe { raw.create_semaphore(&semaphore_info, None) }
        .map_err(|error| conv::hal_error("vkCreateSemaphore (retire timeline)", error))
}
