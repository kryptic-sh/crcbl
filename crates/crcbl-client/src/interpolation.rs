//! Interpolation: buffered server frames and the state drawn between them.

use super::*;

// ---------------------------------------------------------------------------
// InterpolatedState
// ---------------------------------------------------------------------------

/// Interpolated state for rendering.
#[derive(Debug, Clone)]
pub struct InterpolatedState {
    /// Interpolated world-space transform for each entity, keyed by entity
    /// bits ([`crcbl_ecs::Entity::to_bits`]). Entities present in only one of
    /// the two snapshots either side of playback appear at their most recent
    /// transform.
    pub transforms: Vec<(u64 /* entity bits */, Transform)>,
}

/// One buffered server state, tagged with the tick it represents.
///
/// The tick is what makes interpolation correct: the gap between two buffered
/// snapshots is a number of *server* ticks, and interpolating across it with a
/// local render fraction is only right when the two happen to coincide.
#[derive(Debug, Clone)]
pub(super) struct Frame {
    pub(super) tick: TickId,
    transforms: HashMap<u64, Transform>,
}

/// Read the transforms out of a reconstructed baseline.
///
/// Only the physics system's entries are transforms — found by
/// [`PhysicsSystem::NAME`]'s replicated id — and each is read in either form
/// [`Transform::encode_wire`] writes. Any 16 bytes decode as a quantized
/// transform, so without the system filter another system's component of that
/// length would appear as an entity somewhere in the world. An entry that
/// does not decode is skipped.
pub(super) fn frame_from_baseline(baseline: &Baseline) -> Frame {
    let physics = replicated_system_id(PhysicsSystem::NAME);
    let transforms = baseline
        .iter_entities()
        .filter(|&(system_id, _, _)| system_id == physics)
        .filter_map(|(_, entity_bits, data)| {
            Transform::decode_wire(data).map(|transform| (entity_bits, transform))
        })
        .collect();
    Frame {
        tick: baseline.tick,
        transforms,
    }
}

/// Index of the older frame of the pair either side of `playback` in a
/// sector's buffer: the newest at or behind it, but never the newest frame
/// itself, so a playback held at the newest snapshot shows the end of the last
/// pair rather than a pair of one.
fn playback_index(frames: &VecDeque<Frame>, playback: Option<f64>) -> usize {
    let behind = playback.map_or(0, |playback| {
        frames.partition_point(|frame| frame.tick.get() as f64 <= playback)
    });
    behind.saturating_sub(1).min(frames.len().saturating_sub(2))
}

impl<T: Transport> Client<T> {
    /// The interpolation alpha for the buffered snapshot pair either side of
    /// the playback position.
    #[must_use]
    pub fn interpolation_alpha(&self) -> f32 {
        self.snapshot_alpha().unwrap_or_else(|| self.clock.alpha())
    }

    fn snapshot_alpha(&self) -> Option<f32> {
        let (prev, current) = self.playback_pair(SectorId::ZERO)?;
        let span = (current.tick.get() - prev.tick.get()) as f64;
        let position = self.playout.playback_tick()? - prev.tick.get() as f64;
        Some((position / span).clamp(0.0, 1.0) as f32)
    }

    /// Where playback is, in server ticks: the estimated latest server time
    /// less the playout delay, and never past the newest snapshot held.
    /// `None` before the first snapshot arrives.
    #[must_use]
    pub fn playback_tick(&self) -> Option<f64> {
        self.playout.playback_tick()
    }

    /// The playout delay, the relative arrival delay it was sized from, the
    /// jitter, and how often playback ran dry or had to step. See
    /// [`playout`].
    #[must_use]
    pub fn playout_stats(&self) -> PlayoutStats {
        self.playout.stats()
    }

    /// How far the newest tick this client stamped an input with runs ahead
    /// of the newest snapshot it has received, in ticks; negative when it
    /// runs behind. `None` before the first snapshot, or before the input
    /// clock has reached a tick.
    ///
    /// The input clock is steered to land each input just before the server
    /// simulates its tick ([`input_lead`]), so on a steady link this is about
    /// a round trip plus the margin, in ticks.
    #[must_use]
    pub fn tick_lead(&self) -> Option<i64> {
        // Every tick a session reaches is far below 2^53, so the playout's
        // `f64` holds it exactly.
        let newest = self.playout.newest_tick()? as i64;
        Some(self.input_lead.newest_sent()?.get() as i64 - newest)
    }

    /// How the input lead stands: the lead and the lead it steers towards,
    /// the server's latest timing sample, and how often the input clock
    /// stepped. See [`input_lead`].
    #[must_use]
    pub fn input_lead_stats(&self) -> InputLeadStats {
        self.input_lead.stats(self.playout.server_offset())
    }

    /// The buffered pair either side of playback in `sector`, oldest first;
    /// `None` with fewer than two frames.
    pub(super) fn playback_pair(&self, sector: SectorId) -> Option<(&Frame, &Frame)> {
        let frames = self.frames.get(&sector)?;
        let index = playback_index(frames, self.playout.playback_tick());
        Some((frames.get(index)?, frames.get(index + 1)?))
    }

    /// Drop every frame older than the pair playback is between. Playback
    /// only moves forwards, so none of them is shown again.
    pub(super) fn drop_frames_behind_playback(&mut self) {
        let playback = self.playout.playback_tick();
        for buffered in self.frames.values_mut() {
            let index = playback_index(buffered, playback);
            buffered.drain(..index);
        }
    }

    /// Interpolated per-entity transforms for rendering.
    ///
    /// Lerps between the two buffered snapshots either side of the playback
    /// position in the default sector at the given `alpha` — the value
    /// returned by [`Self::update`]. Entities present in only one snapshot
    /// appear at that snapshot's transform; with fewer than two snapshots the
    /// one held is used as-is.
    ///
    /// Every move is lerped, however far: a respawn or a wrap is drawn
    /// crossing the gap it jumped. [`Self::interpolate_snapping`] is the form
    /// that does not.
    #[must_use]
    pub fn interpolate(&self, alpha: f32) -> InterpolatedState {
        self.interpolate_snapping(alpha, f64::INFINITY)
    }

    /// [`Self::interpolate`], with each entity that moved farther than
    /// `max_step` metres per server tick between the two snapshots either side
    /// of playback shown at the newer snapshot's transform rather than lerped.
    ///
    /// **A jump is not a path.** Lerping a teleport, a respawn or a wrap puts
    /// the entity at every point of a gap it never crossed, which a picture
    /// gets away with for a frame and a query does not: a camera sweep or an
    /// occlusion ray that meets a collider standing in that gap is answering
    /// for a wall that was never there. The snapshots carry no teleport flag,
    /// so the jump is told by its speed: `max_step` is the farthest the game
    /// lets anything move in one tick, and a move faster than that across the
    /// pair's ticks did not happen by moving. The newer transform is the one
    /// shown because that is where the entity is; the older one is where it
    /// has left.
    ///
    /// # Panics
    ///
    /// If `max_step` is negative or `NaN`, which would snap every entity or
    /// none without saying which.
    #[must_use]
    pub fn interpolate_snapping(&self, alpha: f32, max_step: f64) -> InterpolatedState {
        assert!(
            max_step >= 0.0,
            "the largest step per tick must be zero or more, got {max_step}"
        );
        let empty = HashMap::new();
        let (prev, current, span) = match self.playback_pair(SectorId::ZERO) {
            Some((prev, current)) => (
                &prev.transforms,
                &current.transforms,
                (current.tick.get() - prev.tick.get()) as f64,
            ),
            None => (
                &empty,
                self.frames
                    .get(&SectorId::ZERO)
                    .and_then(VecDeque::back)
                    .map_or(&empty, |frame| &frame.transforms),
                0.0,
            ),
        };
        let snap_distance = max_step * span;

        let alpha = f64::from(alpha.clamp(0.0, 1.0));
        let mut transforms: Vec<(u64, Transform)> = current
            .iter()
            .map(|(&entity_bits, current_transform)| {
                let transform = prev
                    .get(&entity_bits)
                    .filter(|prev_transform| {
                        prev_transform.position.distance(current_transform.position)
                            <= snap_distance
                    })
                    .map_or(*current_transform, |prev_transform| {
                        prev_transform.lerp(current_transform, alpha)
                    });
                (entity_bits, transform)
            })
            .collect();
        for (&entity_bits, prev_transform) in prev {
            if !current.contains_key(&entity_bits) {
                transforms.push((entity_bits, *prev_transform));
            }
        }
        transforms.sort_by_key(|(entity_bits, _)| *entity_bits);
        InterpolatedState { transforms }
    }
}
