//! What a device was not granted, refused before D3D12 is asked for it.
//!
//! D3D12 has no `pEnabledFeatures`: an `ID3D12Device` accepts wireframe fill,
//! depth clamping and the rest whether or not the caller asked for them, so
//! the grant ([`DeviceDesc::granted`](crcbl_hal::DeviceDesc::granted)) is held
//! here or nowhere. Each check is a pure function over the descriptor and the
//! granted [`Features`], so it is tested on any host, and each refusal is
//! [`HalError::Unsupported`]: the descriptor has no field to correct.

use crcbl_hal::{
    BackendKind, DeviceCaps, Features, HalError, PolygonMode, PrimitiveState, QueryKind,
    SamplerDesc,
};

fn refused(what: &'static str) -> HalError {
    HalError::Unsupported {
        backend: BackendKind::Dx12,
        what,
    }
}

/// The rasteriser state a graphics and a mesh pipeline share.
///
/// # Errors
///
/// [`HalError::Unsupported`] for [`PolygonMode::Line`] or depth clamping the
/// device was not granted.
pub(crate) fn check_primitive(
    primitive: PrimitiveState,
    features: Features,
) -> Result<(), HalError> {
    if primitive.polygon_mode == PolygonMode::Line
        && !features.contains(Features::POLYGON_MODE_LINE)
    {
        return Err(refused(
            "PolygonMode::Line on a device opened without Features::POLYGON_MODE_LINE",
        ));
    }
    if primitive.depth_clamp && !features.contains(Features::DEPTH_CLAMP) {
        return Err(refused(
            "depth clamping on a device opened without Features::DEPTH_CLAMP",
        ));
    }
    Ok(())
}

/// A sampler's anisotropy, in the order `crcbl-vk` asks: the floor, then the
/// grant, then the ceiling. A device without the grant reports a ceiling of
/// 1.0, so asking the ceiling first would call every anisotropic request a
/// bad descriptor.
///
/// # Errors
///
/// [`HalError::InvalidDescriptor`] for a value below 1.0 or, on a device that
/// has the feature, above its ceiling; [`HalError::Unsupported`] for
/// anisotropy the device was not granted.
pub(crate) fn check_sampler(desc: &SamplerDesc<'_>, caps: &DeviceCaps) -> Result<(), HalError> {
    desc.check_anisotropy_floor()?;
    if desc.anisotropy > 1.0 && !caps.features.contains(Features::SAMPLER_ANISOTROPY) {
        return Err(refused(
            "anisotropic sampling on a device opened without Features::SAMPLER_ANISOTROPY",
        ));
    }
    desc.check_anisotropy_ceiling(&caps.limits)
}

/// A query set's kind.
///
/// # Errors
///
/// [`HalError::Unsupported`] for occlusion, which the seam has no verb for
/// (see [`QueryKind::check_supported`]), and for timestamp or
/// pipeline-statistics queries the device was not granted.
pub(crate) fn check_query_set(kind: QueryKind, features: Features) -> Result<(), HalError> {
    kind.check_supported(BackendKind::Dx12)?;
    match kind {
        QueryKind::Timestamp if !features.contains(Features::TIMESTAMP_QUERY) => Err(refused(
            "timestamp queries on a device opened without Features::TIMESTAMP_QUERY",
        )),
        QueryKind::PipelineStatistics
            if !features.contains(Features::PIPELINE_STATISTICS_QUERY) =>
        {
            Err(refused(
                "pipeline-statistics queries on a device opened without \
                 Features::PIPELINE_STATISTICS_QUERY",
            ))
        }
        QueryKind::Timestamp | QueryKind::PipelineStatistics | QueryKind::Occlusion => Ok(()),
    }
}

/// The stages of a mesh pipeline, `task` saying whether it has a task stage.
///
/// # Errors
///
/// [`HalError::Unsupported`] for a mesh pipeline without the mesh grant, or a
/// task stage without the task grant.
pub(crate) fn check_mesh_stages(task: bool, features: Features) -> Result<(), HalError> {
    if !features.contains(Features::MESH_SHADER) {
        return Err(refused(
            "mesh shading on a device opened without Features::MESH_SHADER",
        ));
    }
    if task && !features.contains(Features::TASK_SHADER) {
        return Err(refused(
            "a task stage on a device opened without Features::TASK_SHADER",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crcbl_hal::Limits;

    use super::*;

    /// Holds a refusal to the variant a caller matches on, and to naming the
    /// grant that was withheld.
    #[track_caller]
    fn assert_refused(result: Result<(), HalError>, names: &str) {
        match result {
            Err(HalError::Unsupported {
                backend: BackendKind::Dx12,
                what,
            }) => assert!(what.contains(names), "{what} does not name {names}"),
            other => panic!("expected the {names} refusal, got {other:?}"),
        }
    }

    #[test]
    fn wireframe_is_refused_only_where_it_was_not_granted() {
        let lines = PrimitiveState {
            polygon_mode: PolygonMode::Line,
            ..PrimitiveState::default()
        };
        check_primitive(lines, Features::POLYGON_MODE_LINE).expect("granted");
        check_primitive(PrimitiveState::default(), Features::empty()).expect("not asked for");
        assert_refused(
            check_primitive(lines, Features::all() - Features::POLYGON_MODE_LINE),
            "POLYGON_MODE_LINE",
        );
    }

    #[test]
    fn depth_clamp_is_refused_only_where_it_was_not_granted() {
        let clamped = PrimitiveState {
            depth_clamp: true,
            ..PrimitiveState::default()
        };
        check_primitive(clamped, Features::DEPTH_CLAMP).expect("granted");
        check_primitive(PrimitiveState::default(), Features::empty()).expect("not asked for");
        assert_refused(
            check_primitive(clamped, Features::all() - Features::DEPTH_CLAMP),
            "DEPTH_CLAMP",
        );
    }

    #[test]
    fn anisotropy_is_unsupported_without_the_grant_and_invalid_past_its_ceiling() {
        let sampler = |anisotropy| SamplerDesc {
            anisotropy,
            ..SamplerDesc::default()
        };
        let caps = |features, max_sampler_anisotropy| DeviceCaps {
            features,
            limits: Limits {
                max_sampler_anisotropy,
                ..Limits::desktop()
            },
        };
        let granted = caps(Features::SAMPLER_ANISOTROPY, 16.0);
        // What `adapter::limits_of` reports without the grant.
        let withheld = caps(Features::empty(), 1.0);

        check_sampler(&sampler(16.0), &granted).expect("granted, at the ceiling");
        check_sampler(&sampler(1.0), &withheld).expect("not asked for");
        assert_refused(
            check_sampler(&sampler(2.0), &withheld),
            "SAMPLER_ANISOTROPY",
        );
        for (anisotropy, caps) in [
            (17.0, &granted),
            (0.5, &granted),
            (0.5, &withheld),
            (f32::NAN, &granted),
            (f32::NAN, &withheld),
        ] {
            let result = check_sampler(&sampler(anisotropy), caps);
            assert!(
                matches!(result, Err(HalError::InvalidDescriptor(_))),
                "{anisotropy}: {result:?}"
            );
        }
    }

    #[test]
    fn timestamp_queries_are_refused_only_where_they_were_not_granted() {
        check_query_set(QueryKind::Timestamp, Features::TIMESTAMP_QUERY).expect("granted");
        check_query_set(
            QueryKind::PipelineStatistics,
            Features::PIPELINE_STATISTICS_QUERY,
        )
        .expect("not asked for");
        assert_refused(
            check_query_set(
                QueryKind::Timestamp,
                Features::all() - Features::TIMESTAMP_QUERY,
            ),
            "TIMESTAMP_QUERY",
        );
    }

    #[test]
    fn statistics_queries_are_refused_only_where_they_were_not_granted() {
        check_query_set(
            QueryKind::PipelineStatistics,
            Features::PIPELINE_STATISTICS_QUERY,
        )
        .expect("granted");
        check_query_set(QueryKind::Timestamp, Features::TIMESTAMP_QUERY).expect("not asked for");
        assert_refused(
            check_query_set(
                QueryKind::PipelineStatistics,
                Features::all() - Features::PIPELINE_STATISTICS_QUERY,
            ),
            "PIPELINE_STATISTICS_QUERY",
        );
    }

    #[test]
    fn mesh_pipelines_are_refused_without_the_mesh_grant() {
        check_mesh_stages(false, Features::MESH_SHADER).expect("granted");
        assert_refused(
            check_mesh_stages(false, Features::all() - Features::MESH_SHADER),
            "MESH_SHADER",
        );
    }

    #[test]
    fn a_task_stage_is_refused_without_the_task_grant() {
        check_mesh_stages(true, Features::MESH_SHADER | Features::TASK_SHADER).expect("granted");
        check_mesh_stages(false, Features::MESH_SHADER).expect("not asked for");
        assert_refused(
            check_mesh_stages(true, Features::MESH_SHADER),
            "TASK_SHADER",
        );
    }
}
