//! The switch between windowed and borderless, and the placement it sets.

use core::ptr;

use crate::{
    DisplayMode,
    MonitorId,
    ShellError,
};

use super::super::ffi::{
    self,
    Id,
    NSRect,
    ObjcBool,
    Sel,
    YES,
};
use super::super::geometry;
use super::super::monitors::Screen;
use super::super::shell::{
    AppKitShell,
    Saved,
};
use super::{
    backing_scale,
    focus_content_view,
    size_layer,
};

/// `+[NSWindow frameRectForContentRect:styleMask:]` — the frame a window of
/// `mask` carries around `content`.
///
/// A **class** method, and a question about geometry rather than about any
/// window: that is what lets a caller ask it for the style a window is only
/// about to take. A window leaving borderless needs its frame before
/// `setStyleMask:` has run, and the window it would ask then still has no title
/// bar to measure.
fn frame_for_content(mask: usize, content: NSRect) -> NSRect {
    let Some(class) = ffi::class(c"NSWindow") else {
        // No AppKit in the process. Nothing can be asking for a frame.
        return content;
    };
    // SAFETY: `NSWindow` answers this class method on every macOS this backend
    // supports. It takes an `NSRect` and an `NSUInteger` and returns an
    // `NSRect`, which is the signature written here; it reads no window.
    let send: unsafe extern "C" fn(Id, Sel, NSRect, usize) -> NSRect =
        unsafe { ffi::msg_send_stret() };
    unsafe {
        send(
            class,
            ffi::sel(c"frameRectForContentRect:styleMask:"),
            content,
            mask,
        )
    }
}

impl AppKitShell {
    /// Switches a window between windowed and borderless.
    ///
    /// AppKit is the only party involved — there is no window manager to ask, as
    /// on Win32 and unlike X11 — so this either succeeds or the screen it named
    /// is gone.
    ///
    /// # Errors
    ///
    /// [`ShellError::NoSuchMonitor`] if the named screen was detached since
    /// [`monitors`](crate::Shell::monitors) was called, or
    /// [`ShellError::Backend`] if there is no screen at all to be borderless on.
    pub(in super::super) fn apply_mode(
        &mut self,
        handle: crate::WindowId,
        mode: DisplayMode,
    ) -> Result<(), ShellError> {
        let state = self.window(handle)?;
        let window = state.window;
        let resizable = state.resizable;
        let saved = state.saved;

        // The screen a borderless window will cover, decided **before anything
        // moves**. `Some` here is exactly the borderless case.
        //
        // Reading it up front is what makes the ordering below possible, and it
        // is a better answer than the read-back this used to do afterwards: for
        // `Borderless { monitor: Some(id) }` the target is `id` by definition,
        // and for `None` it is the screen the window is on right now — which is
        // the very rectangle the frame is computed from. Neither needs the window
        // to have moved first.
        let target = match mode {
            DisplayMode::Borderless { monitor } => Some(self.borderless_target(window, monitor)?),
            DisplayMode::Windowed => None,
        };

        // **The window's placement is captured before anything touches it**, and
        // before the presentation options above all. Those move the window, so a
        // capture taken after them would remember the *creation* frame rather
        // than where the player had the window — which is the exact corruption
        // this ordering fix exists to stop, reintroduced through the back door
        // as the way back. It used to sit inside the borderless arm, where it
        // was safe only because `refresh_presentation` ran later; hoisting the
        // options without hoisting this would have swapped one silent defect for
        // another.
        //
        // `target.is_some()` is the borderless case, and `saved.is_none()` keeps
        // the first capture: two borderless flips in a row must not overwrite the
        // windowed placement with a borderless one.
        if target.is_some() && saved.is_none() {
            // SAFETY: a live window; both are accessors.
            let captured = unsafe {
                Saved {
                    mask: ffi::msg_usize(window, ffi::sel(c"styleMask")),
                    frame: ffi::msg_rect(window, ffi::sel(c"frame")),
                }
            };
            crcbl_core::log::debug!("borderless: saved the windowed placement {captured:?}");
            self.window_mut(handle)?.saved = Some(captured);
        }

        // **The placement both legs will apply, decided before any of it is
        // applied.** Hoisting this out of the two arms is what lets the three
        // AppKit steps below read as the single ordered sequence they have to
        // be; buried in a `match`, the ordering rule was expressible only twice
        // and enforceable neither time.
        let (new_mask, new_frame) = match target {
            Some(screen) => (geometry::style_mask(mode, resizable), screen.frame),
            None => {
                let restored = match self.window_mut(handle)?.saved.take() {
                    Some(saved) => saved,
                    None => {
                        // **A window created borderless has nothing saved**, and
                        // there is nothing dishonest to do about it: it has never
                        // had a titled style or a windowed rectangle. So one is
                        // built — the windowed mask, and `WindowDesc::size`
                        // centred on the screen it is covering. Without this the
                        // mask would stay borderless while the effective mode
                        // said windowed, which is the seam reporting a mode the
                        // window is not in.
                        //
                        // **`WindowDesc::size` is a client area, and a titled
                        // frame is taller than one.** Creation hands the
                        // rectangle to `initWithContentRect:`; here it becomes a
                        // `setFrame:` rectangle, so AppKit is asked for the frame
                        // the windowed mask carries around that content. Using
                        // the content rectangle *as* the frame is what leaves the
                        // client area a title bar short of what was asked for.
                        let state = self.window(handle)?;
                        let mask = geometry::style_mask(DisplayMode::Windowed, resizable);
                        let size = geometry::points(state.requested_size);
                        let frame =
                            frame_for_content(mask, NSRect::new(0.0, 0.0, size.width, size.height));
                        let wanted = frame.size;
                        let area = self
                            .screen_of(window)
                            .and_then(|id| self.screens.iter().find(|screen| screen.id == id))
                            .map_or(
                                NSRect::new(0.0, 0.0, wanted.width, wanted.height),
                                |screen| geometry::centred(screen.visible, wanted),
                            );
                        Saved { mask, frame: area }
                    }
                };
                (restored.mask, restored.frame)
            }
        };

        // The effective mode has to be settled before the options, because
        // `refresh_presentation` decides from it.
        let state = self.window_mut(handle)?;
        state.effective_mode = match target {
            Some(screen) => DisplayMode::Borderless {
                monitor: Some(screen.id),
            },
            None => DisplayMode::Windowed,
        };

        // ===================================================================
        // The ordered sequence. **Mask, then options, then frame.** Both of the
        // first two reposition the window and the third is the one that has to
        // survive, so the frame is last and nothing below it may move the
        // window. See the ordering rule in the [module docs](super); this is the
        // block it is about, and reordering these three lines is how the defect
        // it describes comes back.
        // ===================================================================

        // SAFETY: a live window; `setStyleMask:` takes an `NSUInteger`, and the
        // two accessors beside it take nothing.
        unsafe {
            ffi::msg_set_usize(window, ffi::sel(c"setStyleMask:"), new_mask);
            // The mask the window actually carries, the frame it moved to, and
            // whether the view still has the keyboard — this one call changes
            // all three, and each was a defect once.
            crcbl_core::log::debug!(
                "apply_mode: after setStyleMask: asked {new_mask:#x}, carries {:#x}, frame {:?}, \
                 view has the keyboard {}",
                ffi::msg_usize(window, ffi::sel(c"styleMask")),
                ffi::msg_rect(window, ffi::sel(c"frame")),
                view_has_focus(window)
            );
        }

        // **Second, not first and not last.** Last is the original defect, and
        // it is measured. First — before the mask — is what raised
        // `NSInvalidArgumentException` through Rust and aborted the process with
        // SIGTRAP, which is why there are three positions here rather than two.
        self.refresh_presentation();
        crcbl_core::log::debug!(
            "apply_mode: after refresh_presentation (options {:?}) the frame is {:?}",
            // SAFETY: the main thread, with `set_mode`'s pool in scope.
            unsafe { presentation_options() }.map(|options| format!("{options:#x}")),
            // SAFETY: a live `NSWindow` this shell owns; `frame` is an accessor.
            unsafe { ffi::msg_rect(window, ffi::sel(c"frame")) }
        );

        // **Last.** Everything that repositions a window has now happened.
        //
        // SAFETY: a live window; `nil` is the documented sender for
        // `makeKeyAndOrderFront:`, `isVisible` is an accessor taking nothing,
        // and `focus_content_view` documents what it needs.
        unsafe {
            set_frame(window, new_frame);
            if target.is_some() && ffi::msg_bool(window, ffi::sel(c"isVisible")) {
                // A window that was key stays key, but a borderless one has to
                // be told to come forward again on some systems — and asking
                // twice costs nothing. Ordering front was measured **not** to
                // move the window: a re-assert placed after it read
                // `from [0,0,1024,768]`, an exact no-op.
                //
                // **Guarded by `isVisible`**: a window hidden with
                // `set_visible(false)` (or created `visible: false`) must stay
                // hidden across a mode change. Win32 carries `WS_VISIBLE`
                // across the style change, and creation already guards its show
                // behind `desc.visible`; without the check,
                // `set_mode(Borderless)` pops the hidden window on screen and
                // takes key focus, and `window_state().visible` reports true
                // for a window nobody showed.
                ffi::msg1_void(window, ffi::sel(c"makeKeyAndOrderFront:"), ptr::null_mut());
            }

            // **The keyboard, last of all.** `setStyleMask:` above takes the
            // first responder off the content view — measured, on both legs —
            // and nothing between there and here gives it back, so a mode
            // change without this leaves the window swallowing every keystroke.
            //
            // *Last* rather than immediately after the mask, for the same
            // reason the frame is last: it is a state that has to survive, and
            // putting it after everything means nothing in this sequence can
            // take it away again. It is **not** covered by the rule that reads
            // of the window's geometry belong above the sequence — it reads the
            // content view and the responder chain, and neither the mask, the
            // options nor the frame invalidates those.
            focus_content_view(window);
        }

        // **The tail keeps its bracket readings**, which are what found the
        // ordering defect and are what make a reintroduction of it obvious:
        // anything added below that repositions the window shows up as a frame
        // that changed after the arm set it. Nothing here may reposition the
        // window. `size_layer` was measured not to — it sets the layer's scale
        // and drawable size and touches no geometry of the window's — and
        // `refresh_presentation`, which does, has moved above the arm where it
        // belongs.
        //
        // SAFETY: a live window.
        let scale = unsafe { backing_scale(window) };
        let state = self.window_mut(handle)?;
        state.scale = scale;
        // SAFETY: the layer and its host view are alive for as long as the
        // window is, and this is the same thread that created them.
        unsafe { size_layer(state.layer, state.view, scale) };

        // **The state this function promises, read back at its exit.** One
        // reading rather than the per-statement bracket the hunt needed: the
        // steps above each print what they changed, so a disagreement here and
        // agreement there localises a regression to the tail in one run.
        //
        // SAFETY: a live `NSWindow` this shell owns, on the main thread.
        crcbl_core::log::debug!(
            "apply_mode: {mode:?} done — frame {:?}, view has the keyboard {}",
            unsafe { ffi::msg_rect(window, ffi::sel(c"frame")) },
            unsafe { view_has_focus(window) }
        );
        Ok(())
    }

    /// The screen a borderless window should cover.
    ///
    /// A named screen is looked up in the enumeration — so a detached one is a
    /// clean [`ShellError::NoSuchMonitor`] rather than a window moved to
    /// nowhere — and `None` means the screen the window is already on, which is
    /// what [`DisplayMode::Borderless`]'s field documents.
    ///
    /// **The whole [`Screen`] rather than its rectangle**, because the caller
    /// needs both halves and needs them at the same moment: the frame to place
    /// the window with, and the [`MonitorId`] to record as the effective mode —
    /// which has to be settled *before* anything moves, since the presentation
    /// options are derived from it and must be applied first. Returning only the
    /// rectangle is what forced the id to be recovered afterwards by reading the
    /// screen back off the window, and that read is the reason the effective mode
    /// used to be assigned in a tail.
    fn borderless_target(
        &self,
        window: Id,
        monitor: Option<MonitorId>,
    ) -> Result<Screen, ShellError> {
        if let Some(monitor) = monitor {
            return self
                .screens
                .iter()
                .find(|screen| screen.id == monitor)
                .copied()
                .ok_or(ShellError::NoSuchMonitor(monitor.0));
        }
        self.screen_of(window)
            .and_then(|id| self.screens.iter().find(|screen| screen.id == id))
            // A hotplug between `[window screen]` and the enumeration this shell
            // holds: the primary is a better answer than a failure.
            .or_else(|| self.screens.first())
            .copied()
            .ok_or_else(|| {
                ShellError::Backend(
                    "there is no display to place a borderless window on".to_string(),
                )
            })
    }
}

/// `-[NSApp presentationOptions]`, asked of AppKit rather than read out of this
/// shell's record of what it last requested.
///
/// The distinction is the point: `refresh_presentation` early-returns when its
/// computed options match the cached copy, so the cache says what was *intended*
/// and only AppKit says what is in force. `None` means there is no
/// `NSApplication`, which cannot happen with a window open and is reported
/// rather than papered over.
///
/// # Safety
///
/// The main thread, with an autorelease pool in scope.
unsafe fn presentation_options() -> Option<usize> {
    let class = ffi::class(c"NSApplication")?;
    // SAFETY: a class method returning the singleton the runtime keeps for the
    // life of the process.
    let app = unsafe { ffi::msg(class, ffi::sel(c"sharedApplication")) };
    // SAFETY: a live `NSApplication`; the accessor takes no arguments and
    // answers an `NSUInteger`.
    (!app.is_null()).then(|| unsafe { ffi::msg_usize(app, ffi::sel(c"presentationOptions")) })
}

/// Whether the window's first responder is its own content view.
///
/// A pointer comparison rather than a class name, because it needs no runtime
/// entry point this module does not already have and answers the only question
/// that matters: `sendEvent:` delivers key events to the first responder, and a
/// window that is its own first responder receives every keystroke and hands the
/// view none.
///
/// # Safety
///
/// `window` must be a live `NSWindow`, on the main thread.
unsafe fn view_has_focus(window: Id) -> bool {
    // SAFETY: two `NSWindow` accessors on a live window, both answering objects
    // the window owns.
    unsafe {
        let responder = ffi::msg(window, ffi::sel(c"firstResponder"));
        let content = ffi::msg(window, ffi::sel(c"contentView"));
        !responder.is_null() && responder == content
    }
}

/// `setFrame:display:` with `display: YES`, and a warning if the window did not
/// go there.
///
/// A helper because the signature is long enough to be worth writing once, and
/// because `display: NO` — which is the tempting choice for something that is
/// about to be redrawn anyway — leaves the old frame on screen until the next
/// event, which reads as a laggy mode switch.
///
/// # The readback is here because the seam cannot see a position
///
/// `setFrame:display:` is not obliged to apply what it is given, and when it
/// declines it does so **silently and by moving the origin while keeping the
/// size** — see the [module docs](super) on `constrainFrameRect:toScreen:`, which
/// is the mechanism that shipped a screen-sized borderless window at the wrong
/// place. Nothing downstream can notice: [`WindowState`](crate::WindowState)
/// carries an extent and no origin, so every layer above this one would keep
/// reporting a perfectly correct size.
///
/// So this asks the window where it actually ended up. **All three rectangles
/// are reported** — where the window was, what was asked for, and where it
/// landed — because they distinguish causes that need opposite fixes and a
/// message carrying only the last two cannot:
///
/// * *before* and *applied* identical, *asked* different: the call did nothing.
/// * *applied* has the asked size at the *before* origin: the origin did not
///   arrive or was overruled — an `NSRect` is an HFA passed in `v0`–`v3` on this
///   ABI, so a wrong function type corrupts it exactly this quietly, and
///   `constrainFrameRect:toScreen:` overrules it exactly this quietly too.
/// * *applied* equals *asked*: this call is innocent and whatever moved the
///   window did it later.
///
/// # Safety
///
/// `window` must be a live `NSWindow`, on the main thread.
unsafe fn set_frame(window: Id, frame: NSRect) {
    // SAFETY: a live window; `frame` is an accessor returning an `NSRect`.
    let before = unsafe { ffi::msg_rect(window, ffi::sel(c"frame")) };
    // SAFETY: an `NSWindow` setter taking an `NSRect` and a `BOOL`.
    let send: unsafe extern "C" fn(Id, Sel, NSRect, ObjcBool) = unsafe { ffi::msg_send() };
    unsafe { send(window, ffi::sel(c"setFrame:display:"), frame, YES) };
    // SAFETY: as the read above.
    let applied = unsafe { ffi::msg_rect(window, ffi::sel(c"frame")) };

    crcbl_core::log::debug!("setFrame:display: from {before:?} asked {frame:?} landed {applied:?}");
    if !frame_was_honoured(before, frame, applied) {
        crcbl_core::log::warn!(
            "-[NSWindow setFrame:display:] did not take: the window was at {before:?}, was asked \
             for {frame:?}, and is at {applied:?}. Either the size did not arrive, or the origin \
             stayed exactly where it was — CrcblWindow overrides constrainFrameRect:toScreen: to \
             stop AppKit moving the origin, so if that override is installed the argument itself \
             is the suspect. A position a fraction of a point from the request is AppKit aligning \
             the frame to the display, and is not what this reports"
        );
    }
}

/// Whether `-[NSWindow setFrame:display:]` honoured `asked`.
///
/// **AppKit is entitled to align a frame to the display, so an origin can come
/// back a fraction of a point from one that was applied perfectly.**
/// `geometry::centred` produces origins like `y = 389.5` and `setFrame:` lands
/// them on the whole point the frame is aligned to. Comparing the two rectangles
/// for equality reports that as the failure the readback above exists to catch,
/// which is how a correct placement drew its warning on 2026-09-11:
///
/// ```text
/// was asked for NSRect { origin: { x: 708.0, y: 389.5 }, size: { 640.0, 512.0 } },
/// and is at      NSRect { origin: { x: 708.0, y: 389.0 }, size: { 640.0, 512.0 } }
/// ```
///
/// The two cases worth reporting are the ones nothing else can see: a **size**
/// that did not arrive, and an origin that **stayed exactly where it was** while
/// a different one was asked for — the silent drop `constrainFrameRect:toScreen:`
/// used to cause. A rounded origin is neither, and neither is a call that asked
/// for the rectangle the window already had.
fn frame_was_honoured(before: NSRect, asked: NSRect, applied: NSRect) -> bool {
    let size_arrived =
        applied.size.width == asked.size.width && applied.size.height == asked.size.height;
    let origin_dropped = applied.origin.x == before.origin.x
        && applied.origin.y == before.origin.y
        && (asked.origin.x != before.origin.x || asked.origin.y != before.origin.y);
    size_arrived && !origin_dropped
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    /// A placement AppKit aligned to the display is not a failure.
    ///
    /// The rectangle is the one from the born-borderless flip of 2026-09-11:
    /// `geometry::centred` asked for `y = 389.5` and `setFrame:` landed `389.0`
    /// with the size intact. Equality called that a dropped origin.
    #[test]
    fn a_frame_appkit_aligned_is_honoured() {
        let before = NSRect::new(0.0, 0.0, 2056.0, 1361.0);
        let asked = NSRect::new(708.0, 389.5, 640.0, 512.0);
        let applied = NSRect::new(708.0, 389.0, 640.0, 512.0);
        assert!(
            frame_was_honoured(before, asked, applied),
            "a fraction of a point is AppKit aligning the frame, not dropping the origin"
        );
    }

    /// And the silent drop this readback exists for still is one, at the size
    /// that was asked for — the shape `constrainFrameRect:toScreen:` produced.
    #[test]
    fn an_origin_left_where_it_was_is_not_honoured() {
        let before = NSRect::new(0.0, 0.0, 2056.0, 1361.0);
        let asked = NSRect::new(708.0, 389.5, 640.0, 512.0);
        let applied = NSRect::new(0.0, 0.0, 640.0, 512.0);
        assert!(!frame_was_honoured(before, asked, applied));
    }

    /// As is a size that never arrived, which is the other half of the message.
    #[test]
    fn a_size_that_did_not_arrive_is_not_honoured() {
        let before = NSRect::new(0.0, 0.0, 640.0, 480.0);
        let asked = NSRect::new(0.0, 0.0, 1024.0, 768.0);
        let applied = NSRect::new(0.0, 0.0, 640.0, 480.0);
        assert!(!frame_was_honoured(before, asked, applied));
    }

    /// A call that asked for the rectangle the window already has is innocent,
    /// even though its origin did not move.
    #[test]
    fn a_placement_that_changes_nothing_is_honoured() {
        let same = NSRect::new(100.0, 200.0, 640.0, 480.0);
        assert!(frame_was_honoured(same, same, same));
    }
}
