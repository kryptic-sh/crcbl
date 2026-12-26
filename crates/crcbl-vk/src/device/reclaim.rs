//! What waits for the GPU before it is destroyed or used again.

use core::sync::atomic::Ordering;
use std::sync::Arc;

use ash::vk::Handle as _;
use ash::{khr, vk};
use crcbl_core::{Handle, Pool};
use crcbl_hal::HalError;

use crate::conv;
use crate::handle::{Owned, take_owned};
use crate::instance::InstanceInner;

use super::{DeviceInner, DeviceState, KeptPool, Trash, TrashSwapchain, VkDevice};

/// The raw handle value this parked object carries, for matching a command
/// buffer's recorded references. `Swapchain` is never parked in the queue
/// (see `retire_swapchain`), so it returns a sentinel that matches nothing.
pub(super) fn trash_raw(item: &Trash) -> u64 {
    match item {
        Trash::Buffer(buffer, _) => buffer.as_raw(),
        Trash::Image(image, _) => image.as_raw(),
        Trash::ImageView(view) => view.as_raw(),
        Trash::Semaphore(semaphore) => semaphore.as_raw(),
        Trash::QueryPool(pool) => pool.as_raw(),
        Trash::ShaderModule(module) => module.as_raw(),
        Trash::DescriptorSetLayout(layout) => layout.as_raw(),
        Trash::DescriptorPool(pool) => pool.as_raw(),
        Trash::PipelineLayout(layout) => layout.as_raw(),
        Trash::Pipeline(pipeline) => pipeline.as_raw(),
        Trash::Sampler(sampler) => sampler.as_raw(),
        Trash::CommandPool(pool) => pool.as_raw(),
        Trash::Swapchain(_) => u64::MAX,
    }
}

impl VkDevice {
    /// Removes a handle this device owns and parks its driver object.
    ///
    /// Eleven `destroy_*` bodies differed only in which pool they name and
    /// which [`Trash`] variant they build, and all eleven had the same bug:
    /// `pool.remove` first, `entry.owner != id` afterwards. By then the row was
    /// gone and the entry dropped, so the driver object leaked — and a foreign
    /// handle that happened to resolve destroyed this device's own unrelated
    /// object. One place to get the order right is one place to keep it right.
    pub(super) fn retire_from<E: Owned, M>(
        &self,
        pool: impl FnOnce(&mut DeviceState) -> &mut Pool<E>,
        handle: Handle<M>,
        to_trash: impl FnOnce(E) -> Trash,
    ) {
        let mut state = self.inner.state();
        let Some(entry) = take_owned(pool(&mut state), handle, &self.inner) else {
            return;
        };
        self.inner.park(&mut state, to_trash(entry));
    }

    /// Retires a graphics or compute pipeline.
    ///
    /// One body for both, because `GraphicsPipeline` and `ComputePipeline` are
    /// distinct marker types above the seam and the same `VkPipeline` below it.
    pub(super) fn destroy_pipeline_handle(&self, pipeline: Handle<crcbl_hal::GraphicsPipeline>) {
        self.retire_from(
            |state| &mut state.pipelines,
            pipeline,
            |entry| Trash::Pipeline(entry.raw),
        );
    }
}

impl DeviceInner {
    /// The submission counter's current value: the retirement key for anything
    /// destroyed right now.
    pub(super) fn submissions(&self) -> u64 {
        self.submissions.load(Ordering::Acquire)
    }

    /// Reads the retire timeline and frees whatever the GPU has finished with.
    ///
    /// A failed read is **reported**, not swallowed. `ERROR_DEVICE_LOST` and
    /// "nothing has retired yet" produce the same control flow here, so a
    /// silent `return` made a lost device look like an idle one: the queue
    /// stops draining and the symptom that eventually surfaces is a slow leak
    /// rather than the device loss that caused it. Nothing above can act on it
    /// mid-poll — the callers that can are `submit`, `poll_readback` and
    /// `wait_semaphores`, which all report the same failure themselves — so
    /// this logs and returns.
    pub(crate) fn poll_retire(&self, state: &mut DeviceState) {
        let completed = match self.retired(state) {
            Ok(completed) => completed,
            Err(error) => {
                crcbl_core::log::error!(
                    "crcbl-vk: reading the retire timeline failed ({error}); {} object(s) stay \
                     parked and nothing will be freed until it succeeds",
                    state.trash.pending()
                );
                return;
            }
        };
        // What the timeline cannot say: a command buffer that is recorded and
        // not yet submitted references everything it names, and no submission
        // has been issued that would extend those objects' keys — `submit`
        // extends for the buffers in *that* submit. So an earlier submission
        // completing is not proof the object is unreferenced, and freeing on the
        // timeline alone runs `vkDestroy*` under a recording, which the layer
        // reports as `VUID-vkQueueSubmit2-commandBuffer-03874` at the submit
        // that follows. Collected by value so the borrow of the command-buffer
        // table ends before the queue is mutated.
        let held: Vec<u64> = state
            .command_buffers
            .iter()
            .filter(|(_, entry)| entry.submitted_at.is_none())
            .flat_map(|(_, entry)| entry.references.iter().copied())
            .collect();
        // The other reader no timeline describes: a pipeline compile running
        // outside the lock, which still reads the modules and the layout it
        // pinned before releasing it. See `crate::deletion`.
        let pins = &state.compile_pins;
        let raw = &self.raw;
        let swapchain_ext = &self.swapchain_ext;
        let instance = &self.instance;
        state.trash.retire(
            completed,
            |item| {
                let item = trash_raw(item);
                held.contains(&item) || pins.holds(item)
            },
            |item| {
                // SAFETY: every object in the queue was created by this device
                // and is destroyed exactly once. The timeline reaching its key,
                // no live recording naming it, and no pipeline compile holding
                // a pin on it are together the proof that nothing still
                // references it — which is the whole contract of this module.
                unsafe { destroy_trash(raw, swapchain_ext, instance, item) };
            },
        );
    }

    /// The retire timeline's current value: every submission up to it has
    /// completed.
    fn retire_completed(&self) -> Result<u64, vk::Result> {
        // SAFETY: `retire_timeline` is a live timeline semaphore of this device.
        unsafe { self.raw.get_semaphore_counter_value(self.retire_timeline) }
    }

    /// The retire timeline's value, refused when it is one no submission
    /// signalled — the answer a completion check must use rather than
    /// [`Self::retire_completed`].
    ///
    /// Takes the state lock's guard because `submit` holds that lock from
    /// `vkQueueSubmit2` until it commits the counter: outside it, the timeline
    /// can already have reached a value the counter does not yet name, and a
    /// live device would read as a lost one.
    pub(super) fn retired(&self, _locked: &DeviceState) -> Result<u64, HalError> {
        let reached = self
            .retire_completed()
            .map_err(|error| conv::hal_error("vkGetSemaphoreCounterValue", error))?;
        retire_reading(reached, self.submissions())
    }

    /// A kept command pool of `family` whose last submission has completed,
    /// reset and ready to record into — or `None`, and the encoder creates one.
    ///
    /// The reset runs after the lock is released: the pool left the free list
    /// under it, so nothing else can reach it. A pool whose reset fails is
    /// destroyed rather than handed out, and the encoder creates a fresh one,
    /// which reports the failure itself if the device is out of memory.
    pub(crate) fn take_command_pool(&self, family: u32) -> Option<KeptPool> {
        let kept = self.state().command_pools.take(family, || {
            // A failed read hands out only pools that never reached a queue:
            // zero is a value every submitted pool is past. The failure is
            // `poll_retire`'s to report, at the next submit or wait.
            self.retire_completed().unwrap_or(0)
        })?;
        // SAFETY: the pool was created by this device, and the timeline has
        // passed the last submission that used any buffer from it — or none
        // ever reached a queue — so none is pending.
        match unsafe {
            self.raw
                .reset_command_pool(kept.pool, vk::CommandPoolResetFlags::empty())
        } {
            Ok(()) => Some(kept),
            Err(error) => {
                crcbl_core::log::warn!(
                    "crcbl-vk: vkResetCommandPool failed ({error:?}); destroying the pool and \
                     creating a fresh one"
                );
                // SAFETY: as above — nothing from this pool is pending.
                unsafe { self.raw.destroy_command_pool(kept.pool, None) };
                None
            }
        }
    }

    /// Returns a command pool of `family` to the free list, to be reset once
    /// the timeline reaches `ready_at` — the last submission that used it, or
    /// zero if none did.
    ///
    /// A pool the list has no room for is parked in the deletion queue rather
    /// than destroyed here, so it is freed on the timeline too.
    pub(crate) fn keep_command_pool(
        &self,
        state: &mut DeviceState,
        family: u32,
        ready_at: u64,
        kept: KeptPool,
    ) {
        if let Err(kept) = state.command_pools.keep(family, ready_at, kept) {
            self.park(state, Trash::CommandPool(kept.pool));
        }
    }

    /// Parks a driver object until it is safe to free.
    ///
    /// The key is `submissions() + 1`, not `submissions()`. A caller may record
    /// a command buffer that uses an object, destroy the handle, and *then*
    /// submit — the seam explicitly says `destroy_*` means "this handle is dead
    /// now", not "the GPU is finished" — so the earliest submission that can
    /// still reference it is the next one, not the last one already issued.
    /// Keying on `submissions()` frees it during that very submit, because the
    /// timeline has already reached that value.
    pub(super) fn park(&self, state: &mut DeviceState, item: Trash) {
        state.trash.push(self.submissions() + 1, item);
    }
}

/// Frees one parked object.
///
/// # Safety
///
/// `item` must have been created by `raw` (or, for a swapchain's surface
/// reference, by the instance behind `instance`), and must not be referenced by
/// any submission still executing.
pub(super) unsafe fn destroy_trash(
    raw: &ash::Device,
    swapchain_ext: &khr::swapchain::Device,
    instance: &Arc<InstanceInner>,
    item: Trash,
) {
    // SAFETY: discharged by the caller's contract, one arm at a time.
    unsafe {
        match item {
            Trash::Buffer(buffer, memory) => {
                raw.destroy_buffer(buffer, None);
                raw.free_memory(memory, None);
            }
            Trash::Image(image, memory) => {
                raw.destroy_image(image, None);
                if memory != vk::DeviceMemory::null() {
                    raw.free_memory(memory, None);
                }
            }
            Trash::ImageView(view) => raw.destroy_image_view(view, None),
            Trash::Semaphore(semaphore) => raw.destroy_semaphore(semaphore, None),
            Trash::QueryPool(pool) => raw.destroy_query_pool(pool, None),
            Trash::ShaderModule(module) => raw.destroy_shader_module(module, None),
            Trash::DescriptorSetLayout(layout) => raw.destroy_descriptor_set_layout(layout, None),
            // Destroying the pool frees the set with it, which is the whole
            // reason a bind group owns one.
            Trash::DescriptorPool(pool) => raw.destroy_descriptor_pool(pool, None),
            Trash::PipelineLayout(layout) => raw.destroy_pipeline_layout(layout, None),
            Trash::Pipeline(pipeline) => raw.destroy_pipeline(pipeline, None),
            Trash::Sampler(sampler) => raw.destroy_sampler(sampler, None),
            // Destroying the pool frees the buffer allocated from it.
            Trash::CommandPool(pool) => raw.destroy_command_pool(pool, None),
            Trash::Swapchain(entry) => {
                let TrashSwapchain {
                    swapchain,
                    surface,
                    images,
                    views,
                    memory,
                    sync,
                } = *entry;
                // Views before images and before the swapchain: a view must not
                // outlive what it views, whoever owns that.
                for view in views {
                    raw.destroy_image_view(view, None);
                }
                if swapchain == vk::SwapchainKHR::null() {
                    // The offscreen ring: images are ours.
                    for image in images {
                        raw.destroy_image(image, None);
                    }
                    for block in memory {
                        raw.free_memory(block, None);
                    }
                } else {
                    swapchain_ext.destroy_swapchain(swapchain, None);
                }
                if let Some(sync) = sync {
                    for semaphore in sync.acquire.into_iter().chain(sync.present) {
                        raw.destroy_semaphore(semaphore, None);
                    }
                    for fence in sync.acquire_fence {
                        raw.destroy_fence(fence, None);
                    }
                }
                // Obligation 2: the last swapchain going away is what finally
                // permits `vkDestroySurfaceKHR`.
                instance.release_surface(surface);
            }
        }
    }
}

/// What a retire-timeline reading of `reached` means once `submitted` is the
/// last value a submission was issued to signal.
///
/// Only `submit` signals the retire timeline, so a live device can never read
/// past `submitted`. A lost one can: AMD's Windows driver (25.10.36, RX 7900
/// XTX) answers `vkGetSemaphoreCounterValue` with `VK_SUCCESS` and `u64::MAX`
/// once it has lost the device, and `vkDeviceWaitIdle` with `VK_SUCCESS` too.
/// Taken at its word that reading completes every wait, so a readback copied
/// memory the GPU never wrote and a test failed on a blank frame with no error
/// anywhere. `docs/ci.md`'s "More than twenty Vulkan devices at once"
/// has the runs.
pub(super) fn retire_reading(reached: u64, submitted: u64) -> Result<u64, HalError> {
    if reached > submitted {
        return Err(HalError::DeviceLost(format!(
            "the retire timeline reads {reached}, past the {submitted} this device has submitted \
             — no submission signalled that value, so the driver has lost the device and said \
             VK_SUCCESS"
        )));
    }
    Ok(reached)
}
