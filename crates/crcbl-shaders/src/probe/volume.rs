//! The clipmap [`ProbeVolume`]: its header layout and the irradiance lookups.

use super::GpuProbe;
use crate::probe_visibility::ProbeVisibility;

/// How many clipmap levels a [`ProbeVolume`] header carries room for.
///
/// The irradiance probes' layered density: three or four levels,
/// each the same probe count, level `k` spaced `2^k` times level 0 and centred
/// on the same point — dense probes near the middle and sparse ones out at the
/// edge. Four is the top of the range that decision names, and it is the array
/// length the header reserves; [`ProbeVolume::level_count`] is what holds a
/// volume asking for more down to it.
pub const PROBE_LEVELS: usize = 4;

/// How much of a level's half-extent the blend into the next one occupies, as a
/// fraction of that half-extent.
///
/// **What decides it is continuity rather than taste.** The levels are
/// concentric and each is twice the last, so a point on level `k`'s own
/// boundary stands at exactly half of level `k+1`'s half-extent — and the read
/// there has to be *purely* level `k+1`, because that is what the fragment one
/// step further out computes. The band therefore has to be over by half an
/// extent, which is what the assertion below says.
///
/// `mesh.slang` and `ssr.slang` declare it as `PROBE_LEVEL_BAND`, and
/// `the_level_blend_constants_match_the_ones_the_shaders_declare` is what holds
/// the three in step.
pub const LEVEL_BAND: f32 = 0.25;

const _: () = assert!(
    LEVEL_BAND > 0.0 && LEVEL_BAND <= 0.5,
    "a band wider than half an extent is still fading level k when the fragment \
     beside it has already gone wholly to level k+1, which is the step this \
     blend exists to remove; a band of zero is that step outright"
);

/// Bytes the grid header occupies inside
/// [`FrameUniforms`](crate::mesh::FrameUniforms).
///
/// Two `uint4` — the counts and the level row — and then a `float4` origin, a
/// `float4` reciprocal spacing and a `uint4` scroll offset for each of
/// [`PROBE_LEVELS`]. `std140` gives each of them one sixteen-byte row, and the
/// total is already a multiple of sixteen, so there is no tail padding to write.
///
/// **The per-level rows are uploaded rather than derived in the shader**, which
/// is the whole of why they are here: where each level stands and how far apart
/// its probes are is one rule, [`ProbeVolume::level_origin`] and
/// [`ProbeVolume::level_inv_spacing`] are where it is written, and a fragment
/// reads the answer instead of recomputing it. `probe_capture`'s octahedral
/// direction table is the precedent. The scroll offset is there on the same
/// terms and one more: [`ProbeVolume::level_offset`] has already reduced it into
/// `0..count`, so the shader's wrap is one compare and one subtract rather than
/// a signed remainder.
pub const PROBE_VOLUME_BYTES: usize = 32 + 3 * 16 * PROBE_LEVELS;

/// One axis of the toroidal wrap: cell `cell` of a level whose scroll offset on
/// this axis is `offset` stands in row `cell + offset`, brought back inside
/// `0..count` — **the mirror of `probe_wrap` in `shaders/mesh.slang`**.
///
/// One compare and one subtract rather than a remainder, and that is exact
/// rather than cheap: [`ProbeVolume::level_offset`] has already reduced the
/// offset below the count and a cell is below it by construction, so the sum is
/// under twice the count and one subtraction is the whole modulo. An axis with
/// no probes has a count of zero, a cell of zero and an offset of zero, and
/// answers zero.
fn wrap(cell: u32, offset: u32, count: u32) -> u32 {
    let at = cell.saturating_add(offset);
    if at >= count { at - count } else { at }
}

/// How many whole probe steps each clipmap level has scrolled, on each axis —
/// [`ProbeVolume::steps`]'s type.
///
/// One row per level the header has room for rather than per level a volume
/// actually has, so the array is the same shape whatever
/// [`ProbeVolume::level_count`] answers and a level that gained a row does not
/// change this type. The rows past the live levels are read by nothing.
pub type ProbeSteps = [[i32; 3]; PROBE_LEVELS];

/// The clipmap the probes are laid out on, matching the `probe_*` members of
/// `struct FrameUniforms` in `shaders/mesh.slang`.
///
/// A uniform grid rather than a 3D texture, and the reason is in
/// `docs/rendering.md` (_Declined for the probe volume_): hardware
/// trilinear filter weights are
/// vendor tables, which is the exact class of filtered read the occlusion and
/// reflection designs spent their determinism arguments avoiding. An eight-tap
/// manual interpolation over a storage buffer costs less and risks nothing.
///
/// # Several levels of it, concentric, each twice the last
///
/// The irradiance probes' layered density. One uniform grid over
/// a whole scene is either too coarse near the middle or too large away from
/// it, so the volume is [`levels`](Self::levels) of the same grid: the same
/// [`counts`](Self::counts) every level, level `k` spaced `2^k` times level 0,
/// and every level centred on level 0's own centre. A fragment reads the finest
/// level that contains it, blended over a band at that level's edge — see
/// [`level_of`](Self::level_of), which is the rule and the mirror of what the
/// shaders evaluate.
///
/// **The rows stay one buffer.** The GI survey's constraint C1 in
/// `docs/rendering.md` is no ninth storage buffer, so a level is a *range* of it —
/// [`level_row`](Self::level_row) is where each begins, and the visibility image
/// keeps one layer per row across every level, so a capture covers the whole
/// clipmap in the call it always made.
///
/// # It scrolls, and a scroll moves as few rows as it can
///
/// A level re-centres on a tracked point by whole probe steps —
/// [`follow`](Self::follow) — and the addressing wraps around it rather than
/// moving anything: [`row`](Self::row) adds that level's
/// [`level_offset`](Self::level_offset) to a cell and brings it back inside the
/// counts, so a level that stepped `k` probes along an axis has `k` slabs
/// holding a probe that is somewhere new and the rest still naming the probes
/// they held. [`exposed`](Self::exposed) is which, and it is what
/// `crcbl_render::probe_capture` re-captures.
///
/// # One level is the uniform grid this used to be
///
/// A volume of one level has nothing coarser to blend towards, so it clamps at
/// its edge exactly as the single grid did, its rows start at 0, and its
/// spacing is the one it was given. Nothing about a one-level read differs from
/// what this type evaluated before the clipmap existed, which is what let the
/// levels land with no golden re-blessed.
///
/// [`Default`] is the **degenerate volume**: no probes on any axis, which
/// resolves every fetch to row 0 and — with that row zeroed — adds exactly
/// nothing. It is what a scene with no probes uploads; fragment shaders use its
/// zero total to skip the otherwise equivalent gather.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProbeVolume {
    /// Where probe `(0, 0, 0)` of **level 0**, the finest, would be in world
    /// space with the volume where it was authored — see
    /// [`steps`](Self::steps), which moves it.
    pub origin: [f32; 3],
    /// One over **level 0**'s grid spacing on each axis, in world units.
    ///
    /// **Inverted host-side** so the shader multiplies where it would otherwise
    /// divide, once per fragment. An axis whose spacing is zero has no
    /// reciprocal and the honest spelling of it is this field's zero, which is
    /// what [`Default`] leaves and what collapses the grid onto probe 0.
    pub inv_spacing: [f32; 3],
    /// How many probes each level holds on each axis. **Every level holds the
    /// same count** — that is what makes a coarser level cover more world
    /// rather than hold more probes.
    ///
    /// A count of zero and a count of one behave alike — both address probe 0
    /// and interpolate nothing — because the last addressable probe on an axis
    /// is `max(count - 1, 0)` either way.
    pub counts: [u32; 3],
    /// How many clipmap levels the volume has.
    ///
    /// Zero and one behave alike, on [`counts`](Self::counts)' terms: both are
    /// a single grid that clamps at its own edge, so a caller that has one grid
    /// and nothing to say about levels can leave this at [`Default`]'s zero.
    /// More than [`PROBE_LEVELS`] is held to [`PROBE_LEVELS`] rather than
    /// reserving rows the header has no room to name —
    /// [`level_count`](Self::level_count) is the one place that is decided.
    pub levels: u32,
    /// How many **whole probe steps** each level has scrolled from where
    /// [`origin`](Self::origin) authored it, on each axis.
    ///
    /// The irradiance probes' scrolling: a level re-centres on a
    /// tracked point by moving a whole number of its own probe spacings, so the
    /// probes that stay inside it stand at exactly the world positions they
    /// stood at before — the arithmetic is `origin + step · spacing` and a step
    /// is an integer, so nothing rounds. [`level_origin`](Self::level_origin) is
    /// where it moves the level and [`row`](Self::row) is where it wraps the
    /// rows around it.
    ///
    /// **Whole steps are what make it toroidal.** A level that moved by a
    /// fraction of a spacing would put every probe somewhere new and invalidate
    /// the whole level; moving by `k` steps leaves `count - k` of them exactly
    /// where they were, addressable at the rows they already occupy.
    ///
    /// [`Default`]'s zeroes are the volume that has never scrolled, and its
    /// every row is where it was before this field existed.
    pub steps: ProbeSteps,
}

impl ProbeVolume {
    /// How many levels the volume actually has: at least one, and never more
    /// than the header has rows for.
    ///
    /// **Not a field**, so it cannot disagree with [`levels`](Self::levels),
    /// and it is what every other method here counts in.
    #[must_use]
    pub fn level_count(&self) -> u32 {
        self.levels.clamp(1, PROBE_LEVELS as u32)
    }

    /// How many probes **one** level holds: the product of its counts,
    /// saturating.
    #[must_use]
    pub fn per_level(&self) -> u32 {
        self.counts[0]
            .saturating_mul(self.counts[1])
            .saturating_mul(self.counts[2])
    }

    /// How many probes the whole clipmap holds: one level's worth per level,
    /// saturating.
    ///
    /// **Not a field**, so it cannot disagree with [`counts`](Self::counts) and
    /// [`levels`](Self::levels). It is written into the header's spare `uint`
    /// lane all the same, because the shader clamps every fetch against it —
    /// the second line of defence that makes a row read a fact about the buffer
    /// rather than a promise about the host.
    #[must_use]
    pub fn total(&self) -> u32 {
        self.per_level().saturating_mul(self.level_count())
    }

    /// The first row `level` owns in the one probe table.
    ///
    /// The levels are laid end to end in the order they are numbered, finest
    /// first, so this is the level's index times [`per_level`](Self::per_level)
    /// — and it is also the first *layer* of the visibility image that level
    /// owns, because `crcbl_render::probe_capture` writes its layers in exactly
    /// this order.
    #[must_use]
    pub fn level_row(&self, level: u32) -> u32 {
        level
            .min(self.level_count() - 1)
            .saturating_mul(self.per_level())
    }

    /// One over `level`'s spacing on each axis.
    ///
    /// Level `k` is spaced `2^k` times level 0, so this is level 0's reciprocal
    /// halved `k` times — **exact**, because halving a float is exact, and an
    /// axis with no reciprocal keeps its zero and stays collapsed on every
    /// level.
    #[must_use]
    pub fn level_inv_spacing(&self, level: u32) -> [f32; 3] {
        let scale = (-(level.min(self.level_count() - 1) as f32)).exp2();
        self.inv_spacing.map(|inv| inv * scale)
    }

    /// `level`'s spacing on each axis, in world units.
    ///
    /// The reciprocal of [`level_inv_spacing`](Self::level_inv_spacing), and an
    /// axis with no reciprocal has no spacing to step along either — the zero
    /// that collapses a grid onto probe 0.
    #[must_use]
    pub fn level_spacing(&self, level: u32) -> [f32; 3] {
        self.level_inv_spacing(level)
            .map(|inv| if inv == 0.0 { 0.0 } else { 1.0 / inv })
    }

    /// How many whole probe steps `level` has scrolled on each axis —
    /// [`steps`](Self::steps)' row for it, held to the levels the volume has.
    #[must_use]
    pub fn level_steps(&self, level: u32) -> [i32; 3] {
        self.steps[level.min(self.level_count() - 1) as usize]
    }

    /// The same steps reduced into `0..count`, which is what the header carries
    /// and what [`row`](Self::row) wraps a cell by.
    ///
    /// **Reduced here rather than in the shader**, because `(c + s) mod n` is
    /// `(c + (s mod n)) mod n` and a cell is already inside `0..count`: with the
    /// offset reduced too, the sum is under `2·count` and the wrap the shader
    /// runs is one compare and one subtract instead of a signed remainder. An
    /// axis with no probes has nothing to reduce against and answers zero.
    #[must_use]
    pub fn level_offset(&self, level: u32) -> [u32; 3] {
        let steps = self.level_steps(level);
        let mut offset = [0u32; 3];
        for axis in 0..3 {
            let count = self.counts[axis];
            if count == 0 {
                continue;
            }
            // `rem_euclid` rather than `%`, because a level that scrolled
            // backwards has a negative step and a negative row is not a row.
            offset[axis] = (steps[axis].rem_euclid(count as i32)) as u32;
        }
        offset
    }

    /// Which row of the probe table the probe at cell `cell` of `level` stands
    /// in — **the host mirror of `probe_row` in `shaders/mesh.slang`**.
    ///
    /// The level's own range of the table, and within it the cell wrapped by
    /// [`level_offset`](Self::level_offset): that wrap is the whole of the
    /// toroidal addressing. A level that has scrolled `k` steps along an axis
    /// has moved `k` of its rows to the far side and left the others naming the
    /// probes they already held, so a scroll rewrites `k` slabs rather than the
    /// level — see [`exposed`](Self::exposed), which is that rule.
    ///
    /// The row is **not** clamped against [`total`](Self::total) here; the
    /// shader clamps its own fetch, and a caller filling the table wants to know
    /// that it asked about a row that is not there rather than to be handed the
    /// last one.
    #[must_use]
    pub fn row(&self, level: u32, cell: [u32; 3]) -> u32 {
        let offset = self.level_offset(level);
        let mut wrapped = [0u32; 3];
        for axis in 0..3 {
            wrapped[axis] = wrap(cell[axis], offset[axis], self.counts[axis]);
        }
        self.level_row(level).saturating_add(
            (wrapped[2] * self.counts[1] + wrapped[1]) * self.counts[0] + wrapped[0],
        )
    }

    /// Where probe `(0, 0, 0)` of `level` is, in world space.
    ///
    /// Every level is centred on level 0's centre and level `k` spans `2^k`
    /// times as much of the world, so a coarser level's first probe stands
    /// further out by half of the extent it gained — and then
    /// [`steps`](Self::steps) moves the whole level by a whole number of its own
    /// spacings.
    ///
    /// **Written as an offset from [`origin`](Self::origin) rather than as a
    /// centre minus a half-extent**, so that an unscrolled level 0 returns that
    /// field *exactly*: both offsets it adds are a multiplication by zero, where
    /// naming the centre and subtracting it back would round twice. That
    /// exactness is what makes a one-level volume the grid it was.
    #[must_use]
    pub fn level_origin(&self, level: u32) -> [f32; 3] {
        let level = level.min(self.level_count() - 1);
        // `1 - 2^k`: the extent this level gained over level 0, as a multiple
        // of level 0's, and negative because a wider level starts further back.
        let gained = 1.0 - (level as f32).exp2();
        let spacing = self.level_spacing(0);
        let scrolled = self.level_spacing(level);
        let steps = self.level_steps(level);
        let mut at = [0.0f32; 3];
        for axis in 0..3 {
            let last = self.counts[axis].saturating_sub(1) as f32;
            at[axis] = self.origin[axis]
                + 0.5 * last * spacing[axis] * gained
                + steps[axis] as f32 * scrolled[axis];
        }
        at
    }

    /// The point every level is centred on when nothing has scrolled — the
    /// place [`steps_towards`](Self::steps_towards) measures a tracked point
    /// against.
    ///
    /// One point for the whole clipmap rather than one per level: a level's
    /// authored origin stands back by half the extent it gained and its own
    /// half-extent brings it forward by exactly as much, so every level's
    /// authored centre is this.
    #[must_use]
    pub fn centre(&self) -> [f32; 3] {
        let spacing = self.level_spacing(0);
        let mut at = [0.0f32; 3];
        for axis in 0..3 {
            let last = self.counts[axis].saturating_sub(1) as f32;
            at[axis] = self.origin[axis] + 0.5 * last * spacing[axis];
        }
        at
    }

    /// The [`steps`](Self::steps) that put every level's centre as near
    /// `point` as a whole probe step of that level allows.
    ///
    /// **The nearest whole step, not the one that merely contains the point.**
    /// Rounding is what makes the follow settle: a rule that stepped only when
    /// the point left the level would leave it hard against one face, and the
    /// next step back would be a scroll for a hand's width of movement.
    ///
    /// An axis a level cannot step along — no probes on it, or no spacing —
    /// keeps its zero rather than dividing by nothing, which is the same axis
    /// [`level_reach`](Self::level_reach) declines to measure. A `point` that is
    /// not finite steps nowhere, for the same reason: a `NaN` compared against a
    /// bound is neither inside nor outside it.
    #[must_use]
    pub fn steps_towards(&self, point: [f32; 3]) -> ProbeSteps {
        let centre = self.centre();
        let mut steps = ProbeSteps::default();
        for level in 0..self.level_count() {
            let spacing = self.level_spacing(level);
            for axis in 0..3 {
                if self.counts[axis] == 0 || spacing[axis] == 0.0 {
                    continue;
                }
                let want = (point[axis] - centre[axis]) / spacing[axis];
                if !want.is_finite() {
                    continue;
                }
                // `as` saturates at the ends of `i32`, which is the honest
                // answer for a point a billion spacings away: the level is
                // wholly new either way, and `exposed` says so.
                steps[level as usize][axis] = want.round() as i32;
            }
        }
        steps
    }

    /// The rows a move from this volume's [`steps`](Self::steps) to `steps`
    /// leaves holding a probe that is not where that row's probe used to be.
    ///
    /// **The invalidation rule, and the one place it is written.** A level that
    /// steps `k` probes along one axis covers `k` world positions it did not
    /// cover before; each of them wraps onto a row that held the probe `count`
    /// steps behind it, so exactly `k` **slabs** — `k · counts.y · counts.z`
    /// rows for a step along `x` — carry a probe whose visibility map is about
    /// somewhere else, and the other `count - k` slabs are addressable at the
    /// rows they already had. A step on more than one axis exposes the union of
    /// its axes' slabs, because a probe is new if any one of its axes is.
    ///
    /// A step of `count` or more along an axis exposes that level whole, which
    /// is the same arithmetic rather than a special case: no world index of the
    /// new box is in the old one.
    ///
    /// The rows come back in the new box's own cell order, level by level, and
    /// no row appears twice — a cell is one row.
    #[must_use]
    pub fn exposed(&self, steps: &ProbeSteps) -> Vec<u32> {
        let mut rows = Vec::new();
        let moved = Self {
            steps: *steps,
            ..*self
        };
        for level in 0..self.level_count() {
            let before = self.level_steps(level);
            let after = moved.level_steps(level);
            let mut delta = [0i32; 3];
            for axis in 0..3 {
                delta[axis] = after[axis].saturating_sub(before[axis]);
            }
            if delta == [0, 0, 0] {
                continue;
            }
            for z in 0..self.counts[2] {
                for y in 0..self.counts[1] {
                    for x in 0..self.counts[0] {
                        let cell = [x, y, z];
                        // The cell this probe would have been in before the
                        // move. Outside the old box on any axis is a probe the
                        // level did not have, whatever the other two say.
                        let kept = (0..3).all(|axis| {
                            let was = i64::from(cell[axis]) + i64::from(delta[axis]);
                            was >= 0 && was < i64::from(self.counts[axis])
                        });
                        if !kept {
                            rows.push(moved.row(level, cell));
                        }
                    }
                }
            }
        }
        rows
    }

    /// Re-centres every level on `point` by whole probe steps, and answers the
    /// rows that move — [`steps_towards`](Self::steps_towards) and
    /// [`exposed`](Self::exposed) applied together.
    ///
    /// An empty answer is a volume that did not move, which is the ordinary
    /// frame: the tracked point has to travel half a probe spacing before the
    /// nearest whole step changes at all.
    ///
    /// **It moves the header and nothing else.** The rows the answer names hold
    /// a visibility map about where their probe used to stand until something
    /// captures them again; `crcbl_render::probe_capture` is what does that, and
    /// this returning the list is what tells it which.
    pub fn follow(&mut self, point: [f32; 3]) -> Vec<u32> {
        let steps = self.steps_towards(point);
        let rows = self.exposed(&steps);
        self.steps = steps;
        rows
    }

    /// Where probe `cell` of `level` stands, in world space.
    ///
    /// The grid's own arithmetic run backwards: the header carries the
    /// *reciprocal* spacing, so this multiplies by its reciprocal in turn. An
    /// axis whose reciprocal is zero has no spacing to step along and every
    /// probe on it stands at the origin's coordinate — which is what the
    /// degenerate volume a scene with no probes uploads collapses to, and what
    /// `probe_irradiance` in `shaders/mesh.slang` computes for the same cell.
    ///
    /// It is what the visibility test needs and the irradiance lookup never
    /// did: a Chebyshev bound is about the distance from a *probe* to a
    /// surface, where a trilinear blend only ever needed the fraction between
    /// two of them.
    #[must_use]
    pub fn position(&self, level: u32, cell: [u32; 3]) -> [f32; 3] {
        let origin = self.level_origin(level);
        let spacing = self.level_spacing(level);
        let mut at = [0.0f32; 3];
        for axis in 0..3 {
            at[axis] = origin[axis] + cell[axis] as f32 * spacing[axis];
        }
        at
    }

    /// How far out of **level 0** `world_position` stands, measured in that
    /// level's own half-extents: zero at the centre, one on its boundary.
    ///
    /// The Chebyshev norm of the point in the level's normalised coordinates,
    /// which is the shape that makes the whole clipmap one number: every level
    /// is concentric and twice the last, so level `k`'s reach is this one
    /// halved `k` times and [`level_of`](Self::level_of) needs no second
    /// derivation. `mesh.slang` and `ssr.slang` evaluate it as
    /// `probe_level_reach`, off the level-0 rows this type uploads.
    ///
    /// **An axis with no extent is contained everywhere.** A grid one probe
    /// deep, or one whose reciprocal spacing is zero, has no boundary on that
    /// axis to be outside of — it clamps onto probe 0 for every point — so it
    /// contributes nothing here rather than dividing by its zero extent.
    #[must_use]
    pub fn level_reach(&self, world_position: [f32; 3]) -> f32 {
        // Level 0's own rows rather than the fields behind them, so this reads
        // exactly what the header hands the shaders.
        let origin = self.level_origin(0);
        let inv_spacing = self.level_inv_spacing(0);
        let mut reach = 0.0f32;
        for axis in 0..3 {
            let last = self.counts[axis].saturating_sub(1) as f32;
            if last == 0.0 || inv_spacing[axis] == 0.0 {
                continue;
            }
            let grid = (world_position[axis] - origin[axis]) * inv_spacing[axis];
            reach = reach.max((2.0 * grid / last - 1.0).abs());
        }
        reach
    }

    /// Which level a point of [`level_reach`](Self::level_reach) `reach` reads,
    /// and what share of the read belongs to that level rather than to the next
    /// one out.
    ///
    /// **The clipmap's selection rule, and the one place it is written.**
    /// `mesh.slang` and `ssr.slang` carry it as `probe_level_of`, character for
    /// character the same body in both, and
    /// `the_shaders_pick_a_level_the_way_this_module_does` is what holds them
    /// to this.
    ///
    /// The finest level whose reach is inside one is the level, and the share
    /// ramps from zero on that level's boundary to one [`LEVEL_BAND`] of an
    /// extent inside it. The coarsest level has nothing to blend towards and
    /// takes the whole share, which is the clamp-at-the-edge the single grid
    /// always did.
    ///
    /// # Why it does not step
    ///
    /// On level `k`'s boundary the share is exactly zero, so the read there is
    /// *wholly* level `k+1`. A point a hair further out picks level `k+1`,
    /// whose own reach is half of one — and [`LEVEL_BAND`]'s assertion is that
    /// half an extent is past the band, so its share is exactly one and the
    /// read is wholly level `k+1` again. The two sides of the switch compute
    /// the same value, which is the same shape of argument the trilinear cell
    /// index already rests on.
    #[must_use]
    pub fn level_of(&self, reach: f32) -> (u32, f32) {
        let levels = self.level_count();
        for level in 0..levels - 1 {
            let at = reach * (-(level as f32)).exp2();
            if at < 1.0 {
                return (level, ((1.0 - at) / LEVEL_BAND).clamp(0.0, 1.0));
            }
        }
        (levels - 1, 1.0)
    }

    /// The bytes the grid header occupies in the frame block, in `std140`
    /// order.
    ///
    /// The counts and their total, the level count and the rows one level
    /// holds, and then an origin, a reciprocal spacing and a scroll offset per
    /// level — every three-component row leaving its fourth lane as the zero the
    /// block starts as. The rows past [`level_count`](Self::level_count) stay
    /// zeroed; the shader clamps its level against the count and never reads
    /// them.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; PROBE_VOLUME_BYTES] {
        let mut bytes = [0u8; PROBE_VOLUME_BYTES];
        let mut at = 0usize;
        let mut put = |value: u32, at: &mut usize| {
            bytes[*at..*at + 4].copy_from_slice(&value.to_le_bytes());
            *at += 4;
        };
        for value in self.counts.into_iter().chain([self.total()]) {
            put(value, &mut at);
        }
        // The ceiling but not the floor, so a volume nobody said anything about
        // levels to writes zero here and the degenerate volume stays a block of
        // zeroes. The shader takes the floor itself, exactly as it does with
        // `max(total, 1)` — one and none are the same single grid on both
        // sides, which is [`level_count`](Self::level_count).
        for value in [self.levels.min(PROBE_LEVELS as u32), self.per_level(), 0, 0] {
            put(value, &mut at);
        }
        for level in 0..PROBE_LEVELS as u32 {
            let live = level < self.level_count();
            let row = if live {
                self.level_origin(level)
            } else {
                [0.0; 3]
            };
            for value in row {
                bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
                at += 4;
            }
            // The lane `std140` aligns a three-component vector to sixteen
            // bytes with, and which nothing reads.
            at += 4;
        }
        for level in 0..PROBE_LEVELS as u32 {
            let live = level < self.level_count();
            let row = if live {
                self.level_inv_spacing(level)
            } else {
                [0.0; 3]
            };
            for value in row {
                bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
                at += 4;
            }
            at += 4;
        }
        // The scroll offsets, already reduced into `0..count` — see
        // [`level_offset`](Self::level_offset), which is why the shader's wrap
        // is a compare and a subtract.
        for level in 0..PROBE_LEVELS as u32 {
            let live = level < self.level_count();
            let row = if live {
                self.level_offset(level)
            } else {
                [0; 3]
            };
            for value in row {
                bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
                at += 4;
            }
            at += 4;
        }
        debug_assert_eq!(at, PROBE_VOLUME_BYTES);
        bytes
    }
}

/// One corner of the trilinear gather: its coefficients already scaled by the
/// weight it keeps, and that weight beside them.
///
/// **Both halves are blended through the same seven `lerp`s**, so what comes out
/// the far end is `Σ trilinearᵢ · visibilityᵢ · coefficientsᵢ` over the eight
/// corners and `Σ trilinearᵢ · visibilityᵢ` — a weighted mean waiting for its
/// divisor. Evaluating the basis once on that mean is what keeps the whole
/// lookup three dot products whatever the grid's size, and it is the more
/// correct of the two orders for [`irradiance_at`]'s own reason: irradiance is
/// linear in the coefficients until the clamp.
#[derive(Clone, Copy)]
struct WeightedProbe {
    /// The row, every coefficient already multiplied by [`Self::weight`].
    sh: GpuProbe,
    /// What this corner counts for.
    weight: f32,
}

impl WeightedProbe {
    /// Blended towards `other` by `t`, on [`GpuProbe::lerp`]'s terms and in the
    /// same spelling.
    fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            sh: self.sh.lerp(other.sh, t),
            weight: self.weight + t * (other.weight - self.weight),
        }
    }
}

/// The irradiance **one level** of the volume gives a surface at
/// `world_position` facing `normal`, in linear RGB — the Rust mirror of
/// `probe_level_irradiance` in `shaders/mesh.slang`.
///
/// Trilinear over the eight probes of that level surrounding the point, each
/// corner's weight scaled by how much of that probe `visibility` says the
/// surface can see, and the interpolation is over the *coefficients* rather
/// than over eight evaluations of them: that is what makes the whole lookup
/// three dot products, seven blends and one clamp, whatever the grid's size.
///
/// A point outside the level clamps to its surface rather than fading out,
/// which is the same choice the shadow atlas's sampler makes at a cascade's
/// edge: an environment does not stop at the last probe, and fading to zero
/// there would put a visible seam in mid-air. [`irradiance_at`] is what makes
/// that clamp invisible where a finer level ends and a coarser one goes on.
///
/// `probes` is the table in `x`-fastest order within a level and finest level
/// first, each level's cells wrapped by its own scroll offset —
/// [`ProbeVolume::row`] is the index. A row
/// past its end reads as [`GpuProbe::ZERO`], which is what the device sees too:
/// the table is created with at least one zeroed row, so the degenerate
/// volume's fetch of row 0 is in bounds there and a scene whose probe count
/// disagrees with its volume is refused before it is uploaded at all.
///
/// # The divisor cannot be zero, and every corner occluded is not black
///
/// [`ProbeVisibility::weight`] never returns less than
/// [`OCCLUDED_WEIGHT`](crate::probe_visibility::OCCLUDED_WEIGHT), so the summed
/// weight cannot reach zero and a fragment whose every corner is occluded gets
/// that constant divided straight back out — the plain trilinear result, which
/// is the light such a fragment had before the visibility test existed. A
/// fragment inside geometry keeps looking like the surface around it rather
/// than becoming a hole.
///
/// # A grid of nothing is still exactly zero
///
/// A scene with no probes reads row 0, which is zeroed, so every corner's
/// coefficients are zero, the weighted sum is zero, and zero divided by a
/// positive weight is zero **exactly** — before the clamp and after it. That is
/// what lets the visibility test land with no golden of a scene without probes
/// re-blessed, exactly as the grid itself did.
#[must_use]
pub fn level_irradiance_at(
    volume: &ProbeVolume,
    probes: &[GpuProbe],
    visibility: &ProbeVisibility,
    level: u32,
    world_position: [f32; 3],
    normal: [f32; 3],
) -> [f32; 3] {
    // The last addressable probe on each axis, which is zero for an axis with
    // no probes at all — so the degenerate volume collapses onto probe 0
    // instead of addressing probe -1.
    let last = volume.counts.map(|count| count.saturating_sub(1) as f32);
    // Where this level stands and how far apart its probes are, taken from the
    // volume rather than derived here — the same rows the header uploads, so
    // the shader is reading the answer this is computing.
    let origin = volume.level_origin(level);
    let inv_spacing = volume.level_inv_spacing(level);
    let mut cell = [0u32; 3];
    let mut fraction = [0.0f32; 3];
    for axis in 0..3 {
        let grid =
            ((world_position[axis] - origin[axis]) * inv_spacing[axis]).clamp(0.0, last[axis]);
        let base = grid.floor();
        cell[axis] = base as u32;
        fraction[axis] = grid - base;
    }

    let corner = |x: u32, y: u32, z: u32| -> WeightedProbe {
        // `ProbeVolume::row` is the addressing — the level's range of the table
        // and the cell wrapped by that level's scroll offset — and the clamp
        // after it is the shader's own, which makes the fetch a fact about the
        // table rather than a promise about the header.
        let bound = volume.total().saturating_sub(1);
        let row = volume.row(level, [x, y, z]).min(bound);
        let sh = probes.get(row as usize).copied().unwrap_or(GpuProbe::ZERO);
        let weight = visibility.weight(
            row,
            volume.position(level, [x, y, z]),
            world_position,
            normal,
        );
        let scale = |band: [f32; 4]| band.map(|value| value * weight);
        WeightedProbe {
            sh: GpuProbe {
                sh_r: scale(sh.sh_r),
                sh_g: scale(sh.sh_g),
                sh_b: scale(sh.sh_b),
            },
            weight,
        }
    };
    // `min` against the axis's last probe rather than `+ 1` outright: at the
    // far face of the grid there is no next probe, and the fraction there is
    // zero, so the corner is weighed out rather than wrapped around.
    let next = [
        (cell[0] + 1).min(last[0] as u32),
        (cell[1] + 1).min(last[1] as u32),
        (cell[2] + 1).min(last[2] as u32),
    ];

    let x0 = corner(cell[0], cell[1], cell[2]).lerp(corner(next[0], cell[1], cell[2]), fraction[0]);
    let x1 = corner(cell[0], next[1], cell[2]).lerp(corner(next[0], next[1], cell[2]), fraction[0]);
    let x2 = corner(cell[0], cell[1], next[2]).lerp(corner(next[0], cell[1], next[2]), fraction[0]);
    let x3 = corner(cell[0], next[1], next[2]).lerp(corner(next[0], next[1], next[2]), fraction[0]);
    let y0 = x0.lerp(x1, fraction[1]);
    let y1 = x2.lerp(x3, fraction[1]);
    let blended = y0.lerp(y1, fraction[2]);

    let channel = |sh: &[f32; 4]| {
        ((sh[0] * normal[0] + sh[1] * normal[1] + sh[2] * normal[2] + sh[3]) / blended.weight)
            .max(0.0)
    };
    [
        channel(&blended.sh.sh_r),
        channel(&blended.sh.sh_g),
        channel(&blended.sh.sh_b),
    ]
}

/// The irradiance the whole clipmap gives a surface at `world_position` facing
/// `normal`, in linear RGB — **the Rust mirror of `probe_irradiance` in
/// `shaders/mesh.slang`**.
///
/// The finest level that contains the point, faded into the next one out over
/// a band at its edge: [`ProbeVolume::level_reach`] and
/// [`ProbeVolume::level_of`] are the rule, [`level_irradiance_at`] is the read
/// within a level, and this is the two of them put together.
///
/// # A one-level volume is exactly one gather
///
/// The coarsest level takes the whole share, so a volume of one level returns
/// [`level_irradiance_at`] of level 0 and evaluates nothing else — which is
/// the arithmetic this function was before the clipmap, unchanged and in the
/// same order. That is what lets the levels land with no golden re-blessed.
///
/// # Two terms rather than a `lerp`, for the reason the reflection design gives
///
/// `coarse · (1 − share) + fine · share` returns `fine` *exactly* at a share of
/// one and `coarse` exactly at zero, where `lerp` would return
/// `coarse + (fine − coarse)` and lose the low bits of either end. That
/// exactness is what makes the switch at a level's boundary meet: the fragment
/// inside reads a share of zero and gets the coarse level whole, and the
/// fragment outside picks that coarse level with a share of one and gets it
/// whole too.
#[must_use]
pub fn irradiance_at(
    volume: &ProbeVolume,
    probes: &[GpuProbe],
    visibility: &ProbeVisibility,
    world_position: [f32; 3],
    normal: [f32; 3],
) -> [f32; 3] {
    let (level, share) = volume.level_of(volume.level_reach(world_position));
    let fine = level_irradiance_at(volume, probes, visibility, level, world_position, normal);
    if share >= 1.0 {
        return fine;
    }
    let coarse = level_irradiance_at(
        volume,
        probes,
        visibility,
        level + 1,
        world_position,
        normal,
    );
    let mut blended = [0.0f32; 3];
    for channel in 0..3 {
        blended[channel] = coarse[channel] * (1.0 - share) + fine[channel] * share;
    }
    blended
}
