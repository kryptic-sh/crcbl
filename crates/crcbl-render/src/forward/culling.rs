//! The occlusion, skinning and point-face culling switches and their read-back.

use super::*;

impl ForwardRenderer {
    /// Asks every camera's cull to drop what is hidden or too small to see —
    /// topic 03 §3.3's occlusion cull and its
    /// small-feature test. See [`crate::occlusion_cull`].
    ///
    /// [`OcclusionCulling::occlusion`] **changes no pixel**: the first phase
    /// guesses from the previous frame's depth, the second tests every rejected
    /// instance against this frame's, and only the second's rejections are
    /// dropped. [`OcclusionCulling::small_feature_pixels`] does change pixels,
    /// and is off unless a threshold is named.
    ///
    /// Taken from the next [`begin_frame`](Self::begin_frame), and combined with
    /// the `r_occlusion_cull` and `r_small_feature_px` console switches — either
    /// side turning a cull on turns it on. A wireframe frame culls by the frustum
    /// alone, because a wireframe shows the edges a depth test would hide.
    pub fn set_occlusion_culling(&mut self, culling: OcclusionCulling) {
        self.occlusion_culling = culling;
    }

    /// Whether a skinned frame skips the dispatch of a region nothing this
    /// frame can draw — **on** by default.
    ///
    /// A region is skipped only when every object drawn out of it carries a
    /// [`SkinnedInstanceDesc::bounds`] box, and that box is outside the camera
    /// of every view the frame records and outside every shadow cull it
    /// redraws — a map the cadence holds draws nothing this frame — and every
    /// cull the probe updater draws through with shadows off.
    /// An object with no box keeps its region dispatched, and so does a region
    /// no object is drawn out of. The host asks the device cull's question with
    /// slack in the safe direction, so a skipped object is one no cull draws.
    ///
    /// **An object that comes back into view is at rest for one frame**: its
    /// region's halves hold the poses of the last frame that skinned it, so the
    /// frame it returns on writes its current half into both base lanes, as an
    /// object's first frame out of a region does. Its own travel is still
    /// reported. [`skinned_regions_skipped`](Self::skinned_regions_skipped)
    /// says how many regions a frame skipped.
    ///
    /// **Off is the opt-out for a caller that reads a region back**: a skipped
    /// region's halves keep an older pose, which nothing in this renderer reads,
    /// and which a readback of [`vertex_buffer`](Self::vertex_buffer) would. It
    /// is also the other half of a price. Both settings draw the same colour;
    /// the motion target differs on the frame a skipped object returns, which
    /// reads no deformation motion with the cull on and the motion its pose
    /// made since the frame before with it off.
    ///
    /// Read by the next call that records a frame's passes —
    /// [`add_skinned_passes`](Self::add_skinned_passes),
    /// [`add_skinned_passes_with_overlay`](Self::add_skinned_passes_with_overlay)
    /// or [`add_passes_with_views`](Self::add_passes_with_views) — and moot for
    /// one handed no [`Skinning`].
    pub fn set_skinning_culls(&mut self, on: bool) {
        self.skinning_culls = on;
    }

    /// Whether a point light's shadow cull tags each caster with the faces of
    /// its cube it reaches, so each face draws only those — **on** by default.
    ///
    /// Off is the cull this replaced: one test against the light's box, and
    /// every caster in it drawn into all six faces for the rasteriser to clip.
    /// The two write the same atlas, texel for texel — the six faces' pyramids
    /// tile the box, so a caster a face drops has no texel in that face's tile —
    /// and the switch exists so a test can hold them against each other and a
    /// price can be read off both.
    pub fn set_point_face_culls(&mut self, on: bool) {
        self.shadow.point_face_culls = on;
    }

    /// What [`set_occlusion_culling`](Self::set_occlusion_culling) last asked
    /// for, before the console switches and the wireframe are applied.
    #[must_use]
    pub const fn occlusion_culling(&self) -> OcclusionCulling {
        self.occlusion_culling
    }

    /// The culls the next frame runs: [`occlusion_culling`](Self::occlusion_culling)
    /// with the console switches applied, and nothing on a wireframe frame.
    #[must_use]
    pub fn resolved_occlusion_culling(&self) -> OcclusionCulling {
        if self.wireframe_on {
            return OcclusionCulling::OFF;
        }
        let console_pixels = crate::occlusion_cull::r_small_feature_px.get_f32();
        OcclusionCulling {
            occlusion: self.occlusion_culling.occlusion
                || crate::occlusion_cull::r_occlusion_cull.get_bool(),
            small_feature_pixels: self
                .occlusion_culling
                .small_feature_pixels
                .or((console_pixels > 0.0).then_some(console_pixels)),
        }
    }
}
