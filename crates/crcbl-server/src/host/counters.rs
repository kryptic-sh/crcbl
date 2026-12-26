//! Counter accessors for the host's traffic, snapshots and errors.

use super::*;

impl Host {
    /// Messages dropped because a message-rate budget was exhausted.
    #[must_use]
    pub fn rate_limited_message_count(&self) -> u64 {
        self.counters.rate_limited_messages
    }

    /// Messages dropped because a byte-rate budget was exhausted.
    #[must_use]
    pub fn rate_limited_byte_count(&self) -> u64 {
        self.counters.rate_limited_bytes
    }

    /// Input frames refused because a peer's tick already held
    /// [`MAX_CLIENT_INPUTS_PER_TICK`](crate::MAX_CLIENT_INPUTS_PER_TICK).
    #[must_use]
    pub fn dropped_input_count(&self) -> u64 {
        self.counters.dropped_inputs
    }

    /// Input frames, every peer's, that arrived after the tick they target
    /// had run and were applied on the next tick instead;
    /// [`peer_stats`](Self::peer_stats) has each peer's share.
    #[must_use]
    pub fn late_input_count(&self) -> u64 {
        self.counters.late_inputs
    }

    /// Input frames, every peer's, refused for targeting a tick further
    /// ahead than [`crcbl_net::MAX_INPUT_LEAD`];
    /// [`peer_stats`](Self::peer_stats) has each peer's share.
    #[must_use]
    pub fn early_input_count(&self) -> u64 {
        self.counters.early_inputs
    }

    /// Messages rejected because they were unauthenticated, carried a bad
    /// MAC, or replayed a counter.
    #[must_use]
    pub fn auth_failure_count(&self) -> u64 {
        self.counters.auth_failures
    }

    /// Unrecoverable transport, encoding, decoding or lifecycle errors.
    #[must_use]
    pub fn processing_error_count(&self) -> u64 {
        self.counters.processing_errors
    }

    /// Snapshots a peer's transport refused as too long for its unreliable
    /// channel. Each is counted in
    /// [`processing_error_count`](Self::processing_error_count) too.
    #[must_use]
    pub fn oversized_snapshot_count(&self) -> u64 {
        self.counters.oversized_snapshots
    }

    /// The latest snapshot a peer's transport refused as too long, with the
    /// limit it named: what a game logs when
    /// [`oversized_snapshot_count`](Self::oversized_snapshot_count) moves.
    #[must_use]
    pub fn last_oversized_snapshot(&self) -> Option<SnapshotTooLarge> {
        self.counters.last_oversized_snapshot
    }

    /// Entity updates withheld from peers' snapshots because no snapshot
    /// their transport carries could hold one, summed over every snapshot
    /// sent; [`peer_stats`](Self::peer_stats) has each peer's share. The rest
    /// of each snapshot was sent. A figure that climbs every snapshot is one
    /// entity whose replicated component outgrew the wire.
    #[must_use]
    pub fn oversized_update_count(&self) -> u64 {
        self.counters.oversized_updates
    }

    /// The latest update withheld as too long for any snapshot, naming its
    /// system and entity: what a game logs when
    /// [`oversized_update_count`](Self::oversized_update_count) moves.
    #[must_use]
    pub fn last_oversized_update(&self) -> Option<&UpdateTooLarge> {
        self.counters.last_oversized_update.as_ref()
    }

    /// The longest sealed snapshot any peer's transport has accepted, in
    /// bytes — the figure to hold against a transport's unreliable limit.
    #[must_use]
    pub fn largest_snapshot_bytes(&self) -> usize {
        self.counters.largest_snapshot_bytes
    }

    /// Entity updates held back to fit snapshots to their peers' unreliable
    /// limits, summed over every snapshot sent (see [`crcbl_net::budget`]).
    /// Each is sent in a later snapshot; a figure that climbs every tick is a
    /// sector with more changing than one datagram carries, rotating.
    #[must_use]
    pub fn held_back_update_count(&self) -> u64 {
        self.counters.held_back_updates
    }
}
