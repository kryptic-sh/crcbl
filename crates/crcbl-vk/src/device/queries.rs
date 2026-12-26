//! Query sets, their results and the GPU clock.

use ash::vk;
use crcbl_hal::{BackendKind, Features, HalError, QueryKind, QuerySetDesc, QuerySetHandle};

use crate::conv;
use crate::handle::{lookup, take_owned};

use super::{DeviceInner, QuerySetEntry, Trash, VkDevice, not_yet};

impl VkDevice {
    /// Reads `count` queries of one statistics pool with their availability:
    /// `None` for a query no submission has written since its reset.
    fn read_statistics(
        &self,
        pool: vk::QueryPool,
        flags: vk::QueryPipelineStatisticFlags,
        first_query: u32,
        count: usize,
    ) -> Result<Vec<Option<crcbl_hal::PipelineStatistics>>, HalError> {
        if count == 0 {
            return Ok(Vec::new());
        }
        // The counters, then the availability word `WITH_AVAILABILITY` appends.
        let stride = crate::statistics::width(flags) + 1;
        let mut values = vec![0_u64; stride * count];
        // ash's typed wrapper takes its stride from the element type, and a
        // statistics query is as wide as its pool's counters, so the entry
        // point is called with that stride directly.
        #[allow(clippy::cast_possible_truncation)]
        // SAFETY: the caller bounds-checked the range against the set, both of
        // whose pools hold its query count, and `values` holds exactly `count`
        // queries of `stride` words, which is the stride passed.
        let result = unsafe {
            (self.inner.raw.fp_v1_0().get_query_pool_results)(
                self.inner.raw.handle(),
                pool,
                first_query,
                count as u32,
                size_of_val(values.as_slice()),
                values.as_mut_ptr().cast(),
                (stride * size_of::<u64>()) as vk::DeviceSize,
                vk::QueryResultFlags::TYPE_64 | vk::QueryResultFlags::WITH_AVAILABILITY,
            )
        };
        // `NOT_READY` says some query is unavailable, and each one's own
        // availability word says which.
        if result != vk::Result::SUCCESS && result != vk::Result::NOT_READY {
            return Err(conv::hal_error("vkGetQueryPoolResults", result));
        }
        Ok(values
            .chunks_exact(stride)
            .map(|query| {
                let (counters, available) = query.split_at(stride - 1);
                (available[0] != 0).then(|| crate::statistics::decode(flags, counters))
            })
            .collect())
    }

    pub(super) fn create_query_set_impl(
        &self,
        desc: &QuerySetDesc<'_>,
    ) -> Result<QuerySetHandle, HalError> {
        // Before the pool is described, because the refusal is the seam's rather
        // than this device's: see `crcbl_hal::NO_OCCLUSION_QUERY_VERB`. The
        // `Occlusion` arm below is left standing — `VK_QUERY_TYPE_OCCLUSION` is
        // what a begin/end verb would create, and the arm is what it would
        // reach.
        desc.kind.check_supported(BackendKind::Vulkan)?;
        let (kind, statistics) = match desc.kind {
            QueryKind::Timestamp => {
                if !self.inner.caps.features.contains(Features::TIMESTAMP_QUERY) {
                    return Err(not_yet("this device has no timestamp queries"));
                }
                (
                    vk::QueryType::TIMESTAMP,
                    vk::QueryPipelineStatisticFlags::empty(),
                )
            }
            QueryKind::Occlusion => {
                if !self.inner.caps.features.contains(Features::OCCLUSION_QUERY) {
                    return Err(not_yet("this device has no occlusion queries"));
                }
                (
                    vk::QueryType::OCCLUSION,
                    vk::QueryPipelineStatisticFlags::empty(),
                )
            }
            QueryKind::PipelineStatistics => {
                if !self
                    .inner
                    .caps
                    .features
                    .contains(Features::PIPELINE_STATISTICS_QUERY)
                {
                    return Err(not_yet("this device has no pipeline-statistics queries"));
                }
                (
                    vk::QueryType::PIPELINE_STATISTICS,
                    crate::statistics::raster_flags(),
                )
            }
        };
        if desc.count == 0 {
            return Err(HalError::InvalidDescriptor(
                "QuerySetDesc::count must be non-zero".to_string(),
            ));
        }
        let info = vk::QueryPoolCreateInfo::default()
            .query_type(kind)
            .query_count(desc.count)
            .pipeline_statistics(statistics);
        // SAFETY: `info` names a query type this device supports, checked above.
        let raw = unsafe { self.inner.raw.create_query_pool(&info, None) }
            .map_err(|error| conv::hal_error("vkCreateQueryPool", error))?;
        self.inner.set_object_name(raw, desc.label);
        let mesh =
            if desc.kind == QueryKind::PipelineStatistics && self.inner.mesh_shader_ext.is_some() {
                let flags = crate::statistics::mesh_flags(self.inner.mesh_queries);
                let info = info.pipeline_statistics(flags);
                // SAFETY: as above; the flags name only what a mesh draw allows,
                // and the mesh stages only with `meshShaderQueries` enabled.
                match unsafe { self.inner.raw.create_query_pool(&info, None) } {
                    Ok(pool) => {
                        self.inner.set_object_name(pool, desc.label);
                        Some((pool, flags))
                    }
                    Err(error) => {
                        // SAFETY: `raw` was created above and nothing has used it.
                        unsafe { self.inner.raw.destroy_query_pool(raw, None) };
                        return Err(conv::hal_error("vkCreateQueryPool", error));
                    }
                }
            } else {
                None
            };
        Ok(self
            .inner
            .stamp(self.inner.state().query_sets.insert(QuerySetEntry {
                owner: self.inner.id,
                raw,
                count: desc.count,
                kind: desc.kind,
                statistics,
                mesh,
                last_submission: 0,
            })))
    }

    pub(super) fn destroy_query_set_impl(&self, set: QuerySetHandle) {
        let mut state = self.inner.state();
        let Some(entry) = take_owned(&mut state.query_sets, set, &self.inner) else {
            return;
        };
        self.inner.park(&mut state, Trash::QueryPool(entry.raw));
        if let Some((pool, _)) = entry.mesh {
            self.inner.park(&mut state, Trash::QueryPool(pool));
        }
    }

    pub(super) fn gpu_clock_impl(&self) -> Result<u64, HalError> {
        let Some(calibration) = &self.inner.calibration_ext else {
            return Err(HalError::Unsupported {
                backend: BackendKind::Vulkan,
                what: "gpu_clock on a device opened without Features::GPU_CLOCK",
            });
        };
        let info =
            [vk::CalibratedTimestampInfoKHR::default().time_domain(vk::TimeDomainKHR::DEVICE)];
        // SAFETY: the extension was enabled on this device, which is live, and
        // `adapter::describe` saw the device domain among those it calibrates.
        let (ticks, _deviation) = unsafe { calibration.get_calibrated_timestamps(&info) }
            .map_err(|error| conv::hal_error("vkGetCalibratedTimestampsKHR", error))?;
        Ok(conv::timestamp_nanos(
            ticks[0],
            self.inner.timestamp_period_ns,
        ))
    }

    pub(super) fn query_results_impl(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [u64],
    ) -> Result<(), HalError> {
        self.inner.wait_for_query_set(set)?;

        let state = self.inner.state();
        // The wait above is on the retire timeline, which a lost device has
        // read as `u64::MAX` with `VK_SUCCESS`, so its success proves nothing
        // about the pool; the bound does.
        self.inner.retired(&state)?;
        let entry = lookup(&state.query_sets, "query set", set, &self.inner)?;
        // One `u64` per query is this read's shape, and a statistics query is
        // one per counter: `pipeline_statistics` is that kind's read.
        if entry.kind == QueryKind::PipelineStatistics {
            return Err(HalError::Unsupported {
                backend: BackendKind::Vulkan,
                what: "query_results on a QueryKind::PipelineStatistics set: each of its \
                       queries is several counts, read with Device::pipeline_statistics",
            });
        }
        let end = first_query as u64 + out.len() as u64;
        if end > u64::from(entry.count) {
            return Err(HalError::InvalidDescriptor(format!(
                "query range {first_query}..{end} exceeds the set's {} queries",
                entry.count
            )));
        }
        if out.is_empty() {
            return Ok(());
        }
        #[allow(clippy::cast_possible_truncation)]
        // SAFETY: the range was bounds-checked against the pool's query count,
        // and `out` is a live slice of exactly that many `u64`s.
        let result = unsafe {
            self.inner.raw.get_query_pool_results(
                entry.raw,
                first_query,
                out,
                vk::QueryResultFlags::TYPE_64,
            )
        };
        match result {
            Ok(()) => {
                // The seam reports a timestamp in nanoseconds and Vulkan counts
                // ticks, so the period is spent here — the one place that knows
                // it. The other kinds count occurrences and have no unit to
                // convert. `resolve_query_set` writes the raw ticks instead,
                // which its own seam documentation says and which this backend
                // cannot change: `vkCmdCopyQueryPoolResults` never reaches the
                // CPU.
                if entry.kind == QueryKind::Timestamp {
                    for value in out.iter_mut() {
                        *value = conv::timestamp_nanos(*value, self.inner.timestamp_period_ns);
                    }
                }
                Ok(())
            }
            // A query that has not been written yet is not an error: the seam
            // says the profiler HUD degrades rather than breaks.
            Err(vk::Result::NOT_READY) => {
                out.fill(0);
                Ok(())
            }
            Err(error) => Err(conv::hal_error("vkGetQueryPoolResults", error)),
        }
    }

    pub(super) fn pipeline_statistics_impl(
        &self,
        set: QuerySetHandle,
        first_query: u32,
        out: &mut [crcbl_hal::PipelineStatistics],
    ) -> Result<(), HalError> {
        // Ordered after the submissions that wrote the set, as `query_results`
        // is and for its reasons.
        self.inner.wait_for_query_set(set)?;
        let state = self.inner.state();
        self.inner.retired(&state)?;
        let entry = lookup(&state.query_sets, "query set", set, &self.inner)?;
        if entry.kind != QueryKind::PipelineStatistics {
            return Err(HalError::InvalidDescriptor(format!(
                "pipeline_statistics on a {:?} query set",
                entry.kind
            )));
        }
        let end = first_query as u64 + out.len() as u64;
        if end > u64::from(entry.count) {
            return Err(HalError::InvalidDescriptor(format!(
                "query range {first_query}..{end} exceeds the set's {} queries",
                entry.count
            )));
        }
        let raster = self.read_statistics(entry.raw, entry.statistics, first_query, out.len())?;
        let mesh = match entry.mesh {
            Some((pool, flags)) => self.read_statistics(pool, flags, first_query, out.len())?,
            None => vec![None; out.len()],
        };
        let mesh_pool = entry.mesh.map(|(_, flags)| flags);
        for ((statistics, raster), mesh) in out.iter_mut().zip(raster).zip(mesh) {
            *statistics = crate::statistics::merge(raster, mesh, mesh_pool);
        }
        Ok(())
    }
}

impl DeviceInner {
    /// Waits for every submission that names `set` to finish, so a read of
    /// it is that work's answer. Both query reads start here.
    pub(crate) fn wait_for_query_set(&self, set: QuerySetHandle) -> Result<(), HalError> {
        // **The read is ordered after every submission that named the pool**,
        // as `crcbl-dx12`'s is — its read is a resolve it runs on the queue and
        // waits for. `vkGetQueryPoolResults` is a host read with no queue
        // position, and the specification says what that costs: a query
        // stays available, holding its previous use's value, until a
        // submitted `vkCmdResetQueryPool` actually executes. So a caller
        // running ahead of the GPU — `PassTimers` reading a ring slot whose
        // frame is submitted and not yet executed, which nothing throttles on
        // an offscreen ring — was handed the values of the slot's previous
        // frame, or a mix of those and reset ones when the read raced the
        // reset.
        // Measured on an RX 7900 XTX: a read answered `VK_SUCCESS` and the next
        // one, microseconds later, `VK_NOT_READY`, and the per-pass timings
        // built from such reads came out bimodal, half of them two
        // microseconds long.
        //
        // The wait is taken without the state lock, so other threads keep
        // recording and submitting, and the handle is resolved again after it:
        // a set destroyed meanwhile fails lookup rather than being read.
        let pending = lookup(&self.state().query_sets, "query set", set, self)?.last_submission;
        let semaphores = [self.retire_timeline];
        let values = [pending];
        let wait = vk::SemaphoreWaitInfo::default()
            .semaphores(&semaphores)
            .values(&values);
        // SAFETY: `retire_timeline` is this device's own timeline semaphore,
        // alive for as long as the device, and `pending` is a value a submission
        // already in flight will signal — zero for a pool none has named,
        // which the timeline has reached from creation.
        unsafe { self.raw.wait_semaphores(&wait, u64::MAX) }
            .map_err(|error| conv::hal_error("vkWaitSemaphores", error))?;
        Ok(())
    }
}
