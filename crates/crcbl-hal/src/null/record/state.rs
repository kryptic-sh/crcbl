//! The state behind a recorder: its object pools, its logs and the behaviour a
//! test has injected.

use crcbl_core::{
    Handle,
    Pool,
};

#[cfg(doc)]
use super::Recorder;
use super::{
    Event,
    ObjectKind,
    PipelineRecord,
    ValidationError,
};
use crate::{
    AdapterId,
    BindGroupEntry,
    BindGroupLayoutEntry,
    BindGroupLayoutHandle,
    BufferHandle,
    CompositeAlpha,
    ImageHandle,
    MemoryLocation,
    PushConstantRange,
    ShaderSources,
};

/// Backend-side detail attached to a tracked object.
#[derive(Debug)]
pub(in crate::null) enum Detail {
    /// Nothing beyond the label.
    None,
    /// A buffer: its size, where it lives, and its contents when mappable.
    Buffer {
        size: u64,
        memory: MemoryLocation,
        bytes: Vec<u8>,
    },
    /// An image: the mip and array-layer counts a view of it is checked
    /// against.
    ///
    /// **The shape [`ImageViewDesc::check`](crate::ImageViewDesc::check) needs
    /// and this backend had nowhere to hold.** `create_image` filed
    /// [`Detail::None`], so the reference backend could not state the seam's
    /// own subresource rule at all — the same shape as the acquire slot in
    /// [`Detail::Swapchain`]'s `acquired`.
    ///
    /// `layers` is the **array-layer** count, which is `1` for an
    /// [`ImageType::D3`](crate::ImageType) image however deep it is — see
    /// `create_image`, which resolves it.
    ///
    /// `format` is here for the same reason the counts are: without it the
    /// reference backend could not state the seam's rule that a view's format
    /// equals its image's, and three backends disagreed about that rule
    /// unchecked until 2026-09-03.
    Image {
        format: crate::Format,
        mip_levels: u32,
        layers: u32,
    },
    /// An in-flight readback: what it covers and how many more polls report
    /// `Pending` before it completes.
    Readback {
        buffer: BufferHandle,
        offset: u64,
        size: u64,
        polls_remaining: u32,
    },
    /// A bind-group layout: the declared slots a bind group is checked against.
    BindGroupLayout {
        entries: Vec<BindGroupLayoutEntry>,
        /// Whether any slot carries
        /// [`BindingFlags::UPDATE_AFTER_BIND`](crate::BindingFlags::UPDATE_AFTER_BIND),
        /// which is what makes `update_bind_group` legal.
        update_after_bind: bool,
        /// The binding number carrying
        /// [`BindingFlags::VARIABLE_COUNT`](crate::BindingFlags::VARIABLE_COUNT),
        /// if any.
        variable_binding: Option<u32>,
    },
    /// A bind group: the layout it conforms to, resolved at creation, and
    /// what it binds — the creation's entries with every accepted
    /// `update_bind_group` write applied over them. See
    /// [`Recorder::bind_group_entries`].
    BindGroup {
        layout: BindGroupLayoutHandle,
        update_after_bind: bool,
        entries: Vec<BindGroupEntry>,
    },
    /// A shader module: the DXIL container it offered per entry point.
    ///
    /// Empty for a module created without DXIL, which is every call site that
    /// ships only the other three artifacts — so this is a *claim* to check
    /// rather than a requirement, and only a module that made one is held to
    /// it. See `check_stage`.
    ///
    /// The bytes are kept, not just the names, because
    /// [`Recorder::pipelines_created`] hands each stage its container: the
    /// registers a D3D12 root signature must name are read out of it.
    ShaderModule { dxil: Vec<(String, Vec<u8>)> },
    /// A pipeline layout: every set's declared entries, in set order, and the
    /// push-constant range — what [`Recorder::pipelines_created`] reports for
    /// each pipeline built against it.
    PipelineLayout {
        sets: Vec<Vec<BindGroupLayoutEntry>>,
        push_constants: Option<PushConstantRange>,
    },
    /// A raster graphics pipeline: the entry point its **vertex** stage names.
    ///
    /// **What `create_graphics_pipeline` used to throw away.** It filed
    /// [`Detail::None`], so the one thing a pipeline is — which code runs when
    /// it is bound — was the one thing the reference backend did not record, and
    /// a caller that pointed a pass at the wrong entry point of a module it had
    /// legitimately created drew the wrong geometry with nothing anywhere saying
    /// so. It is the vertex stage rather than both because that is the stage
    /// that differs between two pipelines built from one module — see
    /// `crcbl_render::forward`'s colour pipeline and its depth-only twin, whose
    /// fragment stages are the same entry point and `None` respectively.
    ///
    /// A **mesh** pipeline files [`Detail::None`] still, and that is not an
    /// omission: it has no vertex stage to name. The two share one pool because
    /// the seam gives them one handle type, so a reader of
    /// [`Recorder::graphics_pipeline_vertex_entries`] sees the raster ones alone.
    GraphicsPipeline { vertex_entry: String },
    /// A query set: how many queries it holds, so a range can be checked.
    QuerySet { count: u32 },
    /// A semaphore: whether it is a timeline, and the value it holds.
    ///
    /// `value` starts at
    /// [`SemaphoreKind::Timeline::initial_value`](crate::SemaphoreKind::Timeline)
    /// and moves when the host signals it *or* when a submission signalling it
    /// is accepted — work that never executes has already finished, so a
    /// submission's signals land at once. That is what lets
    /// [`wait_semaphores`](crate::Device::wait_semaphores) answer against this
    /// field rather than reporting every wait satisfied.
    Semaphore { timeline: bool, value: u64 },
    /// A swapchain: its image ring and rotation state.
    Swapchain {
        extent: (u32, u32),
        images: Vec<ImageHandle>,
        /// One whole-image view per ring image, owned by the swapchain and
        /// handed out through [`AcquiredFrame::view`](crate::AcquiredFrame::view).
        views: Vec<crate::ImageViewHandle>,
        acquire_semaphores: Vec<Option<Handle<crate::Semaphore>>>,
        present_semaphores: Vec<Option<Handle<crate::Semaphore>>>,
        next: u32,
        /// The ring index handed out by the last
        /// [`acquire_next_frame`](crate::Device::acquire_next_frame) and not yet
        /// presented, if any.
        ///
        /// This backend models the seam's rules with no driver in the room, and
        /// "a present needs a frame to present" is one it could not state
        /// without somewhere to remember the acquire. `crcbl-vk`, `crcbl-mtl`
        /// and `crcbl-dx12` each keep the same slot and each refuse a present
        /// that finds it empty; this is that slot.
        ///
        /// Cleared by `reconfigure_swapchain` as well as by a present, because
        /// a reconfigure destroys the ring the index pointed into — presenting
        /// across one is a use-after-free, not a stale number.
        acquired: Option<u32>,
    },
}

/// One tracked object.
///
/// `owner` is the id of the [`NullInstance`](crate::null::NullInstance) or null
/// device that created it. Every lookup checks it, which is how the backend
/// detects a handle crossing from one instance or device to another — see
/// [`crate::device`] for the obligation this discharges. It is a side-table
/// field precisely because a [`Handle`] has no room for it.
#[derive(Debug)]
pub(in crate::null) struct Object {
    pub(in crate::null) label: Option<String>,
    pub(in crate::null) owner: u64,
    pub(in crate::null) detail: Detail,
}

/// The null backend's shared state: object pools plus the recorded stream.
#[derive(Debug)]
pub(in crate::null) struct State {
    pub(in crate::null) pools: Vec<Pool<Object>>,
    pub(in crate::null) events: Vec<Event>,
    pub(in crate::null) validation: Vec<ValidationError>,
    /// How many `poll_readback` calls report `Pending` before a request
    /// completes. See [`Recorder::set_readback_latency`].
    pub(in crate::null) readback_latency: u32,
    /// How many `PendingDevice::poll` calls report `Pending` before a device
    /// request completes. See [`Recorder::set_device_latency`].
    pub(in crate::null) device_latency: u32,
    /// Whether the next device request fails when polled. See
    /// [`Recorder::fail_next_device_request`].
    pub(in crate::null) device_request_fails: bool,
    /// Whether the next `submit` fails. See [`Recorder::fail_next_submit`].
    pub(in crate::null) submit_fails: bool,
    /// One entry per `create_shader_module`, surviving the module's
    /// destruction. See [`Recorder::shader_modules_created`].
    pub(in crate::null) shader_modules_created: Vec<(Option<String>, ShaderSources)>,
    /// Every bind-group layout created, with its label — a log rather than a
    /// lookup, for [`shader_modules_created`](Self::shader_modules_created)'s
    /// reason exactly: a caller destroys its layouts once its pipelines exist,
    /// so by the time a test can assert anything the handles are dead.
    ///
    /// What it is for: the **binding numbers** a caller declared, which is the
    /// one thing about a layout no other observable carries and which
    /// `crcbl-mtl` turns into Metal argument-table indices by counting. See
    /// [`Recorder::bind_group_layouts_created`].
    pub(in crate::null) bind_group_layouts_created:
        Vec<(Option<String>, Vec<BindGroupLayoutEntry>)>,
    /// How many `update_bind_group` calls succeeded. See
    /// [`Recorder::bind_group_updates`].
    pub(in crate::null) bind_group_updates: u64,
    /// Every pipeline created, with its layout and stages resolved — a log for
    /// the same reason as the two above. See [`Recorder::pipelines_created`].
    pub(in crate::null) pipelines_created: Vec<PipelineRecord>,
    /// Queued out-of-band device errors. See [`Recorder::report_device_error`].
    pub(in crate::null) device_errors: std::collections::VecDeque<String>,
    /// How many `reconfigure_swapchain` calls fail before succeeding again. See
    /// [`Recorder::fail_next_reconfigures`].
    pub(in crate::null) reconfigure_failures: u32,
    /// How many object creations succeed before the next one fails, or
    /// [`None`] for none failing. See [`Recorder::fail_create_after`].
    pub(in crate::null) creates_before_failure: Option<u32>,
    /// Whether the surface has moved under the swapchain, so every presentation
    /// call reports [`SurfaceError::OutOfDate`](crate::SurfaceError::OutOfDate)
    /// until a reconfigure clears it. See
    /// [`Recorder::report_swapchain_out_of_date`].
    pub(in crate::null) swapchain_out_of_date: bool,
    /// How many `acquire_next_frame` calls hand back a frame marked
    /// [`suboptimal`](crate::AcquiredFrame::suboptimal). See
    /// [`Recorder::report_suboptimal_acquires`].
    pub(in crate::null) suboptimal_acquires: u32,
    /// The extent every acquire reports instead of the configured one. See
    /// [`Recorder::clamp_acquired_extent_to`].
    pub(in crate::null) clamped_extent: Option<(u32, u32)>,
    /// How many `wait_until_presented` calls report
    /// [`SurfaceError::Timeout`](crate::SurfaceError::Timeout). See
    /// [`Recorder::report_present_wait_timeouts`].
    pub(in crate::null) present_wait_timeouts: u32,
    /// Adapters whose `surface_caps` refuses every surface, permanently. See
    /// [`Recorder::refuse_surface_on`].
    pub(in crate::null) refused_adapters: std::collections::BTreeSet<AdapterId>,
    /// Adapters whose `adapter_caps` fails, as a driver that will not open
    /// them. See [`Recorder::refuse_device_on`].
    pub(in crate::null) unopenable_adapters: std::collections::BTreeSet<AdapterId>,
    /// Composite-alpha modes a surface offers on each adapter named here. See
    /// [`Recorder::offer_composite_alpha_on`].
    pub(in crate::null) composite_alpha: std::collections::BTreeMap<AdapterId, Vec<CompositeAlpha>>,
    /// The encoder each device created last, by device id: its serial and its
    /// label. An encoder recording under any other serial has been overtaken —
    /// see [`ValidationError::InterleavedEncoder`].
    pub(in crate::null) newest_encoder: std::collections::BTreeMap<u64, (u64, Option<String>)>,
    /// How many encoders have been created, across every device: the next
    /// serial is this one.
    pub(in crate::null) encoders_created: u64,
    /// Why the device is lost, once it is — and never cleared, which is what
    /// separates it from `device_errors`. See [`Recorder::lose_device`].
    pub(in crate::null) lost_device: Option<String>,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            pools: (0..ObjectKind::ALL.len()).map(|_| Pool::new()).collect(),
            events: Vec::new(),
            validation: Vec::new(),
            readback_latency: 0,
            device_latency: 0,
            device_request_fails: false,
            submit_fails: false,
            shader_modules_created: Vec::new(),
            bind_group_layouts_created: Vec::new(),
            bind_group_updates: 0,
            pipelines_created: Vec::new(),
            device_errors: std::collections::VecDeque::new(),
            reconfigure_failures: 0,
            creates_before_failure: None,
            swapchain_out_of_date: false,
            suboptimal_acquires: 0,
            clamped_extent: None,
            present_wait_timeouts: 0,
            refused_adapters: std::collections::BTreeSet::new(),
            unopenable_adapters: std::collections::BTreeSet::new(),
            composite_alpha: std::collections::BTreeMap::new(),
            newest_encoder: std::collections::BTreeMap::new(),
            encoders_created: 0,
            lost_device: None,
        }
    }

    pub(in crate::null) fn pool(&mut self, kind: ObjectKind) -> &mut Pool<Object> {
        &mut self.pools[kind as usize]
    }

    pub(in crate::null) fn insert<T>(&mut self, kind: ObjectKind, object: Object) -> Handle<T> {
        let label = object.label.clone();
        let handle = self.pool(kind).insert(object);
        self.events.push(Event::Created { kind, label });
        handle.cast()
    }

    /// Builds and inserts an object owned by `owner`.
    pub(in crate::null) fn insert_owned<T>(
        &mut self,
        kind: ObjectKind,
        owner: u64,
        label: Option<String>,
        detail: Detail,
    ) -> Handle<T> {
        self.insert(
            kind,
            Object {
                label,
                owner,
                detail,
            },
        )
    }

    pub(in crate::null) fn get(&self, kind: ObjectKind, bits: u64) -> Option<&Object> {
        Handle::from_bits(bits).and_then(|handle| self.pools[kind as usize].get(handle))
    }

    pub(in crate::null) fn get_mut(&mut self, kind: ObjectKind, bits: u64) -> Option<&mut Object> {
        Handle::from_bits(bits).and_then(|handle| self.pools[kind as usize].get_mut(handle))
    }

    pub(in crate::null) fn remove(&mut self, kind: ObjectKind, bits: u64) {
        if let Some(handle) = Handle::from_bits(bits)
            && self.pool(kind).remove(handle).is_some()
        {
            self.events.push(Event::Destroyed { kind });
        }
    }

    pub(in crate::null) fn is_live(&self, kind: ObjectKind, bits: u64) -> bool {
        self.get(kind, bits).is_some()
    }

    /// Whether the object is live *and* owned by `owner`.
    pub(in crate::null) fn is_owned_by(&self, kind: ObjectKind, bits: u64, owner: u64) -> bool {
        self.get(kind, bits)
            .is_some_and(|object| object.owner == owner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destroyed_handles_stop_resolving() {
        let mut state = State::new();
        let buffer: BufferHandle = state.insert_owned(ObjectKind::Buffer, 1, None, Detail::None);
        assert!(state.is_live(ObjectKind::Buffer, buffer.to_bits()));
        state.remove(ObjectKind::Buffer, buffer.to_bits());
        assert!(!state.is_live(ObjectKind::Buffer, buffer.to_bits()));
        // Same bits under a different kind never resolve either.
        assert!(!state.is_live(ObjectKind::Image, buffer.to_bits()));
    }

    /// The mechanism `crate::device`'s rule 3 obliges backends to provide: the
    /// same handle bits under two owners must not resolve for the wrong one.
    #[test]
    fn ownership_is_checked_independently_of_liveness() {
        let mut state = State::new();
        let buffer: BufferHandle = state.insert_owned(ObjectKind::Buffer, 7, None, Detail::None);
        assert!(state.is_live(ObjectKind::Buffer, buffer.to_bits()));
        assert!(state.is_owned_by(ObjectKind::Buffer, buffer.to_bits(), 7));
        assert!(
            !state.is_owned_by(ObjectKind::Buffer, buffer.to_bits(), 8),
            "a live handle owned by someone else must be rejected, not accepted"
        );
        state.remove(ObjectKind::Buffer, buffer.to_bits());
        assert!(!state.is_owned_by(ObjectKind::Buffer, buffer.to_bits(), 7));
    }
}
