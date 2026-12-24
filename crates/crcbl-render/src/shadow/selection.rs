//! Which punctual lights hold the shadow atlas's tiles, and how large each
//! tile is.

use super::{
    AtlasAllocator, CASCADES, LIGHT_SLOTS, LIGHT_TILES, MAX_SPOT_HALF_ANGLE, TILE_LEVELS, TILES,
    Tile, TileRect, light_tile, tile_span,
};
use crate::camera::Camera;
use crate::light::Light;

/// Whether a light can be given tiles at all.
///
/// Split out so the reason a light was refused is one predicate rather than a
/// condition buried in a fold: a zero radius has no frustum, a non-finite
/// position has no view, a cone at or past [`MAX_SPOT_HALF_ANGLE`] has no
/// projection, a **fill** light was asked not to occlude, and an area light has
/// no single view a map could be rendered from. All of them light without
/// occluding.
///
/// The fill test is the leading one and covers every kind, and it is the only
/// thing standing between a fill point light or spot and a tile: every variant
/// carries [`fill`](crate::PointLight::fill) now, and the arms below judge a
/// light by its shape alone. Delete the test and
/// `a_fill_light_is_refused_a_tile_where_the_same_light_takes_one` goes red,
/// which is what the flag's shadow half is asserted by. The `Rect` arm refuses
/// a rectangle regardless, so on that kind alone the test still decides
/// nothing.
///
/// What *is* enforced is that this function is the only thing that hands a
/// light a tile, so a fill light's row carries `NO_SHADOW_TILE` and
/// `mesh.slang` needs no test of its own for the shadow — only for the
/// specular, which is the flag's other half and is enforced there.
fn can_be_shadowed(light: &Light) -> bool {
    if light.is_fill() {
        return false;
    }
    match light {
        Light::Point(point) => point.radius > 0.0 && point.position.is_finite(),
        Light::Spot(spot) => {
            spot.radius > 0.0
                && spot.direction.normalize_or_zero().length_squared() > 0.0
                && spot.position.is_finite()
                && spot.outer_angle.max(spot.inner_angle) < MAX_SPOT_HALF_ANGLE
        }
        // A rectangle radiates from a surface rather than from a point, so
        // there is no single centre of projection a shadow map could be
        // rendered from. An area light's shadow is a rung of its own, and
        // `docs/backlog/rendering-area-light-gaps.md` records that it is not
        // built.
        Light::Rect(_) => false,
    }
}

/// How wide a light's shadow map is in the world, at the far end of the frustum
/// it is rendered with.
///
/// **The map's own footprint, not the light's sphere**, and the difference is
/// the whole reason this is a function rather than `2 * radius`: a spot's map
/// covers its cone and a point light's face covers a right angle, so two lights
/// of one radius spread their texels over world regions that differ by
/// `tan(outer)`. A narrow cone already has fine texels at the size it was given,
/// and judging it by its sphere would demote it for being narrow.
///
/// A rectangle has no map — [`can_be_shadowed`] refuses it one — so it has no
/// footprint either, and the zero it answers with is what
/// [`tile_span`] answers for the same light and for the same reason.
pub(super) fn map_extent(light: &Light) -> f32 {
    match light {
        // A cube face is a 90° frustum, so its half-angle's tangent is one and
        // the far face is exactly the light's diameter across. `point_matrix`
        // is where that right angle is built.
        Light::Point(point) => 2.0 * point.radius,
        Light::Spot(spot) => {
            // The widened angle `spot_matrix` projects with, not the field as
            // it arrived: `Light::row` widens an outer angle narrower than the
            // inner one, and a footprint taken from the narrower of the two
            // would describe a map nothing renders.
            let outer = spot.outer_angle.max(spot.inner_angle);
            2.0 * spot.radius * outer.tan()
        }
        Light::Rect(_) => 0.0,
    }
}

/// How much of the frame's **height** a light's shadow map covers on screen.
///
/// Topic 18's rule — "projected screen influence", the metric family
/// topic 25's level selection uses — with the two refinements this
/// module's priority rung needed to make one number answer two questions:
///
/// * **[`map_extent`] rather than the sphere's diameter**, so the number is
///   about the map rather than about the light. What decides both which lights
///   deserve a tile and how large that tile should be is how many texels a map
///   delivers per pixel of what it covers, and a spot's map covers its cone.
/// * **A fraction of the frame rather than a count of pixels**, which makes it
///   independent of the viewport: the projection's own scale over the distance
///   to the light, with no viewport height in it at all. A scene therefore
///   allocates the same tiles at 256×192 as at 1920×1080, which is what makes a
///   golden at the small extent evidence about the large one.
///
/// **An orthographic camera has no distance falloff**, so its coverage is the
/// footprint over the visible height and nothing else —
/// [`Projection::pixels_per_unit`](crate::camera::Projection::pixels_per_unit)
/// at a height of one is exactly that scale for both variants, and the divide
/// is what only a perspective camera takes. The distance is floored so a light
/// the eye is standing inside is the most important light there is rather than
/// an infinity.
pub(super) fn coverage(light: &Light, camera: &Camera) -> f32 {
    let scale = camera.projection.pixels_per_unit(1.0);
    let extent = map_extent(light);
    if camera.projection.is_orthographic() {
        return extent * scale;
    }
    let (position, _) = light.sphere();
    extent * scale / camera.eye.distance(position).max(1e-4)
}

/// How much better a challenger must be before it takes a tile off the light
/// holding it.
///
/// The selection's hysteresis, and it is owed for the reason
/// topic 25's was: two lights either side of the cutoff would
/// otherwise swap tiles whenever the camera drifts, and a shadow appearing and
/// disappearing frame to frame is far worse than the wrong one of two being
/// shadowed. Applied as a bonus on the incumbent's score, which is the same
/// shape as `ForwardRenderer::lod_hold_ratio` — a level is held until the error
/// clearly drops.
pub(super) const HOLD_RATIO: f32 = 1.25;

/// The [`coverage`] at which a light's map is worth a whole root cell, and
/// therefore the top of the ladder [`tile_level`] walks.
///
/// # The ladder halves with the tile, which is why one number sets it
///
/// A level of the quadtree is a halving of the tile's side, so the coverage that
/// earns it halves too: a map covering half as much of the frame delivers the
/// same texels per pixel at half the side. Every threshold below the first is
/// therefore this over a power of two, and there is one number here rather than
/// [`TILE_LEVELS`] of them.
///
/// # What the number is, and what it is not
///
/// **It is the conservative end of a sweep, set by the fixtures that must not
/// move.** Read as texels per pixel it is generous: a quarter of a 1080-pixel
/// frame is 270 pixels of footprint against a whole cell's [`super::TILE`] texels, so
/// the shipped anchor hands a light nearly three shadow texels for every screen
/// pixel its map covers. The parameter-free rule is one texel per pixel, which
/// is where a map stops being oversampled — a light keeps a whole cell only
/// while its footprint spans more than half [`super::TILE`] pixels of the frame, so the
/// anchor would have to be that over the frame's height and would *rise* as the
/// frame shrinks. At the 256×192 every golden in this tree is blessed at, it
/// demotes every punctual light in the tree, `apps/lantern`'s pair included.
/// Shipping it is a re-bless of every punctual shadow golden, which is a
/// measurement rung rather than this one
/// (`docs/backlog/rendering-shadow-atlas-gaps.md`).
///
/// Measured against the tree's own fixtures, as this metric is independent of
/// the extent they are rendered at:
///
/// | Fixture                              | Coverage | Level here |
/// | ------------------------------------ | -------- | ---------- |
/// | `Scene::PointShadow`'s lamp          | 3.06     | 0          |
/// | `Scene::SpotShadow`'s cone           | 1.41     | 0          |
/// | `apps/lantern`'s lamp, worst of orbit | 1.06     | 0          |
/// | `apps/lantern`'s corner spot         | 0.37     | 0          |
///
/// The corner spot is the one that binds: at this anchor it clears a whole cell
/// by half as much again, and at an anchor of 0.375 it would not. Nothing in the
/// tree sits inside the band [`LEVEL_HOLD_RATIO`] opens under it.
pub(super) const WHOLE_CELL_COVERAGE: f32 = 0.25;

/// How far a light's [`coverage`] must fall below the threshold that earned it
/// its tile before the tile halves.
///
/// Topic 25's "switch-up and switch-down differ", at this module's
/// other boundary: without a band a light drifting along a threshold halves and
/// doubles its map every frame, and a shadow whose resolution flickers is worse
/// than one that is a size too small. A ratio rather than an offset because the
/// thresholds are a geometric ladder — a fixed offset is most of the bottom rung
/// and none of the top.
///
/// The same fifth of the budget `ForwardRenderer::lod_hold_ratio` opens for the
/// same reason, and it is deliberately the same number: the two bands are one
/// rule about one kind of flicker, and a reader who has understood one has
/// understood the other.
pub(super) const LEVEL_HOLD_RATIO: f32 = 0.8;

/// The [`coverage`] a map must reach to be worth level `level`.
///
/// [`WHOLE_CELL_COVERAGE`] halved once per level, so the ladder's steps are the
/// quadtree's own. The coarsest level has no threshold — every eligible light
/// gets at least [`super::MIN_TILE`] — and asking for one past the ladder answers with
/// a coverage nothing reaches rather than with a level nothing can allocate.
pub(super) fn level_threshold(level: usize) -> f32 {
    if level + 1 >= TILE_LEVELS {
        return 0.0;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "the guard above bounds the shift by TILE_LEVELS"
    )]
    let halvings = (1u32 << level) as f32;
    WHOLE_CELL_COVERAGE / halvings
}

/// Which of [`TILE_LEVELS`] tile sizes a map of `coverage` earns, given the
/// level it held last frame.
///
/// Topic 45's priority rung: a near, large light takes a whole
/// cell and a far or narrow one takes a halving of it. `previous` is the level
/// this light held last frame, or [`None`] for a light that held none — and a
/// light with no history starts at the coarsest level and climbs, which is
/// exactly the answer the ladder gives with no band at all. That is the property
/// `a_light_with_no_history_lands_where_the_sharp_ladder_puts_it` reads back.
///
/// The two walks are the band: a tile grows only once the coverage reaches the
/// finer level's threshold outright, and shrinks only once it falls
/// [`LEVEL_HOLD_RATIO`] below the one it holds. Between them the previous answer
/// stands, which is the whole of the hysteresis.
pub(super) fn tile_level(coverage: f32, previous: Option<usize>) -> usize {
    let mut level = previous.unwrap_or(TILE_LEVELS - 1).min(TILE_LEVELS - 1);
    while level > 0 && coverage >= level_threshold(level - 1) {
        level -= 1;
    }
    while level + 1 < TILE_LEVELS && coverage < level_threshold(level) * LEVEL_HOLD_RATIO {
        level += 1;
    }
    level
}

/// Whether `span` tiles from `base` are inside the light region and all free.
///
/// A function rather than a closure inside [`Selection::update`]'s loop, because
/// the loop takes `used` mutably as soon as it has an answer.
fn run_is_free(used: &[bool; LIGHT_TILES], base: usize, span: usize) -> bool {
    base + span <= LIGHT_TILES && used[base..base + span].iter().all(|tile| !*tile)
}

/// One shadowed light: which light it is, where its run of tiles starts, and
/// how large each of them is.
///
/// The triple rather than a light index alone, because a slot no longer decides
/// a tile: a spot owns one tile and a point owns [`super::POINT_FACES`], so where a
/// light's map lives is an allocation and not an index — and since
/// topic 45's priority rung, how *large* it is is an allocation
/// too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Assignment {
    /// Which light, as an index into the list [`Selection::update`] was given.
    pub light: usize,
    /// The first of the light's tiles, as an index into the atlas's light region
    /// — so [`light_tile`] of it is the atlas tile, and it is also the number
    /// `Light::row` puts in `GpuLight::shadow_tile`.
    pub base: usize,
    /// Which of [`TILE_LEVELS`] sizes each of those tiles is: 0 a whole root
    /// cell of [`super::TILE`] texels, each one below a halving of it.
    ///
    /// **One level for the whole run**, which is what a point light needs: its
    /// six faces are one map of one sphere seen six ways, and a cube with one
    /// face finer than its neighbour would change resolution across a seam.
    ///
    /// Carried on the assignment rather than recomputed because it is the
    /// hysteresis' memory — `tile_level` reads last frame's level out of
    /// [`Selection::slots`] to decide this frame's.
    pub level: usize,
}

/// Which lights hold the atlas's light tiles, and its memory of last frame.
///
/// Topic 18's 2026-08-13 rule, whole: eligible lights are ranked by projected
/// screen influence, ties break by index so a frame's answer does not depend on
/// the order a caller happened to build the list in, they take slots and runs of
/// tiles in that order until either budget runs out, and an incumbent keeps what
/// it holds until a challenger clearly beats it.
///
/// **A light that gets no tiles still lights.** Nothing here removes a light from
/// the frame; it decides which of them also occlude. A light can miss out two
/// ways — no free slot, or no free *run* long enough — and the second is what a
/// scene with three point lights hits: two cubes leave less than a cube behind
/// them, so the third point light lights without occluding while a spot ranked
/// below it still fits in the tiles left over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// What holds slot `i`, or `None` if the slot is free.
    slots: [Option<Assignment>; LIGHT_SLOTS],
    /// The atlas's free space, spent and given back by [`Selection::lay_out`]
    /// once per [`Selection::update`].
    ///
    /// Kept here rather than rebuilt because it holds what every slot is
    /// holding: since topic 45's static-caching rung a tile
    /// outlives the frame it was allocated in, so an allocator built fresh each
    /// frame would be one that could not describe what the image contains.
    allocator: AtlasAllocator,
    /// The tile behind slot `i`'s rectangle, or [`None`] for a slot no map is
    /// rendered into.
    ///
    /// The allocator's own handle rather than a second record of it: `rects` is
    /// what everything else reads and this is what gives that rectangle back.
    /// Indexed as `rects` is.
    tiles: [Option<Tile>; TILES],
    /// Where atlas slot `i`'s map was rendered, or [`TileRect::EMPTY`] for a
    /// slot no map was rendered into.
    ///
    /// Indexed the way the frame block's matrices are — the cascades first,
    /// then [`light_tile`] of a light-region slot — so the row that names a
    /// matrix names this rectangle too.
    rects: [TileRect; TILES],
}

impl Selection {
    /// Re-runs the selection over `lights` for `camera`.
    ///
    /// `lights` is the caller's own list and the indices below are into it; a
    /// caller whose shader rows are offset from it — the sun is row 0 — maps
    /// them itself.
    ///
    /// **The whole camera rather than its eye**, since the priority rung: what
    /// a light's map covers on screen depends on the projection as well as on
    /// the distance, and `coverage` is the one number both the ranking and the
    /// tile size are decided by.
    pub fn update(&mut self, lights: &[Light], camera: &Camera) {
        // Last frame's answer, kept whole: an incumbent's score is boosted and
        // its run is preferred, and both need to be read after `self.slots` has
        // been rebuilt.
        let previous = self.slots;
        let held_by = |index: usize| {
            previous
                .iter()
                .flatten()
                .find(|assignment| assignment.light == index)
        };

        // Score every eligible light, with the incumbents' scores boosted. That
        // ordering *is* the hysteresis: a challenger takes a held tile only by
        // beating the incumbent by `HOLD_RATIO`, which is the statement this
        // constant is written as. An incumbent that has dropped off the end of
        // the list, or stopped being eligible, is simply not in the ranking — the
        // list is rebuilt every frame and an index is only meaningful against the
        // list it was taken from.
        //
        // The coverage rides beside the score rather than being recomputed for
        // the light that wins a run: the score *is* the coverage with the
        // incumbent's bonus on it, and the tile size below is decided by the
        // coverage without it — one measurement, read twice.
        let mut ranked: Vec<(usize, f32, f32)> = lights
            .iter()
            .enumerate()
            .filter(|(_, light)| can_be_shadowed(light))
            .map(|(index, light)| {
                let coverage = coverage(light, camera);
                let score = coverage
                    * if held_by(index).is_some() {
                        HOLD_RATIO
                    } else {
                        1.0
                    };
                (index, score, coverage)
            })
            .collect();
        // Descending by score, ties by index. `total_cmp` rather than
        // `partial_cmp`: a `NaN` score would otherwise make the comparator
        // inconsistent and the sort's output arbitrary, and this is a frame's
        // *stable* answer or it is nothing.
        ranked.sort_by(|left, right| right.1.total_cmp(&left.1).then(left.0.cmp(&right.0)));

        // Hand out runs in rank order. **Not truncated to the slot count first**:
        // a light that cannot fit — a point light with a spot already holding a
        // tile in the middle of the region — must not take the budget down with
        // it, so the walk continues and a smaller light behind it can still be
        // shadowed.
        let mut used = [false; LIGHT_TILES];
        let mut chosen: Vec<Assignment> = Vec::with_capacity(LIGHT_SLOTS);
        for (index, _, coverage) in ranked {
            if chosen.len() == LIGHT_SLOTS {
                break;
            }
            let span = tile_span(&lights[index]);
            // The run it already had, if that run is still free — so a light's
            // map does not move across the atlas while it goes on being
            // selected. Otherwise the first run long enough.
            let Some(base) = held_by(index)
                .map(|assignment| assignment.base)
                .filter(|base| run_is_free(&used, *base, span))
                .or_else(|| (0..LIGHT_TILES).find(|base| run_is_free(&used, *base, span)))
            else {
                continue;
            };
            for tile in &mut used[base..base + span] {
                *tile = true;
            }
            // The priority rung's answer, and the band around it: the level this
            // light held last frame is what [`tile_level`] holds against, and a
            // light that held none climbs the ladder from its bottom — which is
            // the sharp answer.
            let level = tile_level(coverage, held_by(index).map(|held| held.level));
            chosen.push(Assignment {
                light: index,
                base,
                level,
            });
        }

        // Incumbents keep the slot they had, so a light's cull — and with it the
        // per-instance LOD state that `DrawGen` holds for it — does not jump
        // between slots while the light is still selected. Whatever is left fills
        // the free slots in rank order.
        let mut slots = [None; LIGHT_SLOTS];
        for assignment in &chosen {
            if let Some(slot) = previous
                .iter()
                .position(|held| held.is_some_and(|held| held.light == assignment.light))
            {
                slots[slot] = Some(*assignment);
            }
        }
        for assignment in &chosen {
            if slots.contains(&Some(*assignment)) {
                continue;
            }
            if let Some(free) = slots.iter_mut().find(|slot| slot.is_none()) {
                *free = Some(*assignment);
            }
        }
        self.slots = slots;
        self.lay_out(lights);
    }

    /// Hands each occupied atlas slot a rectangle of the image, **keeping the
    /// one it already holds wherever it can**.
    ///
    /// **The cascades first and always**, whatever the light budget did: the
    /// shadow pass draws them every frame, and a fragment samples them on a
    /// frame with [`RenderEffects::SHADOWS`](crate::RenderEffects::SHADOWS) off
    /// too — it finds the pass's clear and comes back lit, which it can only do
    /// through a rectangle that names real texels. Then the light region's
    /// occupied slots, in slot order.
    ///
    /// **A cascade always takes a whole cell**, and a light's tiles take the
    /// level [`tile_level`] gave its assignment. The sun's map is the one this
    /// module never demotes: it covers the whole view rather than a light's
    /// reach, so there is no coverage to measure it by and every fragment the
    /// camera draws is a fragment it may shadow.
    ///
    /// # Retention, which is what makes the image outlive the frame
    ///
    /// Topic 45's static-caching rung: a slot that wants the
    /// size it already holds keeps the *same texels*, and only a slot whose map
    /// is gone or whose size changed hands its tile back to
    /// [`AtlasAllocator::release`]. A frame that changed nothing therefore
    /// re-derives exactly the rectangles the image was drawn with, which is the
    /// precondition for not drawing it again — see
    /// `ForwardRenderer::shadow_atlas_inputs`, which decides that.
    ///
    /// It also means the rectangles are a function of the frames before this
    /// one and not of this one alone. What is *not* history-dependent is the
    /// case every golden in the tree is blessed under: an empty allocator and a
    /// frame whose maps all take whole cells lays out cell for cell in slot
    /// order, and every frame after it that wants the same sizes keeps it.
    ///
    /// # Coarsest first, and that is what makes the fit a fact
    ///
    /// The requests that still need a tile are sorted by level before they are
    /// spent, so every whole cell is handed out before anything subdivides one.
    /// Spending a finer request first is what would break it — a level-1 request
    /// splits a root and leaves three quarters that no whole cell can use — and
    /// it is the only ordering constraint the allocator has.
    ///
    /// The allocation cannot run out, which is why the failure below is
    /// `unreachable!` rather than a fallback: a fallback here would be a map
    /// rendered into a rectangle another map is also using. There are at most
    /// [`TILES`] slots — a cascade or a light tile each, which is what the
    /// assertion beside [`LIGHT_TILES`] counts — and each wants at most a whole
    /// root. A retained tile occupies at most one root, so `k` of them leave at
    /// least `TILES - k` whole roots free against at most `TILES - k` remaining
    /// requests, none of which needs more than one.
    fn lay_out(&mut self, lights: &[Light]) {
        // What each atlas slot wants this frame, or `None` where no map is
        // rendered into it. Per slot rather than per light because a point
        // light's run is `POINT_FACES` tiles of one level and the atlas
        // addresses tiles.
        let mut wanted: [Option<usize>; TILES] = [None; TILES];
        for want in &mut wanted[..CASCADES] {
            *want = Some(0);
        }
        for assignment in self.slots.iter().flatten() {
            let Some(light) = lights.get(assignment.light) else {
                continue;
            };
            let span = tile_span(light);
            for tile in assignment.base..assignment.base + span {
                wanted[light_tile(tile)] = Some(assignment.level);
            }
        }

        // Give back every tile whose slot no longer wants exactly what it
        // holds, **before** anything is allocated: the space a demoted light
        // frees is space the frame's remaining requests may need, and a merge
        // that ran after them would come too late to answer a whole cell.
        for (slot, want) in wanted.iter().enumerate() {
            let Some(held) = self.tiles[slot] else {
                continue;
            };
            if *want == Some(held.level()) {
                continue;
            }
            self.allocator.release(held);
            self.tiles[slot] = None;
            self.rects[slot] = TileRect::EMPTY;
        }

        // The slots still owed a tile and the level each wants, in slot order —
        // an array rather than a `Vec` because the count is bounded by the
        // atlas's own slots and this runs every frame.
        let mut requests = [(0usize, 0usize); TILES];
        let mut count = 0;
        for (slot, want) in wanted.iter().enumerate() {
            let Some(level) = *want else {
                continue;
            };
            if self.tiles[slot].is_some() {
                continue;
            }
            requests[count] = (slot, level);
            count += 1;
        }
        // Stable, so the order within one level is still the slot order every
        // shadow golden was blessed under: a frame whose lights all take whole
        // cells lays out exactly as the fixed grid did.
        requests[..count].sort_by_key(|(_, level)| *level);

        for &(slot, level) in &requests[..count] {
            let tile = self.allocator.allocate(level).unwrap_or_else(|| {
                unreachable!("a whole root cell per atlas slot, coarsest first")
            });
            self.tiles[slot] = Some(tile);
            self.rects[slot] = tile.rect();
        }
    }

    /// What holds each slot, in slot order.
    #[must_use]
    pub const fn slots(&self) -> &[Option<Assignment>; LIGHT_SLOTS] {
        &self.slots
    }

    /// Where atlas slot `slot`'s map was rendered, in texels — the viewport the
    /// shadow pass sets over it.
    ///
    /// [`TileRect::EMPTY`] for a slot no map was rendered into, and for a `slot`
    /// past [`TILES`], which is the same answer for the same reason: nothing
    /// sampled a map there.
    #[must_use]
    pub fn atlas_rect(&self, slot: usize) -> TileRect {
        self.rects.get(slot).copied().unwrap_or(TileRect::EMPTY)
    }

    /// The same rectangles as the shader reads them, ready for
    /// [`FrameUniforms::shadow_atlas_rect`](crcbl_shaders::mesh::FrameUniforms::shadow_atlas_rect):
    /// a scale into the atlas in `xy` and an offset in `zw`, one row per slot.
    #[must_use]
    pub fn atlas_rects(&self) -> [[f32; 4]; TILES] {
        self.rects.map(TileRect::to_uv)
    }

    /// Where light `index`'s run of tiles starts, if it was given one.
    ///
    /// The number a row carries: `Light::row` puts it in `GpuLight::shadow_tile`
    /// and the shader reads `light_view_proj` at it — plus the face, for a point
    /// light.
    #[must_use]
    pub fn base_of(&self, index: usize) -> Option<usize> {
        self.slots
            .iter()
            .flatten()
            .find(|assignment| assignment.light == index)
            .map(|assignment| assignment.base)
    }
}
