//! State shared between [`Win32Shell`](super::super::Win32Shell) and its
//! window procedure.

use core::cell::{
    Cell,
    RefCell,
};
use std::collections::VecDeque;
use std::path::PathBuf;

use crate::AspectRatio;

#[cfg(doc)]
use super::super::dnd;
use super::super::events::{
    RawEvent,
    enqueue,
};
use super::super::ffi::{
    Handle,
    Rect,
};
use super::super::geometry::{
    Frame,
    Track,
};
#[cfg(doc)]
use super::super::pointer;
#[cfg(doc)]
use super::key;

/// The numbers the window procedure answers a synchronous message from.
///
/// Precomputed by the shell whenever the constraints, the style or the DPI
/// change, because working them out needs `AdjustWindowRectExForDpi` and the
/// procedure must not call into the system beyond answering.
#[derive(Clone, Copy, Debug)]
pub(in super::super) struct Limits {
    /// Which window.
    pub hwnd: isize,
    /// Interactive resize limits, in window pixels.
    pub track: Track,
    /// The aspect lock, if one was asked for.
    pub aspect: Option<AspectRatio>,
    /// The window's non-client padding at its current style and DPI.
    pub frame: Frame,
}

/// A window's cursor shape, for the one message allowed to set it.
///
/// Recorded by [`set_cursor`](crate::Shell::set_cursor) and read by
/// `WM_SETCURSOR`. Hiding is **not** here: it is `ShowCursor`'s reference count,
/// which is per thread rather than per window and belongs to the shell.
#[derive(Clone, Copy, Debug)]
pub(in super::super) struct Shape {
    /// Which window.
    pub hwnd: isize,
    /// The `HCURSOR`, owned by the system — a stock cursor from `LoadCursorW`,
    /// which must not be destroyed.
    pub cursor: Handle,
}

/// The paths one `WM_DROPFILES` carried.
///
/// Kept beside the event queue rather than in it, because a [`RawEvent`] is
/// `Copy` and this is not — see [`dnd`] for why the reading cannot be deferred
/// to the pump either. [`RawEvent::FilesDropped`] is the marker that keeps this
/// in order relative to everything else the procedure saw.
#[derive(Clone, Debug)]
pub(in super::super) struct FileDrop {
    /// Which window, so a marker claims its own payload.
    pub hwnd: isize,
    /// The dropped paths, one [`DroppedFile`](crate::ShellEvent::DroppedFile)
    /// each. May be empty for a drop of nothing this backend could decode.
    pub paths: Vec<PathBuf>,
    /// Client x of the drop point.
    pub x: i32,
    /// Client y.
    pub y: i32,
}

/// The composition string one `WM_IME_COMPOSITION` carried.
///
/// Beside the queue rather than in it for the reason [`FileDrop`] is: a
/// [`RawEvent`] is `Copy` and a string is not, and the string belongs to the
/// input context *now* — by the time the pump runs, the next keystroke may have
/// changed it. [`RawEvent::Preedit`] is the marker that claims it.
#[derive(Clone, Debug)]
pub(in super::super) struct Preedit {
    /// Which window, so a marker claims its own payload.
    pub hwnd: isize,
    /// The composition, as UTF-16 code units; empty when it ended.
    pub units: Vec<u16>,
    /// The input method's cursor, as a code unit index, if it said.
    pub cursor: Option<usize>,
}

/// The result string one `WM_IME_COMPOSITION` committed.
///
/// Beside the queue for the reason [`Preedit`] is, and read in the procedure
/// for the same one: the input context's result is gone by the next keystroke.
/// [`RawEvent::Commit`] is the marker that claims it.
#[derive(Clone, Debug)]
pub(in super::super) struct Commit {
    /// Which window, so a marker claims its own payload.
    pub hwnd: isize,
    /// The committed string, as UTF-16 code units.
    pub units: Vec<u16>,
}

/// Removes and returns the oldest payload in `queue` that `owned` accepts.
///
/// What the `take_*` methods on [`Shared`] have in common: each payload queue
/// is matched by window, oldest first, for the reason
/// [`take_drop`](Shared::take_drop) gives.
fn take_oldest<T>(queue: &RefCell<VecDeque<T>>, owned: impl Fn(&T) -> bool) -> Option<T> {
    let mut queue = queue.borrow_mut();
    let index = queue.iter().position(owned)?;
    queue.remove(index)
}

/// What the shell and its window procedure share.
///
/// Owned by the shell as an `Rc`, and reached by the procedure as a raw pointer
/// out of `GWLP_USERDATA`. The soundness argument is one sentence and the shell
/// is what has to keep it true: **every window is destroyed before this is
/// dropped**, so no procedure can run after the allocation goes away. See
/// [`Win32Shell::drop`](super::super::Win32Shell).
///
/// The four `Cell`s are the state the *procedure* owns rather than the shell,
/// because each answers a question the procedure has to act on before it
/// returns — see the [module docs](super). They are `Cell` rather than `RefCell`
/// because each is one `Copy` value: there is no borrow to be held across a call
/// back into the system, which is the hazard the `RefCell`s carry.
#[derive(Debug, Default)]
pub(in super::super) struct Shared {
    events: RefCell<Vec<RawEvent>>,
    limits: RefCell<Vec<Limits>>,
    shapes: RefCell<Vec<Shape>>,
    /// Drop payloads, oldest first, each claimed by the
    /// [`FilesDropped`](RawEvent::FilesDropped) marker that was pushed with it.
    drops: RefCell<VecDeque<FileDrop>>,
    /// Composition payloads, oldest first, each claimed by the
    /// [`Preedit`](RawEvent::Preedit) marker that was pushed with it.
    preedits: RefCell<VecDeque<Preedit>>,
    /// Committed results, oldest first, each claimed by the
    /// [`Commit`](RawEvent::Commit) marker that was pushed with it.
    commits: RefCell<VecDeque<Commit>>,
    /// Each window's text input area, in client pixels, as
    /// [`set_text_input_area`](crate::Shell::set_text_input_area) last said.
    /// Re-applied when a composition starts, because an input method is free
    /// to forget a placement between compositions.
    input_areas: RefCell<Vec<(isize, Rect)>>,
    /// The popups the pointer passes through, answered `HTTRANSPARENT` in
    /// `WM_NCHITTEST`.
    pub(super) passthrough: RefCell<Vec<isize>>,
    /// The panels the shell accepted as appbars, which owe it a message when
    /// they are activated or move; see `panel::owed_to_shell`.
    appbars: RefCell<Vec<isize>>,
    /// The window `TrackMouseEvent` is currently armed for, or zero.
    ///
    /// Also the answer to "is the pointer inside?", which is the only way to
    /// derive the entry Windows does not send.
    tracked: Cell<isize>,
    /// The window holding the mouse capture, and which buttons are down on it.
    ///
    /// A mask rather than a count; [`pointer::button_bit`] says why.
    capture: Cell<(isize, u32)>,
    /// The window the cursor is clipped to, or zero.
    ///
    /// Kept across a focus loss — the clip is *released* there and re-applied
    /// when focus comes back — so this records what the shell asked for rather
    /// than what the system currently has.
    clipped: Cell<isize>,
    /// The window holding this thread's keyboard focus, from `WM_SETFOCUS` and
    /// `WM_KILLFOCUS`, or zero.
    ///
    /// Not the same as having the keyboard: a window can hold its thread's
    /// focus while another process holds the foreground, which is where a
    /// panel refused the foreground is left. See [`focus_change`].
    pub(super) keyboard: Cell<isize>,
    /// The window last reported focused through
    /// [`Focus`](RawEvent::Focus), or zero.
    focused: Cell<isize>,
    /// Each window's UI Automation adapter; see [`access`](super::super::access).
    #[cfg(all(target_os = "windows", feature = "accesskit"))]
    access: super::super::access::Adapters,
}

impl Shared {
    /// Records something the window procedure saw.
    pub(super) fn push(&self, event: RawEvent) {
        enqueue(&mut self.events.borrow_mut(), event);
    }

    /// Whether anything has been recorded since the last
    /// [`take_events`](Self::take_events).
    #[cfg(target_os = "windows")]
    pub(in super::super) fn has_events(&self) -> bool {
        !self.events.borrow().is_empty()
    }

    /// Takes everything recorded since the last call.
    ///
    /// Takes rather than drains, so the borrow ends before the caller starts
    /// resolving handles — which may call back into the system and therefore
    /// into the procedure.
    pub(in super::super) fn take_events(&self) -> Vec<RawEvent> {
        core::mem::take(&mut self.events.borrow_mut())
    }

    /// Records the paths a `WM_DROPFILES` carried, for the marker pushed with
    /// it to claim.
    pub(super) fn push_drop(&self, drop: FileDrop) {
        self.drops.borrow_mut().push_back(drop);
    }

    /// Takes the oldest drop payload recorded for `hwnd`.
    ///
    /// Matched by window rather than taken from the front, so that a payload
    /// discarded by [`forget`](Self::forget) — the window died before the pump
    /// reached its marker — cannot hand the *next* window's paths to a marker
    /// that is not theirs.
    pub(in super::super) fn take_drop(&self, hwnd: isize) -> Option<FileDrop> {
        take_oldest(&self.drops, |drop| drop.hwnd == hwnd)
    }

    /// Publishes the numbers the procedure answers `WM_GETMINMAXINFO` and
    /// `WM_SIZING` from, replacing any earlier ones for the same window.
    pub(in super::super) fn set_limits(&self, limits: Limits) {
        let mut table = self.limits.borrow_mut();
        match table.iter_mut().find(|known| known.hwnd == limits.hwnd) {
            Some(known) => *known = limits,
            None => table.push(limits),
        }
    }

    /// Drops everything recorded for a window, on the way out.
    ///
    /// Every table **and** every `Cell` that could still name it: an `HWND`
    /// value is handed to a new window after the old one dies, so a leftover
    /// clip or capture target would be applied to whichever window inherits the
    /// number.
    pub(in super::super) fn forget(&self, hwnd: isize) {
        self.limits.borrow_mut().retain(|known| known.hwnd != hwnd);
        self.shapes.borrow_mut().retain(|known| known.hwnd != hwnd);
        self.drops.borrow_mut().retain(|drop| drop.hwnd != hwnd);
        self.preedits
            .borrow_mut()
            .retain(|preedit| preedit.hwnd != hwnd);
        self.commits
            .borrow_mut()
            .retain(|commit| commit.hwnd != hwnd);
        self.input_areas
            .borrow_mut()
            .retain(|&(known, _)| known != hwnd);
        self.passthrough.borrow_mut().retain(|&known| known != hwnd);
        self.appbars.borrow_mut().retain(|&known| known != hwnd);
        if self.tracked.get() == hwnd {
            self.tracked.set(0);
        }
        if self.capture.get().0 == hwnd {
            self.capture.set((0, 0));
        }
        if self.clipped.get() == hwnd {
            self.clipped.set(0);
        }
        if self.keyboard.get() == hwnd {
            self.keyboard.set(0);
        }
        if self.focused.get() == hwnd {
            self.focused.set(0);
        }
        #[cfg(all(target_os = "windows", feature = "accesskit"))]
        self.access.close(hwnd);
    }

    /// The windows' accessibility adapters.
    #[cfg(all(target_os = "windows", feature = "accesskit"))]
    pub(in super::super) fn access(&self) -> &super::super::access::Adapters {
        &self.access
    }

    /// Makes the pointer pass through `hwnd`; see [`passthrough`](Self).
    pub(in super::super) fn set_passthrough(&self, hwnd: isize) {
        self.passthrough.borrow_mut().push(hwnd);
    }

    /// Records whether `hwnd` is registered as an appbar.
    #[cfg(any(target_os = "windows", test))]
    pub(in super::super) fn set_appbar(&self, hwnd: isize, registered: bool) {
        let mut appbars = self.appbars.borrow_mut();
        appbars.retain(|&known| known != hwnd);
        if registered {
            appbars.push(hwnd);
        }
    }

    /// Whether `hwnd` is registered as an appbar.
    #[cfg(any(target_os = "windows", test))]
    pub(super) fn is_appbar(&self, hwnd: isize) -> bool {
        self.appbars.borrow().contains(&hwnd)
    }

    /// A window's limits, by value so no borrow outlives the lookup.
    pub(super) fn limits_for(&self, hwnd: isize) -> Option<Limits> {
        self.limits
            .borrow()
            .iter()
            .find(|known| known.hwnd == hwnd)
            .copied()
    }

    /// Publishes the cursor `WM_SETCURSOR` will set for a window.
    pub(in super::super) fn set_shape(&self, shape: Shape) {
        let mut table = self.shapes.borrow_mut();
        match table.iter_mut().find(|known| known.hwnd == shape.hwnd) {
            Some(known) => *known = shape,
            None => table.push(shape),
        }
    }

    /// Records a composition string, for the marker pushed with it to claim.
    pub(super) fn push_preedit(&self, preedit: Preedit) {
        self.preedits.borrow_mut().push_back(preedit);
    }

    /// Takes the oldest composition recorded for `hwnd`, matched by window for
    /// the reason [`take_drop`](Self::take_drop) is.
    pub(in super::super) fn take_preedit(&self, hwnd: isize) -> Option<Preedit> {
        take_oldest(&self.preedits, |preedit| preedit.hwnd == hwnd)
    }

    /// Records a committed result, for the marker pushed with it to claim.
    pub(super) fn push_commit(&self, commit: Commit) {
        self.commits.borrow_mut().push_back(commit);
    }

    /// Takes the oldest result recorded for `hwnd`, matched by window for the
    /// reason [`take_drop`](Self::take_drop) is.
    pub(in super::super) fn take_commit(&self, hwnd: isize) -> Option<Commit> {
        take_oldest(&self.commits, |commit| commit.hwnd == hwnd)
    }

    /// Publishes a window's text input area, or clears it with `None`.
    pub(in super::super) fn set_input_area(&self, hwnd: isize, area: Option<Rect>) {
        let mut table = self.input_areas.borrow_mut();
        table.retain(|&(known, _)| known != hwnd);
        if let Some(area) = area {
            table.push((hwnd, area));
        }
    }

    /// A window's text input area, by value.
    pub(super) fn input_area_for(&self, hwnd: isize) -> Option<Rect> {
        self.input_areas
            .borrow()
            .iter()
            .find(|&&(known, _)| known == hwnd)
            .map(|&(_, area)| area)
    }

    /// A window's cursor, or `None` to leave the class cursor alone.
    pub(super) fn shape_for(&self, hwnd: isize) -> Option<Handle> {
        self.shapes
            .borrow()
            .iter()
            .find(|known| known.hwnd == hwnd)
            .map(|known| known.cursor)
    }

    /// Records a movement at (`x`, `y`) in `hwnd`, and answers whether the
    /// pointer has just arrived there.
    ///
    /// `true` exactly once per entry, which is the moment to arm
    /// `TrackMouseEvent`; an arrival queues the
    /// [`PointerFocus`](RawEvent::PointerFocus) entry edge.
    ///
    /// **An arrival is also the leave of the window the pointer came from**,
    /// queued first. The pointer is in one place, so two windows cannot both
    /// be tracked, and once this one is that window's own `WM_MOUSELEAVE` is
    /// stale by [`leave`](Self::leave)'s rule whenever it comes; without the
    /// leave here, a pointer that crossed into another of this thread's
    /// windows — a tooltip shown under it — and then off the desktop's every
    /// window left the first one entered for good.
    pub(super) fn enter(&self, hwnd: isize, x: i32, y: i32, millis: u32) -> bool {
        let left = self.tracked.replace(hwnd);
        if left == hwnd {
            return false;
        }
        if left != 0 {
            self.push(RawEvent::PointerFocus {
                hwnd: left,
                entered: false,
                x: 0,
                y: 0,
                millis,
            });
        }
        self.push(RawEvent::PointerFocus {
            hwnd,
            entered: true,
            x,
            y,
            millis,
        });
        true
    }

    /// Whether a `WM_MOUSELEAVE` belongs to the window currently tracked.
    ///
    /// A leave for a window we are not tracking is a stale one-shot from before
    /// the last entry, and reporting it would tell a consumer the pointer left a
    /// window it is currently inside.
    pub(super) fn leave(&self, hwnd: isize) -> bool {
        if self.tracked.get() != hwnd {
            return false;
        }
        self.tracked.set(0);
        true
    }

    /// Records a button going down; `true` when the capture must be taken.
    ///
    /// A press in a *different* window replaces the mask rather than merging
    /// into it: the previous window's buttons cannot still be down if the
    /// pointer is here, and merging would leave a bit set that no release ever
    /// clears — a capture that is never given back.
    pub(super) fn press(&self, hwnd: isize, bit: u32) -> bool {
        let (holder, held) = self.capture.get();
        if holder != hwnd {
            self.capture.set((hwnd, bit));
            return true;
        }
        self.capture.set((hwnd, held | bit));
        held == 0
    }

    /// Records a button coming up; `true` when the capture must be released.
    pub(super) fn release(&self, hwnd: isize, bit: u32) -> bool {
        let (holder, held) = self.capture.get();
        if holder != hwnd {
            // A release with no press — a button held down before this window
            // existed, or one whose press went to another application.
            return false;
        }
        let held = held & !bit;
        if held == 0 {
            self.capture.set((0, 0));
            return true;
        }
        self.capture.set((hwnd, held));
        false
    }

    /// Forgets the capture because somebody else took it.
    ///
    /// `WM_CAPTURECHANGED` arrives when another window grabs the mouse — a
    /// system menu, a drag from another application. Our mask would otherwise
    /// still say a button is down and the next release would try to give back a
    /// capture we no longer hold.
    pub(super) fn capture_lost(&self) {
        self.capture.set((0, 0));
    }

    /// Records which window the cursor is clipped to; zero for none.
    pub(in super::super) fn set_clipped(&self, hwnd: isize) {
        self.clipped.set(hwnd);
    }

    /// The window the cursor is clipped to, or zero.
    pub(in super::super) fn clipped(&self) -> isize {
        self.clipped.get()
    }

    /// Reports the keyboard moving, if it has, given the window `foreground`
    /// (as a [`key`]) that holds the foreground now; see [`focus_change`].
    /// Returns the windows that lost and gained it, for a caller with a clip
    /// to move.
    ///
    /// Asked on every message that can move either half and once per pump,
    /// so a change the messages did not show is reported a frame late rather
    /// than never.
    pub(in super::super) fn sync_focus(&self, foreground: isize) -> (Option<isize>, Option<isize>) {
        let (now, lost, gained) = focus_change(self.keyboard.get(), foreground, self.focused.get());
        self.focused.set(now);
        for (hwnd, focused) in [(lost, false), (gained, true)] {
            let Some(hwnd) = hwnd else { continue };
            self.push(RawEvent::Focus { hwnd, focused });
            // UI Automation's focus follows the window's. The adapter raises
            // what that changed after it has let go of its table, since the
            // raising may itself ask for the provider.
            #[cfg(all(target_os = "windows", feature = "accesskit"))]
            self.access.focus(hwnd, focused);
        }
        (lost, gained)
    }
}

/// Which window has the keyboard, and which lost and gained it since
/// `reported`: `(now, lost, gained)`, each a [`key`] and zero or `None` for no
/// window.
///
/// A window has the keyboard when it holds its thread's keyboard focus
/// (`keyboard`) **and** is the foreground window (`foreground`). The first half
/// alone is what `WM_SETFOCUS` says, and it is not enough: `ShowWindow` with
/// `SW_SHOWNORMAL` activates a window within its own thread, focus included,
/// even when the system refuses that thread the foreground — and then the
/// keys go to the foreground window while the shell would have said `Focus`.
/// Every window this backend makes is top-level, so the foreground window is
/// the focused one itself whenever it has the keyboard.
const fn focus_change(
    keyboard: isize,
    foreground: isize,
    reported: isize,
) -> (isize, Option<isize>, Option<isize>) {
    let now = if keyboard != 0 && keyboard == foreground {
        keyboard
    } else {
        0
    };
    if now == reported {
        return (now, None, None);
    }
    let lost = if reported == 0 { None } else { Some(reported) };
    let gained = if now == 0 { None } else { Some(now) };
    (now, lost, gained)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANEL: isize = 0x10;

    const OTHER: isize = 0x20;

    /// Another process's window holding the foreground.
    const ELSEWHERE: isize = 0x99;

    /// pikr's report on 0.3.0: an `Exclusive` panel shown while another
    /// process held the foreground took its thread's focus (`WM_SETFOCUS`)
    /// and was reported focused right after `FocusRefused`. Red when thread
    /// focus alone counts as the keyboard again.
    #[test]
    fn thread_focus_without_the_foreground_is_not_the_keyboard() {
        assert_eq!(focus_change(PANEL, ELSEWHERE, 0), (0, None, None));
        // The user clicks it: the foreground arrives, the focus is unchanged.
        assert_eq!(focus_change(PANEL, PANEL, 0), (PANEL, None, Some(PANEL)));
        // Unchanged since the last report: nothing to say.
        assert_eq!(focus_change(PANEL, PANEL, PANEL), (PANEL, None, None));
        // The foreground goes elsewhere before the focus does.
        assert_eq!(
            focus_change(PANEL, ELSEWHERE, PANEL),
            (0, Some(PANEL), None)
        );
        // The focus moves between this thread's windows.
        assert_eq!(
            focus_change(OTHER, OTHER, PANEL),
            (OTHER, Some(PANEL), Some(OTHER))
        );
        // No window of this thread holds the focus, whoever is foreground.
        assert_eq!(focus_change(0, 0, 0), (0, None, None));
    }

    /// The events `sync_focus` queues follow the same rule, once each, in
    /// loss-then-gain order, and `forget` drops a dead window's half of it.
    #[test]
    fn sync_focus_reports_each_change_once() {
        let shared = Shared::default();
        let focus = |hwnd, focused| RawEvent::Focus { hwnd, focused };

        shared.keyboard.set(PANEL);
        assert_eq!(shared.sync_focus(ELSEWHERE), (None, None));
        assert!(shared.take_events().is_empty(), "refused: nothing to say");

        assert_eq!(shared.sync_focus(PANEL), (None, Some(PANEL)));
        assert_eq!(shared.sync_focus(PANEL), (None, None));
        assert_eq!(shared.take_events(), [focus(PANEL, true)]);

        shared.keyboard.set(OTHER);
        assert_eq!(shared.sync_focus(OTHER), (Some(PANEL), Some(OTHER)));
        assert_eq!(
            shared.take_events(),
            [focus(PANEL, false), focus(OTHER, true)]
        );

        shared.forget(OTHER);
        assert_eq!(shared.sync_focus(OTHER), (None, None));
        assert!(
            shared.take_events().is_empty(),
            "a dead window loses nothing"
        );
    }

    #[test]
    fn an_appbar_is_known_until_removed_or_forgotten() {
        let shared = Shared::default();
        shared.set_appbar(0x10, true);
        shared.set_appbar(0x20, true);
        shared.set_appbar(0x20, true);
        assert!(shared.is_appbar(0x10) && shared.is_appbar(0x20));
        shared.set_appbar(0x20, false);
        assert!(!shared.is_appbar(0x20), "a removed appbar owes nothing");
        shared.forget(0x10);
        assert!(!shared.is_appbar(0x10), "nor does a dead one");
        shared.set_appbar(0x10, true);
        assert_eq!(*shared.appbars.borrow(), [0x10], "registered once each");
    }

    #[test]
    fn a_passthrough_popup_is_forgotten_with_its_window() {
        let shared = Shared::default();
        shared.set_passthrough(0x10);
        shared.set_passthrough(0x20);
        assert!(shared.passthrough.borrow().contains(&0x10));
        shared.forget(0x10);
        assert_eq!(*shared.passthrough.borrow(), [0x20]);
    }

    use crate::{
        LogicalSize,
        SizeConstraints,
    };

    const FRAME: Frame = Frame {
        width: 16,
        height: 39,
    };

    fn limits(hwnd: isize) -> Limits {
        Limits {
            hwnd,
            track: super::super::super::geometry::track_sizes(
                SizeConstraints::min(LogicalSize::new(320.0, 240.0)),
                1.0,
                FRAME,
            ),
            aspect: None,
            frame: FRAME,
        }
    }

    #[test]
    fn limits_are_replaced_per_window_and_forgotten_on_the_way_out() {
        let shared = Shared::default();
        shared.set_limits(limits(1));
        shared.set_limits(limits(2));
        assert_eq!(shared.limits_for(1).map(|found| found.hwnd), Some(1));

        // Replaced in place, not appended: a second `set_constraints` must not
        // leave the first answer for `WM_GETMINMAXINFO` to find.
        let mut updated = limits(1);
        updated.aspect = Some(AspectRatio::WIDESCREEN);
        shared.set_limits(updated);
        assert_eq!(shared.limits.borrow().len(), 2);
        assert_eq!(
            shared.limits_for(1).and_then(|found| found.aspect),
            Some(AspectRatio::WIDESCREEN)
        );

        // The two numbers `WM_GETMINMAXINFO` and `WM_SIZING` are answered
        // from, carried whole rather than recomputed in the procedure.
        let found = shared.limits_for(2).expect("still there");
        assert_eq!(found.frame, FRAME);
        assert_eq!(
            found.track.min,
            Some(super::super::super::ffi::Point {
                x: 320 + FRAME.width,
                y: 240 + FRAME.height
            })
        );

        shared.forget(1);
        assert!(shared.limits_for(1).is_none());
        assert!(shared.limits_for(2).is_some(), "one window, not the table");
    }

    #[test]
    fn the_pointer_enters_once_per_arrival_and_a_stale_leave_is_ignored() {
        // Windows sends no `WM_MOUSEENTER`, so the arrival is derived from the
        // first movement after a leave — which means the latch has to be right
        // or every mouse movement reports an entry.
        let shared = Shared::default();
        let focus = |hwnd, entered, x, y| RawEvent::PointerFocus {
            hwnd,
            entered,
            x,
            y,
            millis: 0,
        };
        assert!(shared.enter(1, 5, 6, 0), "the first movement is an arrival");
        assert!(
            !shared.enter(1, 7, 8, 0),
            "and the next two hundred are not"
        );
        assert!(!shared.enter(1, 9, 9, 0));
        assert_eq!(
            shared.take_events(),
            [focus(1, true, 5, 6)],
            "one entry, where it arrived, and no leave: it came from nowhere"
        );

        // The pointer is in one place, so moving to another window is a leave
        // of the first, reported here because its own one-shot is stale by the
        // time it fires.
        assert!(shared.enter(2, 3, 4, 0));
        assert_eq!(
            shared.take_events(),
            [focus(1, false, 0, 0), focus(2, true, 3, 4)],
            "the first window's leave, then the second's entry"
        );
        assert!(
            !shared.leave(1),
            "a leave for a window we stopped tracking is stale"
        );
        assert!(shared.leave(2));
        assert!(!shared.leave(2), "and it only fires once");
        // After a leave the next movement is an arrival again, from nowhere.
        assert!(shared.enter(2, 1, 1, 0));
        assert_eq!(shared.take_events(), [focus(2, true, 1, 1)]);

        // A window destroyed while the pointer was in it is not left: its
        // events would name a window the consumer has already been told is
        // gone.
        shared.forget(2);
        assert!(shared.enter(1, 2, 2, 0));
        assert_eq!(shared.take_events(), [focus(1, true, 2, 2)]);
    }

    #[test]
    fn the_capture_is_taken_on_the_first_button_and_given_back_on_the_last() {
        // The whole point of the mask: a two-button drag that releases one
        // button outside the window must not release the capture, or the second
        // release goes to whatever is underneath and the button stays down
        // forever from the consumer's point of view.
        let shared = Shared::default();
        const LEFT: u32 = 1;
        const RIGHT: u32 = 2;
        assert!(shared.press(1, LEFT), "the first press takes it");
        assert!(!shared.press(1, RIGHT), "the second does not take it twice");
        assert!(!shared.release(1, LEFT), "one button is still down");
        assert!(shared.release(1, RIGHT), "the last one gives it back");
        assert!(!shared.release(1, RIGHT), "and not a second time");

        // A release with no press — a button held before the window existed.
        // A counter would go negative here and never release again.
        assert!(!shared.release(1, LEFT));
        assert!(shared.press(1, LEFT), "which must still work afterwards");

        // A press in another window replaces rather than merging: the first
        // window's bit would otherwise never be cleared.
        assert!(shared.press(2, RIGHT));
        assert!(shared.release(2, RIGHT));

        // And somebody else taking the mouse clears the mask outright.
        assert!(shared.press(1, LEFT));
        shared.capture_lost();
        assert!(
            shared.press(1, RIGHT),
            "the next press takes the capture again"
        );
    }

    #[test]
    fn a_cursor_shape_is_replaced_per_window_and_read_back_for_wm_setcursor() {
        let shared = Shared::default();
        let arrow = 0x1234 as Handle;
        let beam = 0x5678 as Handle;
        assert_eq!(shared.shape_for(1), None, "nothing asked for yet");

        shared.set_shape(Shape {
            hwnd: 1,
            cursor: arrow,
        });
        shared.set_shape(Shape {
            hwnd: 2,
            cursor: beam,
        });
        assert_eq!(shared.shape_for(1), Some(arrow));
        assert_eq!(shared.shape_for(2), Some(beam));

        // Replaced in place: a second `set_cursor` must not leave the first
        // shape for `WM_SETCURSOR` to find.
        shared.set_shape(Shape {
            hwnd: 1,
            cursor: beam,
        });
        assert_eq!(shared.shape_for(1), Some(beam));
        assert_eq!(shared.shapes.borrow().len(), 2);
    }

    #[test]
    fn a_destroyed_window_leaves_nothing_behind_that_names_it() {
        // An `HWND` value is handed to a *new* window after the old one dies,
        // so a leftover clip or capture target would be applied to whichever
        // window inherits the number — and a leftover tracking latch would
        // suppress the new window's first pointer entry.
        let shared = Shared::default();
        shared.set_limits(limits(1));
        shared.set_shape(Shape {
            hwnd: 1,
            cursor: 0x1234 as Handle,
        });
        assert!(shared.enter(1, 0, 0, 0));
        assert!(shared.press(1, 1));
        shared.set_clipped(1);

        shared.forget(1);
        assert!(shared.limits_for(1).is_none());
        assert_eq!(shared.shape_for(1), None);
        assert_eq!(shared.clipped(), 0);
        assert!(
            shared.enter(1, 0, 0, 0),
            "the reused handle is a fresh arrival"
        );
        assert!(shared.press(1, 1), "and a fresh capture");

        // Another window's state is untouched.
        shared.set_clipped(2);
        shared.set_shape(Shape {
            hwnd: 2,
            cursor: 0x5678 as Handle,
        });
        shared.forget(1);
        assert_eq!(shared.clipped(), 2);
        assert!(shared.shape_for(2).is_some());
    }

    #[test]
    fn each_drop_marker_claims_its_own_payload_in_arrival_order() {
        // The pairing the `FilesDropped` marker depends on. Getting it wrong
        // hands one window's dropped files to another window's event, which is
        // an asset imported into the wrong scene rather than an error.
        let shared = Shared::default();
        let drop = |hwnd: isize, name: &str| FileDrop {
            hwnd,
            paths: vec![PathBuf::from(name)],
            x: 4,
            y: 5,
        };
        shared.push_drop(drop(1, "first"));
        shared.push_drop(drop(2, "other window"));
        shared.push_drop(drop(1, "second"));

        let first = shared.take_drop(1).expect("queued");
        assert_eq!(
            first.paths,
            [PathBuf::from("first")],
            "oldest first, per window"
        );
        assert_eq!(
            (first.x, first.y),
            (4, 5),
            "the drop point travels with its paths — `DroppedFile` carries both"
        );
        assert_eq!(
            shared.take_drop(1).expect("queued").paths,
            [PathBuf::from("second")]
        );
        assert!(shared.take_drop(1).is_none(), "and no third");
        assert_eq!(
            shared.take_drop(2).expect("untouched").paths,
            [PathBuf::from("other window")],
            "another window's drop was never in the running"
        );
    }

    #[test]
    fn a_drop_whose_window_died_before_the_pump_is_discarded_with_it() {
        // The reason `take_drop` matches on the window rather than popping the
        // front: `forget` removes the payload, and a marker still in the raw
        // queue must then find nothing — not the next window's files.
        let shared = Shared::default();
        shared.push_drop(FileDrop {
            hwnd: 1,
            paths: vec![PathBuf::from("doomed")],
            x: 0,
            y: 0,
        });
        shared.push_drop(FileDrop {
            hwnd: 2,
            paths: vec![PathBuf::from("survivor")],
            x: 0,
            y: 0,
        });
        shared.forget(1);
        assert!(shared.take_drop(1).is_none());
        assert_eq!(
            shared.take_drop(2).expect("still there").paths,
            [PathBuf::from("survivor")]
        );
    }

    #[test]
    fn a_composition_is_claimed_by_its_own_window_and_dies_with_it() {
        // Same shape as the drop queue: matched by window, oldest first, and
        // gone with a window that was destroyed before the pump reached it.
        let shared = Shared::default();
        let preedit = |hwnd, text: &str| Preedit {
            hwnd,
            units: text.encode_utf16().collect(),
            cursor: Some(1),
        };
        shared.push_preedit(preedit(1, "か"));
        shared.push_preedit(preedit(2, "な"));
        shared.push_preedit(preedit(1, "かな"));
        let first = shared.take_preedit(1).expect("queued");
        assert_eq!(String::from_utf16_lossy(&first.units), "か");
        assert_eq!(first.cursor, Some(1));
        shared.forget(1);
        assert!(shared.take_preedit(1).is_none(), "went with its window");
        assert_eq!(
            String::from_utf16_lossy(&shared.take_preedit(2).expect("untouched").units),
            "な"
        );
    }

    #[test]
    fn a_committed_result_is_claimed_whole_by_its_own_window_and_dies_with_it() {
        let shared = Shared::default();
        let commit = |hwnd, text: &str| Commit {
            hwnd,
            units: text.encode_utf16().collect(),
        };
        shared.push_commit(commit(1, "日本"));
        shared.push_commit(commit(2, "かな"));
        shared.push_commit(commit(1, "語"));
        let first = shared.take_commit(1).expect("queued");
        assert_eq!(String::from_utf16_lossy(&first.units), "日本");
        shared.forget(1);
        assert!(shared.take_commit(1).is_none(), "went with its window");
        assert_eq!(
            String::from_utf16_lossy(&shared.take_commit(2).expect("untouched").units),
            "かな"
        );
    }

    #[test]
    fn a_text_input_area_is_replaced_cleared_and_forgotten_per_window() {
        let shared = Shared::default();
        let area = |left| Rect {
            left,
            top: 10,
            right: left + 5,
            bottom: 30,
        };
        shared.set_input_area(1, Some(area(0)));
        shared.set_input_area(2, Some(area(100)));
        shared.set_input_area(1, Some(area(50)));
        assert_eq!(shared.input_area_for(1).map(|area| area.left), Some(50));
        shared.set_input_area(1, None);
        assert!(
            shared.input_area_for(1).is_none(),
            "None hands placement back"
        );
        shared.forget(2);
        assert!(shared.input_area_for(2).is_none(), "went with its window");
    }

    #[test]
    fn taking_the_queue_empties_it_and_holds_no_borrow_afterwards() {
        // The re-entrancy rule in one test: after `take_events` the `RefCell`
        // is free, so the window procedure a subsequent `SetWindowPos` invokes
        // can push into it. Holding a borrow here would panic instead.
        let shared = Shared::default();
        shared.push(RawEvent::MonitorsChanged);
        shared.push(RawEvent::CloseRequested { hwnd: 7 });
        let taken = shared.take_events();
        assert_eq!(taken.len(), 2);
        assert!(shared.take_events().is_empty());
        shared.push(RawEvent::Destroyed { hwnd: 7 });
        assert_eq!(shared.take_events(), [RawEvent::Destroyed { hwnd: 7 }]);
    }
}
