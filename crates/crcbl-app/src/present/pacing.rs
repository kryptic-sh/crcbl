//! Pacing presented frames against the display: the pacing value, its
//! resolution and the swapchain rebuild a change asks for.

use super::*;

// ---------------------------------------------------------------------------
// Pacing
// ---------------------------------------------------------------------------

/// How presented frames are paced against the display.
///
/// # One value, so the exclusive cases cannot both be asked for
///
/// Vsync and adaptive sync are alternatives, not switches: a display is either
/// following a fixed refresh or following the application's presents, and it
/// cannot do both. Two booleans would make "vsync on, VRR on" a state a caller
/// can write down and the engine has to reject at runtime; one value makes it a
/// state that cannot be spelled.
///
/// # What the engine can and cannot do about VRR
///
/// **Nothing here turns adaptive sync on.** VRR is negotiated between the
/// display, the driver and the compositor, and an application never enables it
/// — what changes is what presenting *means*: on a VRR panel the present does
/// not wait for a fixed vblank, the panel follows the presents. So the choice
/// this enum makes is which present mode to ask for, and the job left to the
/// frame limiter is staying inside the panel's range.
///
/// Which mode is actually running is a separate question, and it is one the
/// engine answers **once**: [`Presenter`] asks [`Device::display_timing`]
/// after its first present, settles [`Auto`](Self::Auto) against the answer,
/// and never asks again. See [`Presenter::effective_pacing`] for what that
/// resolution can and cannot see.
///
/// A caller that names [`Vsync`](Self::Vsync), [`Adaptive`](Self::Adaptive) or
/// [`Off`](Self::Off) is never overridden by that observation — it refines
/// [`Auto`](Self::Auto) and nothing else — and any of the four can be switched
/// mid-run with [`Presenter::set_pacing`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Pacing {
    /// Follow the display: adaptive sync where the display is running it,
    /// vsync where it is not. The default.
    ///
    /// **This is not a synonym for [`Vsync`](Self::Vsync), even though the
    /// swapchain opens on the same present mode.**
    /// [`preferences`](Self::preferences) is the vsync list here because the
    /// present mode is chosen when the swapchain is created, which is before
    /// any present exists and therefore before the display can be asked
    /// anything — `VK_EXT_present_timing` is specified to report nothing until
    /// an image has been presented. The difference is what happens *after* that
    /// first present: the display is read once, and an answer of
    /// [`DisplayTiming::Variable`] or [`DisplayTiming::Stepped`] rebuilds the
    /// swapchain on [`Adaptive`](Self::Adaptive)'s present mode. Asking for
    /// [`Vsync`](Self::Vsync) outright is never rebuilt.
    #[default]
    Auto,
    /// Wait for the display. [`PresentMode::Fifo`], which is the only mode
    /// guaranteed to exist — and the only one WebGPU has.
    Vsync,
    /// Follow the display when it can follow us: [`PresentMode::FifoRelaxed`]
    /// where the surface offers it, otherwise [`PresentMode::Mailbox`].
    ///
    /// `FifoRelaxed` is the closer fit — it waits for vblank when the frame is
    /// on time and tears rather than stalling when it is late, which is what
    /// keeps a VRR panel inside its range instead of dropping to a duplicated
    /// frame.
    Adaptive,
    /// Do not wait: [`PresentMode::Mailbox`] where offered, otherwise
    /// [`PresentMode::Immediate`]. Tears on `Immediate`. For latency work and
    /// for benchmarks, where the frame limiter (the engine's
    /// `crcbl::engine::FrameLimit`) is the only thing pacing the loop.
    Off,
}

impl Pacing {
    /// Every pacing, in the order a settings row steps through them.
    pub const ALL: [Self; 4] = [Self::Auto, Self::Vsync, Self::Adaptive, Self::Off];

    /// The word [`from_name`](Self::from_name) reads back as this pacing: the
    /// one `--pacing` takes and `[engine.video] present_mode` holds.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Vsync => "vsync",
            Self::Adaptive => "adaptive",
            Self::Off => "off",
        }
    }

    /// The value a command line spells `name`, or `None` for a word this is not
    /// one of.
    ///
    /// Trimmed and case-folded like [`GpuBackend::from_name`], so a wrapper
    /// script that quoted a value with a stray space still works.
    ///
    /// **`vrr` is deliberately not a spelling of [`Adaptive`](Self::Adaptive).**
    /// The names here are the variants' own, and a caller who typed the hardware
    /// word is better served by a rejection that says which word this engine
    /// uses than by a synonym that quietly works in one of the two places the
    /// value is written down.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "vsync" => Some(Self::Vsync),
            "adaptive" => Some(Self::Adaptive),
            "off" => Some(Self::Off),
            _ => None,
        }
    }

    /// The present modes to try, best first.
    ///
    /// Every list ends in a mode the surface must support, so
    /// [`SurfaceCaps::choose_present_mode`](crcbl_hal::SurfaceCaps::choose_present_mode)
    /// cannot fall through to a mode that is not there.
    #[must_use]
    pub const fn preferences(self) -> &'static [PresentMode] {
        match self {
            // `Auto` shares the vsync list because that is genuinely what the
            // swapchain opens with: the mode is picked before the first
            // present, and the observation that could say otherwise does not
            // exist yet. The adaptive list is reached from here only through
            // `resolve`, on the rebuild after that present.
            Self::Auto | Self::Vsync => &[PresentMode::Fifo],
            Self::Adaptive => &[
                PresentMode::FifoRelaxed,
                PresentMode::Mailbox,
                PresentMode::Fifo,
            ],
            Self::Off => &[
                PresentMode::Mailbox,
                PresentMode::Immediate,
                PresentMode::Fifo,
            ],
        }
    }

    /// What is actually in force, given what the display turned out to be
    /// doing. Never [`Auto`](Self::Auto).
    ///
    /// The whole policy, in one place, with no device in the signature — which
    /// is what makes every pair of it checkable on a machine that has no
    /// display, and that is the only way three of the four [`DisplayTiming`]
    /// arms are reachable at all (see [`Presenter::effective_pacing`]).
    ///
    /// A concrete request comes back unchanged. Someone who asked for
    /// [`Vsync`](Self::Vsync) on a VRR panel meant it, and someone who asked
    /// for [`Off`](Self::Off) is measuring something the display's opinion must
    /// not disturb.
    ///
    /// [`Stepped`](DisplayTiming::Stepped) resolves the same way as
    /// [`Variable`](DisplayTiming::Variable), because the question the pacing
    /// asks is whether the cycle is *fixed*, and a quantised cycle is not one:
    /// a panel that moves between 120, 60 and 40 Hz breaks a fixed-vblank
    /// assumption in the same way a free-running one does, and
    /// [`PresentMode::FifoRelaxed`] — wait when the frame is on time, tear
    /// rather than stall when it is late — is the answer to both. It is the
    /// narrower case of the two, so if a stepped panel ever turns out to want
    /// something else, this is the arm to split, not the enum.
    /// [`Fixed`](DisplayTiming::Fixed) and [`Unknown`](DisplayTiming::Unknown)
    /// are both vsync: the first because the display really is on a fixed
    /// cycle, the second because a display that will not say is the fallback
    /// case rather than a guess.
    #[must_use]
    pub(super) const fn resolve(self, observed: DisplayTiming) -> Self {
        match (self, observed) {
            (Self::Auto, DisplayTiming::Variable { .. } | DisplayTiming::Stepped { .. }) => {
                Self::Adaptive
            }
            (Self::Auto, DisplayTiming::Fixed { .. } | DisplayTiming::Unknown) => Self::Vsync,
            // Every concrete request, unchanged. Written as a binding rather
            // than a wildcard over `observed` alone so that a new `Pacing`
            // variant is a decision made here rather than one that silently
            // lands on "whatever the caller said".
            (Self::Vsync, _) => Self::Vsync,
            (Self::Adaptive, _) => Self::Adaptive,
            (Self::Off, _) => Self::Off,
        }
    }
}

impl Presenter {
    /// Changes how presented frames are paced, mid-run.
    ///
    /// The present mode is a swapchain property, so this rebuilds the swapchain
    /// — but **only when the mode it resolves to differs from the one
    /// presenting**. Setting the pacing already in force costs nothing, which
    /// is what a settings screen that re-applies every value on every apply
    /// needs.
    ///
    /// # `Auto` here does not re-detect
    ///
    /// Detection happens once per presenter, and this call is not it: `Auto`
    /// resolves against the sample the first present already took. Before that
    /// present there is no sample, so `Auto` set here is vsync until the first
    /// present takes one — the same start-up path a presenter opened on `Auto`
    /// follows, and the same single query.
    ///
    /// # Errors
    ///
    /// [`PresentError`] if the swapchain could not be rebuilt. The old
    /// swapchain is still configured when that happens — `reconfigure_swapchain`
    /// replaces nothing until the new one is built — so the presenter stays
    /// usable, and [`pacing`](Self::pacing),
    /// [`effective_pacing`](Self::effective_pacing) and the swapchain's own mode
    /// are rolled back together rather than left describing a change that did
    /// not take.
    pub fn set_pacing(&mut self, pacing: Pacing) -> Result<(), PresentError> {
        let previous = (self.pacing, self.effective_pacing);
        self.pacing = pacing;
        self.effective_pacing = pacing.resolve(self.observed_timing.unwrap_or_default());
        let result = self.apply_present_mode();
        if result.is_err() {
            (self.pacing, self.effective_pacing) = previous;
        }
        result
    }

    /// Which present the frame about to start should wait for, or `None` if
    /// there is nothing worth waiting on yet.
    ///
    /// `submitted` is the id of the most recent present, so the frame about to
    /// start will be `submitted + 1` and the one to wait for is
    /// **`depth` behind it**, `depth` being the frames in flight. The two ends
    /// of that range are both wrong: waiting for `submitted + 1` is waiting for
    /// something that has not been submitted, and waiting for `submitted` — the
    /// frame just sent — empties the pipeline every frame, so the CPU sits out
    /// a whole display period doing nothing and the result is worse than not
    /// waiting at all. `pacing` is the **effective** one — [`Pacing::Auto`] has
    /// already been resolved by the time a frame is paced, and the `Off` test
    /// would otherwise have to guess what `Auto` meant.
    ///
    /// One `depth` back is the id whose display leaves exactly `depth` presents
    /// outstanding, which is the depth [`retire_to`](Self::retire_to) already
    /// holds command buffers to; the wait therefore paces the loop without
    /// changing that depth.
    ///
    /// `None` in two cases. The first `depth` frames have nothing that far
    /// behind them — ids start at 1, so the subtraction lands on 0 or
    /// underflows — and the loop is still filling anyway. And [`Pacing::Off`]
    /// asked *not* to be paced by the display: blocking until a frame is on
    /// screen would pin the loop to the refresh rate, which is the one thing
    /// that mode exists to avoid.
    pub(super) fn present_to_wait_for(submitted: u64, pacing: Pacing, depth: usize) -> Option<u64> {
        if matches!(pacing, Pacing::Off) {
            return None;
        }
        submitted
            .saturating_add(1)
            .checked_sub(depth as u64)
            .filter(|id| *id > 0)
    }

    /// Reads what the display is doing with the frame just presented, settles
    /// [`Pacing::Auto`] against it, and never asks again.
    ///
    /// A no-op after the first call, which is the point: see
    /// [`effective_pacing`](Self::effective_pacing) for why the query is
    /// one-shot and what that gives up.
    ///
    /// # Why here, and why after the present
    ///
    /// `VK_EXT_present_timing`'s proposal is explicit that
    /// `vkGetSwapchainTimingPropertiesEXT` may answer `VK_NOT_READY` until at
    /// least one image has been presented to the swapchain. So a query at
    /// acquire time — or anywhere before the first present — is expected to
    /// report [`Unknown`](DisplayTiming::Unknown), and that is the platform
    /// working as specified rather than a fault to chase. The present mode, on
    /// the other hand, is chosen when the swapchain is created, which is before
    /// any present exists: the answer is not available at the moment it is
    /// needed, and opening on vsync and rebuilding once is the only order that
    /// can use it at all.
    ///
    /// # Why an error is not a failed frame
    ///
    /// A failed *query* degrades to [`Unknown`](DisplayTiming::Unknown) and a
    /// `debug!` line, and the pacing falls back to vsync exactly as it would
    /// for a display that stayed quiet. The frame has already been presented by
    /// the time this runs, so there is nothing left to abandon, and turning a
    /// diagnostic into a `PresentError` would let it kill a loop that is
    /// working. A failed *rebuild* is another matter and is reported: the
    /// caller asked for a pacing the presenter then could not deliver, and
    /// [`apply_present_mode`](Self::apply_present_mode) leaves the old
    /// swapchain in place for it.
    ///
    /// # The log line
    ///
    /// One line, once, saying all three of what was asked, what the display
    /// reported and what is in force — "asked for `Auto`, display said
    /// `Variable`, running adaptive" and "asked for `Adaptive`" are different
    /// runs and a line naming only the result cannot tell them apart. It leads
    /// with `hal: display timing `, which is what
    /// `crates/crcbl-shell/tests/run-wayland-e2e.sh` greps for to prove the
    /// engine really asked the driver; keep that prefix first if the line is
    /// ever reworded.
    pub(super) fn settle_pacing(&mut self) -> Result<(), PresentError> {
        if self.observed_timing.is_some() {
            return Ok(());
        }
        let observed = match self.device.display_timing(self.swapchain) {
            Ok(timing) => timing,
            Err(error) => {
                log::debug!("hal: could not read the display timing: {error}");
                DisplayTiming::Unknown
            }
        };
        self.observed_timing = Some(observed);
        let previous = self.effective_pacing;
        self.effective_pacing = self.pacing.resolve(observed);
        log::info!(
            "hal: display timing {observed:?}; asked for {:?}, pacing {:?}",
            self.pacing,
            self.effective_pacing
        );
        let result = self.apply_present_mode();
        if result.is_err() {
            // The same rollback [`set_pacing`](Self::set_pacing) does, and for
            // the same reason: the swapchain is still the one that was already
            // configured, so leaving `effective_pacing` on the mode that did
            // not take would make the accessor describe a swapchain that does
            // not exist. `observed_timing` is deliberately *not* rolled back —
            // the display was asked and it answered, and the query is one-shot
            // whether or not acting on the answer worked.
            self.effective_pacing = previous;
        }
        result
    }

    /// Puts [`effective_pacing`](Self::effective_pacing)'s present mode on the
    /// swapchain, rebuilding only if the mode actually changes.
    ///
    /// The mode comes from the surface's own list rather than from the pacing
    /// alone, because a preference the surface does not offer falls back — a
    /// surface with no `FifoRelaxed` and no `Mailbox` runs
    /// [`Pacing::Adaptive`] on `Fifo`, and rebuilding a swapchain to the mode
    /// it already has is the no-op this comparison exists to prevent.
    ///
    /// # Errors
    ///
    /// [`PresentError`] if the surface could not be queried or the swapchain
    /// could not be rebuilt. On a failed rebuild the old swapchain is still the
    /// configured one, so `config` is rolled back to describe it rather than
    /// the mode that did not take.
    fn apply_present_mode(&mut self) -> Result<(), PresentError> {
        let caps = self.instance.surface_caps(self.surface, self.adapter)?;
        let mode = caps.choose_present_mode(self.effective_pacing.preferences());
        if mode == self.config.present_mode {
            return Ok(());
        }
        log::info!(
            "hal: pacing {:?} wants {mode:?}, not {:?}; rebuilding the swapchain",
            self.effective_pacing,
            self.config.present_mode
        );
        let previous = self.config.present_mode;
        self.config.present_mode = mode;
        let result = self.reconfigure();
        if result.is_err() {
            self.config.present_mode = previous;
        }
        result
    }
}
