//! What a view is described by: its id, the views it draws in, its
//! effects, its lighting and what its picture holds where no geometry is.

use super::*;

/// How many views one [`ForwardRenderer`] draws at most, the camera
/// [`ForwardRenderer::begin_frame`] opens included.
///
/// The width of
/// [`GpuInstance::HIDDEN_VIEWS_MASK`](crcbl_shaders::mesh::GpuInstance::HIDDEN_VIEWS_MASK),
/// which is where a view's bit lives: an instance record has one bit per view
/// to say it is hidden there, and a ninth view would have no bit to cull on.
pub const MAX_VIEWS: usize = 8;

/// Names one camera a [`ForwardRenderer`] draws.
///
/// [`ViewId::PRIMARY`] is the camera [`ForwardRenderer::begin_frame`] opens and
/// always exists. Every other id comes from [`ForwardRenderer::create_view`]
/// and stays valid until [`ForwardRenderer::destroy_view`] hands it back, after
/// which the renderer may give the same id to the next view it creates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ViewId(pub(super) u8);

impl ViewId {
    /// The camera [`ForwardRenderer::begin_frame`] opens, and the one
    /// [`ForwardRenderer::add_passes`] draws into the caller's target.
    pub const PRIMARY: Self = Self(0);

    /// This view's index: `0` for [`ViewId::PRIMARY`], and below [`MAX_VIEWS`]
    /// for every other.
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    /// The bit of [`GpuInstance::flags`](crcbl_shaders::mesh::GpuInstance::flags)
    /// that hides an instance from this view.
    pub(in crate::forward) const fn hidden_bit(self) -> u32 {
        1 << (mesh::GpuInstance::HIDDEN_VIEWS_SHIFT + self.0 as u32)
    }
}

/// The views an instance is drawn in — see
/// [`ForwardRenderer::set_instance_views`].
///
/// A set of [`ViewId`]s, one bit each. [`ViewMask::ALL`] is what every instance
/// starts with, so a caller that never names a view draws everything in every
/// view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ViewMask(u8);

impl ViewMask {
    /// Every view, including the ones not created yet.
    pub const ALL: Self = Self(u8::MAX);
    /// No view at all: the instance stays resident, and every camera's cull
    /// rejects it before it tests a bound.
    pub const NONE: Self = Self(0);

    /// `view` alone.
    #[must_use]
    pub const fn only(view: ViewId) -> Self {
        Self(1 << view.0)
    }

    /// This set with `view` added.
    #[must_use]
    pub const fn with(self, view: ViewId) -> Self {
        Self(self.0 | (1 << view.0))
    }

    /// This set with `view` taken out.
    #[must_use]
    pub const fn without(self, view: ViewId) -> Self {
        Self(self.0 & !(1 << view.0))
    }

    /// Whether `view` draws an instance carrying this set.
    #[must_use]
    pub const fn contains(self, view: ViewId) -> bool {
        self.0 & (1 << view.0) != 0
    }

    /// The hidden-views bits an instance record carries for this set — its
    /// complement, so [`ViewMask::ALL`] is the all-zero field every record
    /// starts with.
    pub(in crate::forward) const fn hidden_bits(self) -> u32 {
        ((!self.0) as u32) << mesh::GpuInstance::HIDDEN_VIEWS_SHIFT
    }

    /// The set an instance record's hidden-views bits describe.
    pub(in crate::forward) const fn from_flags(flags: u32) -> Self {
        let hidden =
            (flags & mesh::GpuInstance::HIDDEN_VIEWS_MASK) >> mesh::GpuInstance::HIDDEN_VIEWS_SHIFT;
        Self(!(hidden as u8))
    }
}

/// What [`ForwardRenderer::create_view`] builds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewDesc {
    /// The effects this view may draw — intersected, every frame, with what the
    /// frame resolved (see [`ForwardRenderer::resolved_effects`]), so a view
    /// can ask for less than the frame draws and never for more.
    ///
    /// [`RenderEffects::SHADOWS`] is not a view's to take away and is ignored
    /// here: the atlas is drawn once for the frame, and every view samples it
    /// whenever the frame drew it. A [`ViewLighting::Fixed`] view also never
    /// draws [`ViewLighting::SCENE_EFFECTS`], whatever this asks for.
    pub effects: RenderEffects,
    /// What the view's picture holds where no geometry is — see
    /// [`ViewBackground`].
    pub background: ViewBackground,
    /// What lights the view's surfaces — see [`ViewLighting`].
    pub lighting: ViewLighting,
}

impl Default for ViewDesc {
    /// Every effect the frame draws, over the frame's own background, lit by
    /// the frame's own light.
    fn default() -> Self {
        Self {
            effects: RenderEffects::all(),
            background: ViewBackground::Scene,
            lighting: ViewLighting::Scene,
        }
    }
}

impl ViewDesc {
    /// A [`ViewBackground::Transparent`] view with every effect the frame draws
    /// except the ones such a view cannot take, and auto-exposure.
    ///
    /// The two antialiasing tiers are what
    /// [`ForwardRenderer::create_view`] refuses on a transparent view.
    /// [`RenderEffects::AUTO_EXPOSURE`] it would accept, and it is left out
    /// because the meter reads the whole target: the transparent background is
    /// metered as black, so a model filling a quarter of the picture would be
    /// exposed differently from the same model filling half of it. The view
    /// takes the caller's exposure instead — see
    /// [`ForwardRenderer::set_exposure`].
    #[must_use]
    pub const fn transparent() -> Self {
        Self {
            effects: RenderEffects::all().difference(
                ViewBackground::REFUSED_ON_TRANSPARENT.union(RenderEffects::AUTO_EXPOSURE),
            ),
            background: ViewBackground::Transparent,
            lighting: ViewLighting::Scene,
        }
    }
}

/// What lights a view's surfaces — see [`ViewDesc::lighting`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ViewLighting {
    /// The frame's own light: the sun and every light row
    /// [`ForwardRenderer::set_lights`] handed over, the sky's irradiance, the
    /// irradiance probes, the reflections and the fog. What the primary camera
    /// is lit by, and what every view was lit by before this choice existed.
    #[default]
    Scene,
    /// One constant light, whatever the frame is lit by: the key's direction
    /// and colour as the only direct light, its
    /// [`ambient`](DirectionalLight::ambient) as the only diffuse indirect one,
    /// and `environment` as the only thing a reflection sees.
    ///
    /// For a picture that must not change with the world around it, such as a
    /// model rendered into an inventory icon: the same model under the same
    /// fixed light draws the same pixels in a sunlit level and a dark one.
    ///
    /// # What it ignores
    ///
    /// * **The frame's sun and every light row** — a point, spot or rectangle
    ///   light near the view's camera included. The key light is the view's
    ///   one row, which is a choice rather than a limit: an icon's model is
    ///   placed away from the world, so a local light that did reach it would
    ///   be lighting it by accident.
    /// * **Every shadow.** The key light is not occluded — not by the frame's
    ///   cascades, which were fitted to the primary camera and cover whatever
    ///   happens to be there, and not by contact shadows. The view's frame
    ///   block names no shadow map: every atlas rectangle in it is empty, which
    ///   the shaders read as a map never rendered and answer lit. The frame's
    ///   atlas is still drawn and the view's instances may still cast into it;
    ///   see [`ForwardRenderer::set_instance_casts_shadow`].
    /// * **The sky and the irradiance probes**: the view's frame block carries
    ///   no sky rows and an empty probe header, and the view binds a probe
    ///   table of one zeroed row in place of the scene's — to the forward pass,
    ///   the reflection march and the water surface alike — so the diffuse
    ///   ambient is the fill alone and a reflection that finds no geometry
    ///   sees `environment` alone.
    /// * **The air**: [`Self::SCENE_EFFECTS`] are dropped from the view's
    ///   effects whatever [`ViewDesc::effects`] asked for, and the height fog
    ///   is [`Fog::NONE`].
    ///
    /// What it keeps is everything the view's own geometry decides: its
    /// materials and emission, its ambient occlusion, its reflections of
    /// itself, and every effect after the forward pass. The background is
    /// [`ViewDesc::background`]'s, so a view asking for
    /// [`ViewBackground::Scene`] still draws the frame's sky behind a model it
    /// does not light.
    Fixed {
        /// The one direct light, and in its
        /// [`ambient`](DirectionalLight::ambient) the diffuse fill.
        key: DirectionalLight,
        /// The radiance a reflection sees in every direction — a uniform
        /// environment, in linear RGB, that **may exceed 1.0** like the key's
        /// colour. It is what gives a dark glossy surface its sheen: a
        /// near-black dielectric scatters almost none of the key and the fill,
        /// and still reflects this at its `F0`, rising towards grazing angles
        /// by the split-sum Fresnel term — so what the camera sees edge-on
        /// reads brighter than what faces it. A metal reflects it tinted by
        /// its base colour.
        ///
        /// **Specular only.** A uniform environment of radiance `L` would also
        /// reach a diffuse surface, as `π·L` — what [`Self::Scene`] adds for
        /// a uniform [`crate::Sky`] of that radiance — but here that half
        /// is the key's `ambient` and nothing else, so the two are never
        /// summed and the fill means what it meant before this field existed.
        /// A caller who wants the pair to describe one physical environment
        /// sets `ambient` to `π` times this.
        ///
        /// It reaches a surface through the reflection pass, so it needs
        /// [`RenderEffects::REFLECTIONS`] in both the frame's effects and
        /// [`ViewDesc::effects`]; a view drawn without it reflects nothing.
        /// Zero is a view whose reflections find nothing but its own geometry.
        environment: Vec3,
    },
}

impl ViewLighting {
    /// The effects a [`ViewLighting::Fixed`] view never draws, because each
    /// brings the frame's light into it: the froxel volume is lit by the sun
    /// and the scene's lights, and the contact march shadows along the frame's
    /// sun.
    ///
    /// Reflections are not among them. The march's fallback is the probe table
    /// and the sky rows, and a fixed view hands it its own — the zeroed row and
    /// a sky of `environment` in every direction — so what it reflects is the
    /// view's own geometry and the fixed environment.
    pub const SCENE_EFFECTS: RenderEffects =
        RenderEffects::VOLUMETRIC_FOG.union(RenderEffects::CONTACT_SHADOWS);

    /// The effects this lighting takes out of a view's frame.
    pub(in crate::forward) const fn dropped_effects(self) -> RenderEffects {
        match self {
            Self::Scene => RenderEffects::empty(),
            Self::Fixed { .. } => Self::SCENE_EFFECTS,
        }
    }
}

/// What a view's picture holds where no geometry covers a pixel — see
/// [`ViewDesc::background`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ViewBackground {
    /// The frame's own background: the sky where one is set, [`SCENE_CLEAR`]
    /// where none is, and an alpha of one at every pixel. What the primary
    /// camera draws, and what every view drew before this choice existed.
    #[default]
    Scene,
    /// Nothing: the view clears to transparent black, draws no sky, and its
    /// target's alpha is the frame's **coverage** — one where geometry was
    /// drawn and zero where it was not.
    ///
    /// For a picture composited over something else, such as a model rendered
    /// into an icon. The colour is **straight**, not premultiplied, which is
    /// what [`SpriteRenderer`](crate::SpriteRenderer) blends: a covered pixel
    /// holds the colour an opaque view would have drawn there, and a
    /// transparent one holds whatever light the air in front of the far plane
    /// scattered — zero on a frame without volumetric fog — which a
    /// straight-alpha blend weighs by zero.
    ///
    /// # What keeps the alpha, and what cannot
    ///
    /// The forward pass, grass and water write coverage; the volumetric
    /// composite, the reflection composite and the bloom composite carry the
    /// alpha they read; the tonemap writes it into the target. **The two
    /// antialiasing tiers cannot**: each blends a pixel's colour with its
    /// neighbours' across exactly the edges the coverage has, so an edge
    /// pixel would come out mixed with the transparent black beside it — a
    /// premultiplied colour under a straight-alpha consumer, which is a dark
    /// fringe. [`ForwardRenderer::create_view`] refuses a transparent view
    /// whose [`ViewDesc::effects`] name either of them, and
    /// [`ViewDesc::transparent`] is a description it accepts.
    ///
    /// [`render_scale`](ForwardRenderer::render_scale)'s upscale filters on
    /// the same terms and so **does not apply**: a transparent view is drawn at
    /// its target's own extent whatever the scale is.
    ///
    /// Bloom and auto-exposure keep the alpha and change the colour. Bloom's
    /// glow past a silhouette lands on pixels the coverage says are empty and
    /// is dropped with them; auto-exposure meters the background as black —
    /// see [`ViewDesc::transparent`].
    Transparent,
}

impl ViewBackground {
    /// The effects a [`ViewBackground::Transparent`] view is refused with —
    /// see that variant.
    pub const REFUSED_ON_TRANSPARENT: RenderEffects =
        RenderEffects::ANTIALIASING.union(RenderEffects::CMAA2);

    /// Whether this background leaves the target's alpha as coverage.
    pub(in crate::forward) const fn is_transparent(self) -> bool {
        matches!(self, Self::Transparent)
    }
}

/// What one call to [`ForwardRenderer::add_passes_with_views`] draws into.
#[derive(Clone, Copy, Debug)]
pub struct FrameTargets<'v> {
    /// The primary camera's target, imported into the graph the call records
    /// into.
    pub target: ImageId,
    /// That target's extent.
    pub extent: (u32, u32),
    /// The skinning plan whose dispatch the frame records, or `None` for a
    /// frame that skins nothing — see
    /// [`ForwardRenderer::add_skinned_passes`].
    pub skinning: Option<&'v Skinning>,
    /// Every secondary view the frame draws, each into its own target.
    pub views: &'v [ViewTarget],
}

impl<'v> FrameTargets<'v> {
    /// The primary camera alone, into `target`.
    #[must_use]
    pub const fn primary(
        target: ImageId,
        extent: (u32, u32),
        skinning: Option<&'v Skinning>,
    ) -> Self {
        Self {
            target,
            extent,
            skinning,
            views: &[],
        }
    }
}

/// Where one secondary view's frame goes — see
/// [`ForwardRenderer::add_passes_with_views`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewTarget {
    /// The view to draw. Never [`ViewId::PRIMARY`], whose target is the one the
    /// call itself takes.
    pub view: ViewId,
    /// The image the view's frame ends in, imported into the same graph.
    pub target: ImageId,
    /// That image's extent, which the view's internal frame is sized from
    /// exactly as the primary's is sized from its own.
    pub extent: (u32, u32),
}
