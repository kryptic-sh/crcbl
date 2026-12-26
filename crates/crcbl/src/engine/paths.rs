//! The forced geometry and binding selectors, and the rows a debug panel prints.

use super::*;

/// Geometry execution requests and binding capability ceilings for a run.
///
/// Callers pass explicit geometry to `ForwardRenderer::with_scene_on_path`;
/// unsupported paths fail construction. With no request, use the device's
/// preferred geometry path. Binding only limits negotiated capabilities and
/// does not select a binding implementation in the forward renderer.
///
/// `docs/samples.md` rule 12's "a flag forces a lesser one" is what asks
/// for this, and the flags themselves are [`crate::args::geometry_from_name`]
/// and [`crate::args::binding_from_name`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ForcedPaths {
    /// The exact geometry path, or `None` for the device performance preference.
    pub geometry: Option<GeometryPath>,
    /// The binding capability ceiling; not a renderer implementation request.
    pub binding: Option<BindingModel>,
}

impl ForcedPaths {
    /// Optional feature ceiling for backends that negotiate device features.
    ///
    /// This does not enforce geometry selection: callers must also pass the
    /// exact geometry request to the renderer, including on native backends.
    ///
    /// Starts from [`GpuContextDesc::default`]'s optional set — the one every
    /// sample opens with — and removes the flags whose presence would select
    /// something better than the forced value.
    ///
    /// **Subtraction rather than a hand-written set per path.** A path's inputs
    /// are [`GeometryPath::INPUTS`] and [`BindingModel::INPUTS`], and the set to
    /// remove is derived from them below, so a selector that grows a flag does
    /// not leave a second table behind still naming the old ones. This used to
    /// be written out in each sample that takes the flag, which gave a new path
    /// four chances to reach three of them and force the wrong one while
    /// reporting it as forced.
    #[must_use]
    pub fn optional_features(self) -> Features {
        // `TASK_SHADER` is not in the default set and is added here: it is what
        // `ForwardRenderer` builds the meshlet path's amplification stage from,
        // so a mesh device without it culls no clusters — and a sample that
        // takes this flag is a sample about what the device did, which makes
        // "the best path, completely" the right thing to ask for.
        let mut features = GpuContextDesc::default().optional_features | Features::TASK_SHADER;
        match self.geometry {
            None | Some(GeometryPath::MeshShader) => {}
            Some(GeometryPath::IndirectCount) => {
                features.remove(Features::MESH_SHADER | Features::TASK_SHADER);
            }
            Some(GeometryPath::IndirectPerBatch) => {
                features.remove(
                    Features::MESH_SHADER | Features::TASK_SHADER | Features::DRAW_INDIRECT_COUNT,
                );
            }
        }
        match self.binding {
            None | Some(BindingModel::Bindless) => {}
            Some(BindingModel::ArrayPages) => features.remove(Features::DESCRIPTOR_INDEXING),
        }
        features
    }
}

/// The three selector rows every sample's `paths` debug section opens with.
///
/// The capabilities plan's (`docs/backends.md`) selectors, as a value rather
/// than as a log line, so the debug panel, the headless summary and the golden
/// suites all read the same answer. A sample owns the rows that follow these
/// three — its ray-tracing note, its effect set, `apps/lantern`'s second camera
/// — and delegates the opening three here, because what they say and how a
/// forced one is marked is the engine's fact and was seven copies of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DevicePathRows {
    /// The path the renderer's submission tail actually takes.
    pub geometry: GeometryPath,
    /// How the fragment stage addresses the base-colour page.
    pub binding: BindingModel,
    /// How indirect lighting is resolved.
    pub lighting: LightingPath,
    /// What the run asked to be held down. [`ForcedPaths::default`] for a
    /// sample with no such flag, which marks nothing.
    pub forced: ForcedPaths,
}

impl DevicePathRows {
    /// The three selectors and what the run held down, in one value.
    ///
    /// Positional because the three are distinct types: a call that swapped two
    /// of them does not compile, which is what makes the order safe to fix here
    /// rather than at every sample's `debug_section`.
    #[must_use]
    pub const fn new(
        geometry: GeometryPath,
        binding: BindingModel,
        lighting: LightingPath,
        forced: ForcedPaths,
    ) -> Self {
        Self {
            geometry,
            binding,
            lighting,
            forced,
        }
    }

    /// Writes `geometry`, `binding` and `lighting` into `section`, in that
    /// order. Binding requests name their capability ceiling separately from
    /// actual binding; they do not promise a renderer implementation.
    ///
    /// A forced geometry selector is spelled `"MeshShader (forced)"` rather than
    /// `"MeshShader"`, which is the difference between "this machine is like
    /// that" and "this run made it like that" — a report without it is one a
    /// reader cannot act on, and it is the distinction rule 12's flag exists to
    /// make.
    pub fn write(&self, section: &mut crcbl_ui::DebugSection) {
        fn row(selected: impl core::fmt::Debug, forced: bool) -> String {
            if forced {
                format!("{selected:?} (forced)")
            } else {
                format!("{selected:?}")
            }
        }
        section.row_str(
            "geometry",
            &row(self.geometry, self.forced.geometry.is_some()),
        );
        let binding = match self.forced.binding {
            Some(ceiling) => format!("{:?} (requested ceiling: {ceiling:?})", self.binding),
            None => format!("{:?}", self.binding),
        };
        section.row_str("binding", &binding);
        // No third field on [`ForcedPaths`]: nothing withholds a feature that
        // would select a lesser lighting path, so this row is never marked.
        section.row("lighting", format_args!("{:?}", self.lighting));
    }
}
