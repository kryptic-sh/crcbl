//! Which shadow filter samples the atlas, and the split-screen seam that
//! compares two of them in one frame.

crcbl_console::convar! {
    /// Which shadow filter runs: `pcss` ships, `disc` drops the blocker search,
    /// `box` is the 3×3.
    pub static r_shadow_filter: &'static str one_of ["pcss", "disc", "box"] = "pcss";
}

crcbl_console::convar! {
    /// Compare the console's shadow filter against the shipped one: seam at 0..1.
    pub static r_shadow_split: f32 in 0.0 ..= 1.0 = 0.0;
}

/// The shadow filter a fragment runs — the shadow filter ladder
/// (`docs/rendering.md`), with every rung of it still in the tree.
///
/// **A uniform lane and not a pipeline**, which is what separates this from
/// `crate::ssao`'s `Technique`: the occlusion gather is a full-screen pass and
/// two of them are two shaders, where this is a branch inside a *scene* draw.
/// `crate::split`'s header is where the consequence is argued — a scene pass
/// cannot record itself twice under a scissor without drawing every triangle
/// twice, so the seam rides in the frame block and `mesh.slang`'s
/// `shadow_filter_mode` picks a side per fragment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    /// The blocker search sizes the sun's disc per fragment and the punctual
    /// maps take it at its fixed reach: the ninth, tenth and eleventh decisions
    /// together. **What ships**, and what every golden was blessed under.
    Pcss,
    /// The same rotated disc at the fixed reach for the sun as well, so no
    /// blocker search runs and no penumbra widens with its caster's height: the
    /// ninth and eleventh decisions without the tenth.
    Disc,
    /// The 3×3 hardware-PCF box the ninth decision replaced.
    Box,
}

impl Filter {
    /// Every shadow filter, from cheapest to highest quality.
    pub const ALL: [Self; 3] = [Self::Box, Self::Disc, Self::Pcss];

    /// The name [`r_shadow_filter`] holds for this one.
    ///
    /// The `convar!` needs literals, so the names are written twice — three
    /// times counting `mesh.slang`'s constants — and this module's
    /// `the_variable_names_are_the_filters_labels` is what holds this copy to
    /// the other two.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pcss => "pcss",
            Self::Disc => "disc",
            Self::Box => "box",
        }
    }

    /// The value `mesh.slang` compares against, which is this filter's place in
    /// [`crcbl_shaders::mesh::SHADOW_FILTERS`].
    ///
    /// Derived from the list rather than written down, so a filter inserted in
    /// the middle of it renumbers here rather than silently selecting its
    /// neighbour.
    #[must_use]
    pub fn mode(self) -> u32 {
        let at = crcbl_shaders::mesh::SHADOW_FILTERS
            .iter()
            .position(|label| *label == self.label())
            // Unreachable while `the_variable_names_are_the_filters_labels`
            // passes: that test is what holds the two lists to one set of
            // names. Zero is what ships, which is the answer a caller would
            // rather have than a panic in a frame.
            .unwrap_or(0);
        u32::try_from(at).unwrap_or(0)
    }

    /// The filter `name` names, or [`None`] for a name outside the set.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        FILTERS.into_iter().find(|filter| filter.label() == name)
    }
}

/// The order [`r_shadow_filter`] declares its names in.
///
/// `crate::ssao`'s `TECHNIQUES` has the same shape for the same reason: the
/// macro takes literals, so the names exist twice.
/// `the_variable_names_are_the_filters_labels` holds this order to the convar
/// and shader orders.
pub(super) const FILTERS: [Filter; 3] = [Filter::Pcss, Filter::Disc, Filter::Box];

/// [`r_shadow_filter`] as the near side of the seam wants it.
#[must_use]
pub fn filter() -> Filter {
    Filter::from_name(r_shadow_filter.get_enum()).unwrap_or(Filter::Pcss)
}

/// The filter the engine ships, for the other side of the seam.
///
/// `crate::ssao`'s `shipped_technique` exactly: read off the variable's own
/// declared default rather than written down, so the far side follows a default
/// that moves and the comparison is never a configuration against itself.
#[must_use]
pub fn shipped_filter() -> Filter {
    match r_shadow_filter.default() {
        crcbl_console::Value::Enum(name) => Filter::from_name(name).unwrap_or(Filter::Pcss),
        // Unreachable by construction: `convar!` builds an enum cell and its
        // default together. This is what a `match` needs.
        _ => Filter::Pcss,
    }
}

/// [`r_shadow_split`] as `crate::split::halves` wants it, or `None` for a
/// frame comparing nothing.
///
/// `crate::ssao`'s `split_at` rule: **zero is off and is the default**, so a
/// frame nobody has touched the console on draws one filter everywhere — a
/// comparison is something a person asks for, and every golden in this
/// workspace was blessed without one. `halves` refuses a seam at either edge
/// anyway, so this is the readable spelling of a rule that holds whatever
/// reaches it.
#[must_use]
pub fn split_at() -> Option<f32> {
    let at = r_shadow_split.get_f32();
    (at > 0.0 && at < 1.0).then_some(at)
}

/// The lock [`r_shadow_filter`], [`r_shadow_split`], [`super::r_shadow_bias`] and
/// [`super::r_shadow_normal_offset`] are moved under.
///
/// **In this module rather than beside the test that takes it**, on
/// `crate::ssao::TECHNIQUE_SWITCH`'s terms exactly: two files move these
/// variables — this module's own tests and `crate::forward`'s
/// `shadow_filter_switch` — and a `cargo test` run shares one process between
/// them, so a variable one left moved is a frame the other did not ask for.
///
/// **One lock for the four variables**, unlike the occlusion chain's, because
/// they are read into two rows of one block: a test that moved the filter while
/// another moved the seam would be reading a lane neither of them wrote, and the
/// bias pair's row is rebuilt by [`super::Cascades::params`] beside it.
///
/// **Last in the lock order**, after `crate::ssao::TECHNIQUE_SWITCH`. A test
/// that takes it with the others takes it after all of them, so there is no
/// cycle to have.
#[cfg(test)]
pub static FILTER_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());
