//! Dropping a device, in order.

use ash::vk;
use crcbl_hal::Format;

use super::reclaim::destroy_trash;
use super::{DeviceInner, Trash};

impl Drop for DeviceInner {
    fn drop(&mut self) {
        // Nothing may be destroyed while the device might still be using it,
        // and at this point nobody is left to have waited.
        // SAFETY: `raw` is a live device.
        let _ = unsafe { self.raw.device_wait_idle() };

        let mut state = self.state();
        // Anything the caller never destroyed is a leak worth naming, but it
        // still has to be freed — the driver's own validation reports it
        // otherwise, drowning the real signal.
        //
        // **Named by kind, because a bare count is not actionable.** This said
        // only "N object(s)" until 2026-08-19, which tells a reader that
        // something leaked and nothing about where to look; the suites that
        // trip it have hundreds of creations between them. The kind is the one
        // piece of information that narrows it, and it is free here.
        let kinds = [
            ("buffer", state.buffers.len()),
            ("image", state.images.len()),
            ("image view", state.views.len()),
            ("semaphore", state.semaphores.len()),
            ("query set", state.query_sets.len()),
            ("command buffer", state.command_buffers.len()),
            ("swapchain", state.swapchains.len()),
            ("shader module", state.shader_modules.len()),
            ("bind group layout", state.bind_group_layouts.len()),
            ("bind group", state.bind_groups.len()),
            ("pipeline layout", state.pipeline_layouts.len()),
            ("pipeline", state.pipelines.len()),
            ("sampler", state.samplers.len()),
        ];
        let live: usize = kinds.iter().map(|(_, count)| count).sum();
        if live > 0 {
            let named = kinds
                .iter()
                .filter(|(_, count)| *count > 0)
                .map(|(kind, count)| format!("{count} {kind}"))
                .collect::<Vec<_>>()
                .join(", ");
            // Images and views carry a format and an ownership flag already, so
            // saying which costs nothing and is usually the whole diagnosis: a
            // depth format is a shadow or a prepass target, and a
            // swapchain-owned one is the ring rather than anything a caller
            // made. Only these two kinds get it because only these two have
            // anything to say — a leaked pipeline layout is just a leaked
            // pipeline layout.
            let mut shapes: Vec<String> = Vec::new();
            for (label, formats) in [
                (
                    "image",
                    state
                        .images
                        .iter()
                        .map(|(_, entry)| (entry.format, entry.swapchain_owned))
                        .collect::<Vec<_>>(),
                ),
                (
                    "image view",
                    state
                        .views
                        .iter()
                        .map(|(_, entry)| (entry.format, entry.swapchain_owned))
                        .collect::<Vec<_>>(),
                ),
            ] {
                let mut seen: Vec<((Format, bool), usize)> = Vec::new();
                for key in formats {
                    match seen.iter_mut().find(|(had, _)| *had == key) {
                        Some((_, count)) => *count += 1,
                        None => seen.push((key, 1)),
                    }
                }
                for ((format, owned), count) in seen {
                    let owner = if owned { ", swapchain-owned" } else { "" };
                    shapes.push(format!("{count} {label} {format:?}{owner}"));
                }
            }
            let shapes = if shapes.is_empty() {
                String::new()
            } else {
                format!("; {}", shapes.join(", "))
            };
            crcbl_core::log::warn!(
                "crcbl-vk: {live} object(s) still alive at device teardown \
                 ({named}{shapes}), and {} still parked in the deletion queue",
                state.trash.pending()
            );
        }

        // **Order matters, and it is views first.** A `VkImageView` must not
        // outlive the `VkImage` it views, nor the `VkSwapchainKHR` that owns
        // that image — and a caller may legitimately have made its own view of
        // a swapchain image (an sRGB reinterpretation, say) and then leaked it.
        // Sweeping views after the swapchains, as this used to, destroys them
        // in exactly the wrong order in precisely the case this teardown exists
        // to clean up.
        //
        // The *parked* views go in the same first pass, for the same reason:
        // the deletion queue is ordered by submission, not by dependency, so a
        // parked `Trash::Image` can precede a parked `Trash::ImageView` of it,
        // and a parked view can name a live image the caller leaked.
        let mut parked: Vec<Trash> = Vec::with_capacity(state.trash.pending());
        state.trash.drain_all(|item| parked.push(item));
        parked.retain(|item| match item {
            Trash::ImageView(view) => {
                // SAFETY: the device is idle, and every parked object was
                // created by this device and is destroyed exactly once.
                unsafe { self.raw.destroy_image_view(*view, None) };
                false
            }
            _ => true,
        });

        for (_, entry) in state.views.iter() {
            if entry.swapchain_owned {
                // Destroyed with its swapchain, below — one owner, one free.
                continue;
            }
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_image_view(entry.raw, None) };
        }
        state.views.clear();

        // Destroyed in place and then cleared, rather than drained by value:
        // `Pool` has no owning iterator, and nothing here needs one.
        for (_, entry) in state.swapchains.iter() {
            // SAFETY: the device is idle, so nothing references any of this,
            // and every object was created by this device.
            unsafe {
                // Views first: one must not outlive what it views.
                for view in &entry.views {
                    self.raw.destroy_image_view(*view, None);
                }
                if entry.raw == vk::SwapchainKHR::null() {
                    for image in &entry.images {
                        self.raw.destroy_image(*image, None);
                    }
                    for block in &entry.memory {
                        self.raw.free_memory(*block, None);
                    }
                } else {
                    self.swapchain_ext.destroy_swapchain(entry.raw, None);
                }
                if let Some(sync) = entry.sync.as_ref() {
                    for semaphore in sync.acquire.iter().chain(&sync.present) {
                        self.raw.destroy_semaphore(*semaphore, None);
                    }
                    for fence in &sync.acquire_fence {
                        self.raw.destroy_fence(*fence, None);
                    }
                }
            }
            self.instance.release_surface(entry.surface_raw);
        }
        state.swapchains.clear();

        for (_, entry) in state.command_buffers.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_command_pool(entry.pool, None) };
        }
        state.command_buffers.clear();
        for kept in state.command_pools.drain() {
            // SAFETY: the device is idle, and a kept pool is owned by nothing
            // else.
            unsafe { self.raw.destroy_command_pool(kept.pool, None) };
        }

        for (_, entry) in state.buffers.iter() {
            // SAFETY: mapped once in `create_buffer`, unmapped once here; the
            // device is idle.
            unsafe {
                if !entry.mapped.is_null() {
                    self.raw.unmap_memory(entry.memory);
                }
                self.raw.destroy_buffer(entry.raw, None);
                self.raw.free_memory(entry.memory, None);
            }
        }
        state.buffers.clear();

        for (_, entry) in state.images.iter() {
            if entry.swapchain_owned {
                continue;
            }
            // SAFETY: the device is idle and this image is ours.
            unsafe {
                self.raw.destroy_image(entry.raw, None);
                if entry.memory != vk::DeviceMemory::null() {
                    self.raw.free_memory(entry.memory, None);
                }
            }
        }
        state.images.clear();

        for (_, entry) in state.semaphores.iter() {
            if entry.swapchain_owned {
                continue;
            }
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_semaphore(entry.raw, None) };
        }
        state.semaphores.clear();

        // **Order matters here too**: a pipeline names its layout and a
        // descriptor set names its set layout, so the dependents go first. The
        // driver does not require it — a `VkPipelineLayout` may be destroyed
        // while pipelines built from it live — but destroying a set's pool
        // before the layout keeps the sweep readable as one direction.
        for (_, entry) in state.pipelines.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_pipeline(entry.raw, None) };
        }
        state.pipelines.clear();

        for (_, entry) in state.bind_groups.iter() {
            // SAFETY: the device is idle. Freeing the pool frees its one set.
            unsafe { self.raw.destroy_descriptor_pool(entry.pool, None) };
        }
        state.bind_groups.clear();

        for (_, entry) in state.pipeline_layouts.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_pipeline_layout(entry.raw, None) };
        }
        state.pipeline_layouts.clear();

        for (_, entry) in state.bind_group_layouts.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_descriptor_set_layout(entry.raw, None) };
        }
        state.bind_group_layouts.clear();

        for (_, entry) in state.shader_modules.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_shader_module(entry.raw, None) };
        }
        state.shader_modules.clear();

        for (_, entry) in state.samplers.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_sampler(entry.raw, None) };
        }
        state.samplers.clear();

        for (_, entry) in state.query_sets.iter() {
            // SAFETY: the device is idle.
            unsafe { self.raw.destroy_query_pool(entry.raw, None) };
            if let Some((pool, _)) = entry.mesh {
                // SAFETY: as above.
                unsafe { self.raw.destroy_query_pool(pool, None) };
            }
        }
        state.query_sets.clear();
        state.readbacks.clear();

        for item in parked {
            // SAFETY: the device is idle, so nothing references any of this.
            unsafe { destroy_trash(&self.raw, &self.swapchain_ext, &self.instance, item) };
        }
        drop(state);

        // SAFETY: created in `open`, destroyed once, with the device idle.
        unsafe { self.raw.destroy_semaphore(self.retire_timeline, None) };
        // SAFETY: everything created from this device is gone.
        unsafe { self.raw.destroy_device(None) };
    }
}
