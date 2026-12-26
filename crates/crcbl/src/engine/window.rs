//! Window bring-up, close replies, and fullscreen-mode requests.

use super::*;

/// The loop's fullscreen request, and whether the window system agreed.
///
/// All five samples carried a `mode_honoured` bool and the same three methods
/// beside it. Every one of them talks only to the shell, which is what makes
/// this the last piece of the loop that extracts without a game type anywhere
/// near it.
#[derive(Clone, Copy, Debug, Default)]
pub struct ModeRequest {
    pub(super) honoured: bool,
    /// The last mode [`check`](Self::check) saw the window actually in.
    ///
    /// Kept for one reason: [`mode_at_exit`](Self::mode_at_exit), because by
    /// the time a run that ended in a close request builds its summary the
    /// window is gone and there is nothing left to read.
    seen: DisplayMode,
}

impl ModeRequest {
    /// A loop that has asked for nothing yet.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            honoured: false,
            seen: DisplayMode::Windowed,
        }
    }

    /// The mode the window system actually has the window in, or `None` when
    /// there is no window to read.
    ///
    /// **Not the one that was last asked for.** A summary that reported the
    /// request would say "borderless" for every compositor that refused, which
    /// is the difference this whole type exists to keep visible.
    ///
    /// `None` is the honest answer for a window that is gone: a caller with
    /// nothing to read must not be handed an invented `Windowed`, because it
    /// reads exactly like the truth. [`mode_at_exit`](Self::mode_at_exit) is the
    /// caller that wants a *mode* for a run that ended, and it keeps the last
    /// mode the window was seen in rather than inventing one.
    pub fn mode<S: Shell + ?Sized>(shell: &S, window: WindowId) -> Option<DisplayMode> {
        shell
            .window_state(window)
            .ok()
            .map(|state| state.effective_mode().unwrap_or(state.requested_mode))
    }

    /// Asks for the opposite of whatever the window is in now.
    ///
    /// Read back rather than remembered: a loop that tracked its own idea of
    /// fullscreen would invert a state the compositor never entered, and the
    /// key would then do nothing every other press.
    ///
    /// # Errors
    ///
    /// [`ShellError`] if the shell refused the request outright. A shell that
    /// accepts it and then does not honour it is not an error — see
    /// [`Self::check`].
    pub fn toggle<S: Shell + ?Sized>(shell: &mut S, window: WindowId) -> Result<(), ShellError> {
        let target = if Self::mode(shell, window)
            .expect("toggle is only ever called on a window the loop owns")
            .is_borderless()
        {
            DisplayMode::Windowed
        } else {
            DisplayMode::Borderless { monitor: None }
        };
        shell.set_mode(window, target)?;
        log::info!("shell: asked for {target}");
        Ok(())
    }

    /// The mode to report for a run that has **ended**.
    ///
    /// [`mode`](Self::mode) reads the window and answers `None` when there is no
    /// window to read — which is every run a player ended by closing the window,
    /// because accepting a close destroys it before teardown gets to ask. A
    /// summary that unwrapped that `None` into a `Windowed` would say "windowed"
    /// for a session that spent all of itself fullscreen, in the same words a
    /// genuinely windowed run uses, so nothing downstream could tell the two
    /// apart.
    ///
    /// So this prefers the live answer and falls back to the last one
    /// [`check`](Self::check) saw. A loop that never called `check` reports
    /// `Windowed`, which is what it started in and all it ever knew.
    #[must_use]
    pub fn mode_at_exit<S: Shell + ?Sized>(&self, shell: &S, window: WindowId) -> DisplayMode {
        shell.window_state(window).map_or(self.seen, |state| {
            state.effective_mode().unwrap_or(state.requested_mode)
        })
    }

    /// Whether the window system was last seen honouring what was asked for.
    ///
    /// Updated by [`Self::check`], so it is a *report* rather than a request —
    /// which is the distinction each sample's
    /// `fullscreen_is_requested_and_the_refusal_is_reported` asserts.
    #[must_use]
    pub const fn honoured(self) -> bool {
        self.honoured
    }

    /// Logs the moment the window system stops agreeing with the request.
    ///
    /// Once per transition, not once per frame: a backend that cannot do
    /// fullscreen at all — the browser without a shim that calls
    /// `requestFullscreen`, a tiling window manager — would otherwise print a
    /// line every frame forever.
    pub fn check<S: Shell + ?Sized>(&mut self, shell: &S, window: WindowId) {
        let Ok(state) = shell.window_state(window) else {
            return;
        };
        // Defensive, and currently untested because it makes no difference:
        // an unconfigured window has no effective mode, so
        // `mode_request_honoured` is already false and matches the initial
        // state. It is here for a backend that unconfigures a window that was
        // configured, which none of ours does.
        if !state.is_configured() {
            return;
        }
        // Recorded on every call, not only on a transition: the mode can change
        // while `honoured` stays true — borderless back to windowed is two
        // honoured states — and the early return below would skip it.
        self.seen = state.effective_mode().unwrap_or(state.requested_mode);
        let honoured = state.mode_request_honoured();
        if honoured == self.honoured {
            return;
        }
        self.honoured = honoured;
        if honoured {
            log::info!("shell: the window is {}", state.requested_mode);
        } else {
            log::warn!(
                "shell: asked for {} and got {}",
                state.requested_mode,
                Self::mode(shell, window).expect("check just read this window's state"),
            );
        }
    }
}

/// Whether a shell reporting `caps` can honour `mode`.
///
/// [`PointerMode::required_cap`] is the whole answer for every mode but the
/// lock, where it is half of one:
/// [`POINTER_LOCK`](crcbl_shell::ShellCaps::POINTER_LOCK) alone gets a backend
/// that pins the pointer and then reports no relative motion, so the cursor
/// disappears and the camera never turns.
/// [`ShellCaps::has_mouselook`](crcbl_shell::ShellCaps::has_mouselook) is the
/// pair, and it exists for exactly this check.
pub(super) const fn can_honour(caps: crcbl_shell::ShellCaps, mode: PointerMode) -> bool {
    match mode {
        PointerMode::Locked => caps.has_mouselook(),
        other => caps.contains(other.required_cap()),
    }
}

/// Logs the backend, puts the shell's event clock on the engine's, and creates
/// the window: [`crcbl_app::window::open_window`] with `clock_source`'s elapsed
/// time, which is the whole of what it needs from the engine's clock.
///
/// # Errors
///
/// [`ShellError`] if the shell refused the window.
pub fn open_window<S: Shell + ?Sized>(
    shell: &mut S,
    clock_source: &Clock,
    desc: &crcbl_shell::WindowDesc<'_>,
) -> Result<WindowId, ShellError> {
    crcbl_app::window::open_window(shell, clock_source.elapsed(), desc)
}

/// Opens the shell a run wants: the headless backend, or whatever this
/// platform has.
///
/// Six samples wrote this out, and each one that got the error mapping wrong
/// got it wrong invisibly — the two arms take the *same* [`ShellError`] and
/// differ only in which variant they wrap it in, and only
/// [`LoopError::NoWindowSystem`] carries the hint telling a user that
/// `--headless` runs everywhere. Wrapping a failed `open()` as
/// [`LoopError::Shell`] loses that hint and nothing else changes, so nothing
/// would have caught it.
///
/// **Headless is asked for by name, never reached by fallback.** The registry
/// deliberately refuses to auto-select it, because a run that silently had no
/// window would look like a hang rather than like a choice.
///
/// Generic over the game's error only, because
/// [`LoopError`] already is: every sample's error type is an alias for
/// `LoopError<TheirGameError>`, so there is no per-game enum to convert
/// through.
///
/// # Errors
///
/// [`LoopError::Shell`] if the headless backend refused, and
/// [`LoopError::NoWindowSystem`] if no platform backend could be opened.
pub fn open_shell<G>(headless: bool) -> Result<Box<dyn Shell>, LoopError<G>> {
    if headless {
        crcbl_shell::open_backend(crcbl_shell::ShellBackend::Headless).map_err(LoopError::Shell)
    } else {
        crcbl_shell::open().map_err(LoopError::NoWindowSystem)
    }
}

/// What a window asks the compositor for when nothing named a size.
///
/// A window system is free to refuse it. Every sample and the `crcbl new`
/// scaffold ask for this, and the headless offscreen ring renders at exactly
/// the extent that was asked for, which is what makes a scale measurement
/// reproducible across the two.
pub const DEFAULT_WINDOW_SIZE: crcbl_shell::LogicalSize =
    crcbl_shell::LogicalSize::new(960.0, 720.0);

/// The size to put in a [`WindowDesc`](crcbl_shell::WindowDesc), given what
/// `--size` asked for.
///
/// **`--size` names pixels and a window request is logical**, so the two are
/// not the same number on a scaled display. Converting at scale 1 is what makes
/// them agree: it is the extent the headless offscreen ring renders at, so a
/// windowed run and a headless one frame the same scene.
///
/// One line, and it is here rather than in each game because both halves of it
/// — the fallback and the scale-1 rule — were written out in every `app.rs` and
/// in the scaffold, and only the scaffold had given the fallback a name.
#[must_use]
pub fn requested_window_size(size: Option<crcbl_shell::PhysicalSize>) -> crcbl_shell::LogicalSize {
    size.map_or(DEFAULT_WINDOW_SIZE, |size| size.to_logical(1.0))
}

/// Answers a close request with "yes", and closes the window whether or not a
/// request is still outstanding.
///
/// A close request is a question. A game asks the player about unsaved progress
/// here; a sample has none.
///
/// **Quitting is idempotent.** A loop that coalesces a batch's events can see a
/// close after the request it came from has been answered — a compositor that
/// sent it twice, or a window whose request was replied to before the flag was
/// read — and [`Shell::reply_close_request`] refuses a reply to a question
/// nobody is asking, which is right for a caller answering a real one. So an
/// outstanding request is replied to, a window with none is destroyed outright
/// (the decision to quit stands either way), and a window already gone is
/// already closed.
///
/// # Errors
///
/// [`ShellError`] if the shell refused the reply or the destroy for any other
/// reason.
pub fn accept_close<S: Shell + ?Sized>(shell: &mut S, window: WindowId) -> Result<(), ShellError> {
    match shell.window_state(window) {
        Ok(state) if state.close_pending => shell.reply_close_request(window, CloseReply::Close),
        Ok(_) => shell.destroy_window(window),
        Err(ShellError::InvalidWindow { .. }) => Ok(()),
        Err(error) => Err(error),
    }
}
