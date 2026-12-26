//! Query sets and their results on the null device.

use super::*;

impl NullDevice {
    pub(super) fn create_query_set_impl(
        &self,
        desc: &QuerySetDesc<'_>,
    ) -> Result<QuerySetHandle, HalError> {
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

    pub(super) fn query_results_impl(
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
}
