//! Test-only state queries and clipboard/output knobs for [`HeadlessShell`].

use std::sync::PoisonError;

#[cfg(feature = "accesskit")]
use crate::ShellEvent;
#[cfg(doc)]
use crate::{
    ClipboardContent,
    PresentHook,
    Shell,
    ShellCaps,
};
use crate::{
    CursorIcon,
    MimeType,
    PhysicalRect,
    PhysicalSize,
    ReceivedMime,
    ShellError,
    TextPurpose,
    WebUrl,
    WindowId,
};

#[cfg(doc)]
use super::DEFAULT_CLIPBOARD_DEADLINE;
use super::HeadlessShell;

impl HeadlessShell {
    /// The window's title, which no [`Shell`] method exposes.
    ///
    /// Titles are write-only across the seam — no backend can read one back
    /// reliably, since a window manager may decorate or truncate it — so this
    /// is a headless-only accessor for tests that assert
    /// [`set_title`](Shell::set_title) did something.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    pub fn title(&self, window: WindowId) -> Result<&str, ShellError> {
        Ok(self.window(window)?.title.as_str())
    }

    /// The window's current cursor, or `None` if it is hidden.
    ///
    /// Headless-only, for the same reason as [`title`](Self::title).
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    pub fn cursor(&self, window: WindowId) -> Result<Option<CursorIcon>, ShellError> {
        Ok(self.window(window)?.cursor)
    }

    /// The text field the window last said is taking typing, with
    /// [`Shell::set_text_input`]; `None` while none is.
    ///
    /// Headless-only, for the same reason as [`title`](Self::title).
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    pub fn text_input(&self, window: WindowId) -> Result<Option<TextPurpose>, ShellError> {
        Ok(self.window(window)?.text_input)
    }

    /// Where the window last said text is being entered, with
    /// [`Shell::set_text_input_area`]; `None` until it said, or once it
    /// handed placement back.
    ///
    /// Headless-only, for the same reason as [`title`](Self::title).
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    pub fn text_input_area(&self, window: WindowId) -> Result<Option<PhysicalRect>, ShellError> {
        Ok(self.window(window)?.text_input_area)
    }

    /// What the panel was created with, or last given by
    /// [`Shell::set_panel`]; `None` for a window that is not a panel.
    ///
    /// Headless-only, for the same reason as [`title`](Self::title).
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    pub fn panel(&self, window: WindowId) -> Result<Option<crate::PanelDesc<'_>>, ShellError> {
        Ok(self
            .window(window)?
            .panel
            .as_ref()
            .map(crate::role::KeptPanel::desc))
    }

    /// The rectangles the window last limited its pointer input to, with
    /// [`Shell::set_input_region`]; `None` while it takes the pointer
    /// everywhere.
    ///
    /// Headless-only, for the same reason as [`title`](Self::title). Kept as
    /// given, empty rectangles included, so a test reads back what it sent.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    pub fn input_region(&self, window: WindowId) -> Result<Option<&[PhysicalRect]>, ShellError> {
        Ok(self.window(window)?.input_region.as_deref())
    }

    /// Whether the window has asked for a frame, with
    /// [`Shell::request_frame`], that the next pump has yet to answer.
    ///
    /// Headless-only, for the same reason as [`title`](Self::title): a test
    /// of a loop that paces itself reads whether the loop asked.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    pub fn frame_requested(&self, window: WindowId) -> Result<bool, ShellError> {
        self.window(window)?;
        Ok(self.frames.contains(window))
    }

    /// The size of the last frame presented to the window through its
    /// [`Shell::present_hook`]: announced by
    /// [`will_present`](PresentHook::will_present) and confirmed by
    /// [`presented`](PresentHook::presented). `None` until one has been.
    ///
    /// Headless-only, for the same reason as [`title`](Self::title): a test of
    /// a presenter reads whether it told the shell about its frames, at the
    /// size each was drawn at, and only about the ones that went through.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    pub fn last_presented(&self, window: WindowId) -> Result<Option<PhysicalSize>, ShellError> {
        let presents = &self.window(window)?.presents;
        Ok(presents
            .sizes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .presented)
    }

    /// How many presents to the window its [`Shell::present_hook`] was told
    /// failed, each after its [`will_present`](PresentHook::will_present).
    ///
    /// Headless-only, for the same reason as [`title`](Self::title).
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    pub fn failed_presents(&self, window: WindowId) -> Result<u32, ShellError> {
        let presents = &self.window(window)?.presents;
        Ok(presents
            .sizes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .failed)
    }

    /// Whether the window is asking, with [`Shell::set_idle_inhibit`], for
    /// the display to be kept on.
    ///
    /// Headless-only, for the same reason as [`title`](Self::title): there
    /// is no display to keep on, so a test of a game that should keep it on
    /// during play reads whether it asked.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    pub fn idle_inhibited(&self, window: WindowId) -> Result<bool, ShellError> {
        Ok(self.window(window)?.idle_inhibit)
    }

    /// Every URL [`Shell::open_url`] accepted, oldest first, with the window
    /// that asked.
    ///
    /// Headless-only, for the same reason as [`title`](Self::title): there is
    /// no browser to open, so a test of a menu's "Wishlist" button reads that
    /// it asked for the store page. Kept when the window is destroyed, since
    /// the browser it would have opened stays open too.
    #[must_use]
    pub fn opened_urls(&self) -> &[(WindowId, WebUrl)] {
        &self.opened_urls
    }

    /// Turns every output off or back on, as far as frame requests go.
    ///
    /// **A compositor's frame pacing, modelled.** Where
    /// [`ShellCaps::FRAME_CALLBACK`] is set, a window on an output that is off
    /// is never asked for a frame: Wayland withholds `wl_surface.frame`'s
    /// `done` until something of the surface is shown again, which is what
    /// `swaymsg output HEADLESS-1 power off` does to a real one. With this
    /// `false`, a [`Shell::request_frame`] is held rather than answered at the
    /// next pump, and a held request does not cut a
    /// [`wait_events`](Shell::wait_events) short; it is answered at the first
    /// pump after this is `true` again, unless its window was destroyed
    /// first. Every other event is delivered as before.
    ///
    /// On by default: a request is answered at the next pump, as on every
    /// backend without the capability.
    pub fn set_outputs_powered(&mut self, powered: bool) {
        self.outputs_powered = powered;
    }

    /// Starts a pretend assistive technology reading `window`, raising
    /// [`ShellEvent::AccessibilityActivated`]. Does nothing if one already is.
    ///
    /// Headless-only.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    #[cfg(feature = "accesskit")]
    pub fn activate_accessibility(&mut self, window: WindowId) -> Result<(), ShellError> {
        let state = &mut self.window_mut(window)?.accessibility;
        if state.is_none() {
            *state = Some(Vec::new());
            self.queue
                .push_back(ShellEvent::AccessibilityActivated { window });
        }
        Ok(())
    }

    /// Stops the pretend assistive technology, raising
    /// [`ShellEvent::AccessibilityDeactivated`] and forgetting what it was
    /// sent. Does nothing if none was reading.
    ///
    /// Headless-only.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    #[cfg(feature = "accesskit")]
    pub fn deactivate_accessibility(&mut self, window: WindowId) -> Result<(), ShellError> {
        if self.window_mut(window)?.accessibility.take().is_some() {
            self.queue
                .push_back(ShellEvent::AccessibilityDeactivated { window });
        }
        Ok(())
    }

    /// Has the pretend assistive technology ask for `request`, raising
    /// [`ShellEvent::AccessibilityAction`].
    ///
    /// Headless-only.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    ///
    /// # Panics
    ///
    /// If nothing is reading `window`: an assistive technology that never
    /// started has no tree to act on.
    #[cfg(feature = "accesskit")]
    pub fn request_accessibility_action(
        &mut self,
        window: WindowId,
        request: accesskit::ActionRequest,
    ) -> Result<(), ShellError> {
        assert!(
            self.window(window)?.accessibility.is_some(),
            "no assistive technology is reading the window"
        );
        self.queue
            .push_back(ShellEvent::AccessibilityAction { window, request });
        Ok(())
    }

    /// The tree updates the pretend assistive technology has been sent since
    /// it started, oldest first; `None` while none is reading.
    ///
    /// Headless-only.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the handle is stale.
    #[cfg(feature = "accesskit")]
    pub fn accessibility_updates(
        &self,
        window: WindowId,
    ) -> Result<Option<&[accesskit::TreeUpdate]>, ShellError> {
        Ok(self.window(window)?.accessibility.as_deref())
    }

    /// The bytes currently offered on the in-process clipboard for `mime`.
    ///
    /// Headless-only.
    #[must_use]
    pub fn clipboard_bytes(&self, mime: MimeType) -> Option<&[u8]> {
        self.clipboard
            .iter()
            .find(|(offered, _)| offered.matches(mime))
            .map(|(_, bytes)| bytes.as_slice())
    }

    /// Whether the clipboard can be read at all right now.
    ///
    /// **The focus gate, modelled.** On Wayland a client learns what is on the
    /// clipboard from `wl_data_device.selection`, which arrives only while one
    /// of its windows has keyboard focus — so a background window cannot read
    /// the clipboard, and a read issued a moment before focus arrives has
    /// nothing to answer from. `HeadlessShell` is readable by default, because
    /// most platforms have no such gate; set this to `false` to make a test
    /// walk the path a Wayland consumer will walk.
    ///
    /// A read issued while this is `false` is **held**, not answered: it is
    /// answered as soon as this becomes `true` again, or reported
    /// [`ClipboardContent::Unavailable`] once
    /// [`clipboard_deadline`](Self::clipboard_deadline) pumps have gone by.
    /// That is the seam's obligation 5, and this is how a consumer is tested
    /// against it.
    pub fn set_clipboard_readable(&mut self, readable: bool) {
        self.clipboard_readable = readable;
    }

    /// Whether a peer holds the clipboard and never hands the data over.
    ///
    /// The other way a read can fail to complete, and the one that has no
    /// protocol event behind it: on Wayland the transfer is a pipe another
    /// application writes, and an application that accepts the descriptor and
    /// then hangs produces exactly this. The read is held and then reported
    /// [`ClipboardContent::Unavailable`] — never `Empty`, because there really
    /// is something on the clipboard.
    pub fn set_clipboard_stalled(&mut self, stalled: bool) {
        self.clipboard_stalled = stalled;
    }

    /// Whether claiming the clipboard requires a recent user interaction.
    ///
    /// **The serial requirement, modelled.** Off by default, because X11 and
    /// Win32 have no such rule; on, [`clipboard_offer`](Shell::clipboard_offer)
    /// fails with [`ShellError::NeedsUserInteraction`] until an input event has
    /// been injected — a key, a pointer button, a scroll or a motion. That is
    /// what Wayland's `set_selection` serial and the browser's user-gesture gate
    /// both amount to, and it is a *feature*: it is what stops a background
    /// process taking the clipboard.
    ///
    /// ```
    /// use crcbl_shell::{ClipboardOffer, HeadlessShell, KeyCode, Shell, ShellError, WindowDesc};
    ///
    /// let mut shell = HeadlessShell::new();
    /// let window = shell.create_window(&WindowDesc::default())?;
    /// shell.require_user_interaction(true);
    ///
    /// // Nobody has touched anything, so the clipboard is not ours to take.
    /// let refused = shell.clipboard_offer(window, &[ClipboardOffer::text("x")]);
    /// assert!(matches!(refused, Err(ShellError::NeedsUserInteraction { .. })));
    ///
    /// // The copy the user actually asked for goes through.
    /// shell.key_press(window, KeyCode::KeyC)?;
    /// shell.clipboard_offer(window, &[ClipboardOffer::text("x")])?;
    /// # Ok::<(), ShellError>(())
    /// ```
    pub fn require_user_interaction(&mut self, required: bool) {
        self.clipboard_needs_interaction = required;
    }

    /// Forgets that any input has been injected.
    ///
    /// For a test that wants a *second* refusal after a successful copy — a
    /// real serial goes stale the same way.
    pub fn clear_user_interaction(&mut self) {
        self.saw_interaction = false;
    }

    /// How many pumps a held read waits before it reports
    /// [`ClipboardContent::Unavailable`].
    ///
    /// Defaults to [`DEFAULT_CLIPBOARD_DEADLINE`]. Zero means the very next
    /// pump gives up, which is the shortest way to write the timeout case.
    pub fn clipboard_deadline(&mut self, pumps: u32) {
        self.clipboard_deadline = pumps;
    }

    /// How many reads have been accepted and not yet answered.
    ///
    /// Headless-only, so a test can assert that a request really is being
    /// *held* rather than having been answered and missed.
    #[must_use]
    pub fn held_clipboard_reads(&self) -> usize {
        self.reads.len()
    }

    /// Replaces the clipboard with content spelled the way *another*
    /// application would spell it.
    ///
    /// [`clipboard_offer`](Shell::clipboard_offer) can only publish the mimes
    /// this engine names, so it cannot produce the case that matters: a paste
    /// from a foreign application whose mime string is neither `'static` nor
    /// one of ours. This can.
    pub fn set_foreign_clipboard(&mut self, offers: Vec<(ReceivedMime, Vec<u8>)>) {
        self.clipboard = offers;
    }
}
