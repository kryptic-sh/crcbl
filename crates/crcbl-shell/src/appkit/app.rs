//! `NSApplication` bootstrap, the window delegate class, and what the delegate
//! records into.
//!
//! # Decision: the main thread is a precondition, not a preference
//!
//! AppKit is main-thread-only, and not in the soft sense that it is merely
//! recommended: `-[NSApplication nextEventMatchingMask:untilDate:inMode:dequeue:]`
//! carries an assertion that **raises `NSInternalInconsistencyException`** when
//! it is called from anywhere else, and an Objective-C exception unwinding
//! through a Rust frame is undefined behaviour. Even where a call does not
//! assert, the WindowServer's mach port is attached to the *main* run loop, so a
//! secondary thread's pump would create windows that never receive an event.
//!
//! So [`require_main_thread`] is checked in [`AppKitShell::open`](super::AppKitShell)
//! before anything else, and a shell created anywhere else is a clean
//! [`ShellError::Backend`] naming the rule. This is the concrete reason
//! [`Shell`](crate::Shell) is not `Send`, stated in the crate documentation and
//! enforced here.
//!
//! **This has a consequence for testing that is worth knowing before writing a
//! test rather than after.** Rust's `libtest` runs a test body on a thread it
//! spawns — measured on this workspace's toolchain, with and without
//! `--test-threads=1`, and true in both — so a `#[test]` can never be on the
//! main thread and can never drive a window. `docs/process.md` carries
//! what that costs and the one-line manifest change that would buy it back.
//!
//! # Decision: `NSApplicationActivationPolicyRegular`, explicitly
//!
//! A process that is not inside a `.app` bundle starts as a background
//! application: no Dock icon, no menu bar, and — the part that matters — it
//! **cannot become frontmost**, so its windows open behind everything and never
//! take the keyboard. `setActivationPolicy:` is the documented lever that turns
//! an unbundled binary into an ordinary application, and it is what every engine
//! that ships a plain executable calls.
//!
//! It is asked for rather than assumed, and its answer is kept: the call returns
//! `BOOL` and [`Bootstrap::policy_accepted`] is that answer, because "the window
//! opened but nothing could focus it" is a failure that otherwise arrives with
//! no diagnosis at all.
//!
//! # Decision: an observer, not the application delegate
//!
//! Screen reconfiguration is `applicationDidChangeScreenParameters:` on
//! `NSApplicationDelegate`, and taking that slot would displace the delegate of
//! any host application that embeds this engine — a shell is not entitled to be
//! the application. `NSNotificationCenter` delivers the same fact to an object
//! of our own, and the observer is removed when the shell is dropped.

mod delegate;

pub(super) use delegate::{
    Delegate,
    record,
    with_shared,
};

use std::cell::{
    Cell,
    RefCell,
};
use std::path::PathBuf;
use std::sync::OnceLock;

use crate::{
    PhysicalRect,
    ShellBackend,
    ShellError,
    TextPurpose,
};

use super::events::{
    RawEvent,
    enqueue,
};
use super::ffi::{
    self,
    Id,
    ObjcBool,
    Pool,
    Sel,
    YES,
    value,
};

/// Everything the delegate and view callbacks write into, and the pump reads out
/// of.
///
/// The AppKit counterpart of the Win32 backend's `Shared`, and it exists for the
/// same reason: a callback runs re-entrantly inside a shell method, so it may
/// not touch the shell. A [`RefCell`] rather than a lock, because the whole of
/// this backend is main-thread-only and a second thread cannot reach it.
///
/// Every field beside the queue is there because a callback needs a value the
/// shell owns and cannot pass it one: an Objective-C object built by
/// [`objc_allocateClassPair`](super::ffi::objc_allocateClassPair) has no
/// instance storage here — see `delegate::DELEGATES` for why that is deliberate — so
/// anything a method needs across calls lives on this side of the boundary.
#[derive(Debug, Default)]
pub(super) struct Shared {
    queue: RefCell<Vec<RawEvent>>,
    /// Text the input method committed, waiting for its
    /// [`TextCommitted`](RawEvent::TextCommitted) marker to claim it.
    ///
    /// Keyed by window and consumed in order, which is the same arrangement the
    /// Win32 backend uses for a file drop's paths: the payload cannot live in a
    /// [`Copy`] enum, and its *place in the stream* still has to be kept.
    text: RefCell<Vec<(usize, String)>>,
    /// Paths a drop delivered, waiting for its
    /// [`FilesDropped`](RawEvent::FilesDropped) marker to claim them.
    ///
    /// The same arrangement as [`text`](Self::text) and for the same reason: a
    /// dragging pasteboard is only valid inside `performDragOperation:`, so the
    /// paths are read there, and a `Vec<PathBuf>` cannot live in a [`Copy`]
    /// enum.
    drops: RefCell<Vec<(usize, Vec<PathBuf>)>>,
    /// The timestamp of the key event currently inside `interpretKeyEvents:`.
    ///
    /// `insertText:` is called synchronously from within that call and carries
    /// no event of its own, so the commit would otherwise have to be stamped
    /// with the moment the input method got round to it. This is the keystroke's
    /// own timestamp, which is what the seam asks for.
    keying: Cell<f64>,
    /// How many UTF-16 units of pre-edit text the input method is holding in
    /// each window's view. A window with no entry holds none.
    ///
    /// `hasMarkedText` and `markedRange` are required reading for an input
    /// method to compose at all, and both are answers about this number — in
    /// every window, including one whose field reports no pre-edit, because a
    /// dead key composes through marked text too.
    marked: RefCell<Vec<(usize, usize)>>,
    /// Pre-edits the input method set, waiting for their
    /// [`Preedit`](RawEvent::Preedit) markers: the text and the cursor as a
    /// byte offset, already converted. The same arrangement as
    /// [`text`](Self::text).
    preedits: RefCell<Vec<(usize, String, Option<usize>)>>,
    /// The field each window last named with
    /// [`set_text_input`](crate::Shell::set_text_input). A window with no entry
    /// has none, which is how every window starts.
    ///
    /// Here rather than on the shell's window record because the view reads it
    /// from inside a callback, to decide whether a pre-edit is reported.
    fields: RefCell<Vec<(usize, TextPurpose)>>,
    /// The area each window last gave
    /// [`set_text_input_area`](crate::Shell::set_text_input_area), in its
    /// client pixels, which `firstRectForCharacterRange:actualRange:` answers
    /// from. A window with no entry has handed placement back.
    areas: RefCell<Vec<(usize, PhysicalRect)>>,
    /// The `NSCursor` each window last asked for, as an integer.
    ///
    /// Read by `cursorUpdate:`, which is the only moment a cursor shape can be
    /// applied so that it survives the next pointer movement. The objects are
    /// AppKit's own shared singletons, so there is nothing to retain and nothing
    /// that can dangle.
    cursors: RefCell<Vec<(usize, usize)>>,
}

impl Shared {
    /// Records one thing a callback saw, collapsing it into a pending
    /// equivalent where [`enqueue`] says that is sound.
    ///
    /// Never panics on a borrow: nothing else holds this across a call into
    /// AppKit, which is the invariant that makes a `RefCell` here safe at all.
    fn push(&self, event: RawEvent) {
        enqueue(&mut self.queue.borrow_mut(), event);
    }

    /// Takes everything recorded so far.
    pub(super) fn take_events(&self) -> Vec<RawEvent> {
        core::mem::take(&mut self.queue.borrow_mut())
    }

    /// Queues a committed string for `window`.
    pub(super) fn push_text(&self, window: usize, text: String) {
        self.text.borrow_mut().push((window, text));
    }

    /// Takes the oldest string committed for `window`.
    ///
    /// In order, so that two commits in one pump reach the consumer as two
    /// [`TextCommit`](crate::ShellEvent::TextCommit)s in the order they were
    /// typed.
    pub(super) fn take_text(&self, window: usize) -> Option<String> {
        let mut queued = self.text.borrow_mut();
        let index = queued.iter().position(|(owner, _)| *owner == window)?;
        Some(queued.remove(index).1)
    }

    /// Queues the paths one drop delivered on `window`.
    pub(super) fn push_drop(&self, window: usize, paths: Vec<PathBuf>) {
        self.drops.borrow_mut().push((window, paths));
    }

    /// Takes the oldest drop delivered on `window`.
    ///
    /// In order, so that two drops in one pump reach the consumer as two
    /// batches of [`DroppedFile`](crate::ShellEvent::DroppedFile)s in the order
    /// they landed.
    pub(super) fn take_drop(&self, window: usize) -> Option<Vec<PathBuf>> {
        let mut queued = self.drops.borrow_mut();
        let index = queued.iter().position(|(owner, _)| *owner == window)?;
        Some(queued.remove(index).1)
    }

    /// The timestamp of the key event being interpreted.
    pub(super) fn keying(&self) -> f64 {
        self.keying.get()
    }

    /// Records the timestamp of the key event about to be interpreted.
    pub(super) fn set_keying(&self, seconds: f64) {
        self.keying.set(seconds);
    }

    /// How much pre-edit text the input method is holding in `window`.
    pub(super) fn marked(&self, window: usize) -> usize {
        self.marked
            .borrow()
            .iter()
            .find(|(owner, _)| *owner == window)
            .map_or(0, |(_, units)| *units)
    }

    /// Records how much pre-edit text the input method is holding in
    /// `window`.
    pub(super) fn set_marked(&self, window: usize, units: usize) {
        set_entry(
            &mut self.marked.borrow_mut(),
            window,
            (units > 0).then_some(units),
        );
    }

    /// How much pre-edit text the input method was holding in `window`,
    /// leaving none: the composition ended.
    pub(super) fn take_marked(&self, window: usize) -> usize {
        let units = self.marked(window);
        self.set_marked(window, 0);
        units
    }

    /// Queues a pre-edit for `window`, already converted to the seam's text
    /// and byte cursor.
    pub(super) fn push_preedit(&self, window: usize, text: String, cursor: Option<usize>) {
        self.preedits.borrow_mut().push((window, text, cursor));
    }

    /// Takes the oldest pre-edit queued for `window`.
    pub(super) fn take_preedit(&self, window: usize) -> Option<(String, Option<usize>)> {
        let mut queued = self.preedits.borrow_mut();
        let index = queued.iter().position(|(owner, ..)| *owner == window)?;
        let (_, text, cursor) = queued.remove(index);
        Some((text, cursor))
    }

    /// The field `window` last named, if it names one now.
    pub(super) fn field_of(&self, window: usize) -> Option<TextPurpose> {
        self.fields
            .borrow()
            .iter()
            .find(|(owner, _)| *owner == window)
            .map(|(_, purpose)| *purpose)
    }

    /// Records the field `window` names, or that it names none.
    pub(super) fn set_field(&self, window: usize, field: Option<TextPurpose>) {
        set_entry(&mut self.fields.borrow_mut(), window, field);
    }

    /// The area `window` last gave for its caret, if it has not handed
    /// placement back.
    pub(super) fn area_of(&self, window: usize) -> Option<PhysicalRect> {
        self.areas
            .borrow()
            .iter()
            .find(|(owner, _)| *owner == window)
            .map(|(_, area)| *area)
    }

    /// Records the area `window` gave for its caret, or that it gave none.
    pub(super) fn set_area(&self, window: usize, area: Option<PhysicalRect>) {
        set_entry(&mut self.areas.borrow_mut(), window, area);
    }

    /// The `NSCursor` a window wants, if it has asked for one.
    pub(super) fn cursor_of(&self, window: usize) -> Option<usize> {
        self.cursors
            .borrow()
            .iter()
            .find(|(owner, _)| *owner == window)
            .map(|(_, cursor)| *cursor)
    }

    /// Records the `NSCursor` a window wants.
    pub(super) fn set_cursor(&self, window: usize, cursor: usize) {
        let mut cursors = self.cursors.borrow_mut();
        match cursors.iter_mut().find(|(owner, _)| *owner == window) {
            Some(entry) => entry.1 = cursor,
            None => cursors.push((window, cursor)),
        }
    }

    /// Discards everything held for a window that has just been destroyed.
    ///
    /// The Win32 backend's `forget`, for the same reason: a callback that fired
    /// during `close` must not produce an event naming a handle the consumer has
    /// already been told is gone — [obligation 1](crate::Shell) forbids it. The
    /// text and drop queues go with it, or the next window to commit or receive
    /// a drop would be handed the dead one's payload.
    pub(super) fn forget(&self, window: usize) {
        self.queue
            .borrow_mut()
            .retain(|event| event.window() != Some(window));
        self.text.borrow_mut().retain(|(owner, _)| *owner != window);
        self.drops
            .borrow_mut()
            .retain(|(owner, _)| *owner != window);
        self.cursors
            .borrow_mut()
            .retain(|(owner, _)| *owner != window);
        self.preedits
            .borrow_mut()
            .retain(|(owner, ..)| *owner != window);
        self.fields
            .borrow_mut()
            .retain(|(owner, _)| *owner != window);
        self.marked
            .borrow_mut()
            .retain(|(owner, _)| *owner != window);
        self.areas
            .borrow_mut()
            .retain(|(owner, _)| *owner != window);
    }
}

/// Replaces `window`'s entry with `value`, adds one, or removes it for `None`.
fn set_entry<T>(entries: &mut Vec<(usize, T)>, window: usize, value: Option<T>) {
    entries.retain(|(owner, _)| *owner != window);
    if let Some(value) = value {
        entries.push((window, value));
    }
}

// ---------------------------------------------------------------------------
// NSApplication
// ---------------------------------------------------------------------------

/// Whether this is the thread AppKit will accept calls on.
#[must_use]
pub(super) fn is_main_thread() -> bool {
    let Some(class) = ffi::class(c"NSThread") else {
        // No Foundation in the image at all. Everything after this will fail
        // anyway, and answering `false` makes it fail at the one place that
        // explains itself.
        return false;
    };
    // SAFETY: `isMainThread` is a class method on `NSThread` returning `BOOL`.
    unsafe { ffi::msg_bool(class, ffi::sel(c"isMainThread")) }
}

/// [`ShellError`] for a shell asked for on the wrong thread.
///
/// # Errors
///
/// Always, when this is not the main thread.
pub(super) fn require_main_thread() -> Result<(), ShellError> {
    if is_main_thread() {
        return Ok(());
    }
    Err(ShellError::Backend(
        "the AppKit backend must be opened on the process's main thread: AppKit asserts on it \
         and raises an Objective-C exception, and the WindowServer's event source is attached \
         to the main run loop, so a shell created anywhere else would either abort or open a \
         window that never receives an event"
            .to_string(),
    ))
}

/// What [`bootstrap`] did, kept so that a failure to focus has a diagnosis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Bootstrap {
    /// The `NSApplication` singleton.
    pub app: Id,
    /// Whether `setActivationPolicy:NSApplicationActivationPolicyRegular` was
    /// accepted.
    ///
    /// `false` means this process cannot become frontmost, so its windows will
    /// open behind everything and never take the keyboard. Not fatal — a window
    /// still exists and still renders — but it is the difference between a
    /// focus test that is meaningful and one that cannot pass, so it is recorded
    /// rather than discarded.
    pub policy_accepted: bool,
}

/// Whether the once-per-process half of [`bootstrap`] has run, and what it
/// found.
static LAUNCHED: OnceLock<bool> = OnceLock::new();

/// Brings `NSApplication` up far enough to own windows and deliver events.
///
/// The three steps, in the order AppKit requires:
///
/// 1. `sharedApplication`, which creates the singleton and — as a side effect
///    nothing else provides — connects the process to the WindowServer.
/// 2. `setActivationPolicy:`, before any window exists, so the first window
///    opens as a normal application's window rather than a background one's.
/// 3. `finishLaunching`, which posts `NSApplicationWillFinishLaunching` and
///    completes the launch AppKit would otherwise do inside `run` — and this
///    backend never calls `run`, because the seam's
///    [`pump`](crate::Shell::pump) *is* the loop.
///
/// Steps 2 and 3 are once per process; step 1 is idempotent by definition.
///
/// # Errors
///
/// [`ShellError::Connect`] if `NSApplication` is not in this image or the
/// singleton could not be created — which is what a process with no WindowServer
/// session looks like.
pub(super) fn bootstrap() -> Result<Bootstrap, ShellError> {
    let _pool = Pool::push();
    let Some(class) = ffi::class(c"NSApplication") else {
        return Err(ShellError::Connect {
            backend: ShellBackend::AppKit,
            detail: "the Objective-C runtime has no NSApplication, so this image has no AppKit \
                     in it"
                .to_string(),
        });
    };
    // SAFETY: `sharedApplication` is a class method returning the singleton,
    // autoreleased into the pool above but also retained by the runtime for the
    // life of the process.
    let app = unsafe { ffi::msg(class, ffi::sel(c"sharedApplication")) };
    if app.is_null() {
        return Err(ShellError::Connect {
            backend: ShellBackend::AppKit,
            detail: "[NSApplication sharedApplication] returned nil, which is what a process \
                     with no WindowServer session gets"
                .to_string(),
        });
    }

    let policy_accepted = *LAUNCHED.get_or_init(|| {
        // SAFETY: `setActivationPolicy:` takes an `NSInteger` and returns
        // `BOOL`; the value is the documented `Regular`.
        let accepted = unsafe {
            let set: unsafe extern "C" fn(Id, Sel, isize) -> ObjcBool = ffi::msg_send();
            set(
                app,
                ffi::sel(c"setActivationPolicy:"),
                value::ACTIVATION_POLICY_REGULAR,
            ) != ffi::NO
        };
        if !accepted {
            crcbl_core::log::warn!(
                "setActivationPolicy:Regular was refused; this process cannot become \
                 frontmost, so its windows will open behind other applications and will not \
                 take the keyboard"
            );
        }
        // SAFETY: `finishLaunching` takes no arguments and returns nothing. It
        // is what `run` would have called, and this backend never calls `run`.
        unsafe { ffi::msg_void(app, ffi::sel(c"finishLaunching")) };
        accepted
    });

    activate(app);
    Ok(Bootstrap {
        app,
        policy_accepted,
    })
}

/// Brings this process to the front.
///
/// `activate` is the macOS 14 spelling and `activateIgnoringOtherApps:` the one
/// before it, which is deprecated rather than removed. Which exists is asked
/// with `respondsToSelector:` rather than assumed from a deployment target,
/// because sending a selector a system does not have is a crash and this crate
/// has no deployment target to consult.
fn activate(app: Id) {
    // SAFETY: `app` is the live `NSApplication` singleton; both selectors take
    // the arguments their branches pass and return nothing.
    unsafe {
        let modern = ffi::sel(c"activate");
        if ffi::responds_to(app, modern) {
            ffi::msg_void(app, modern);
        } else {
            let legacy: unsafe extern "C" fn(Id, Sel, ObjcBool) = ffi::msg_send();
            legacy(app, ffi::sel(c"activateIgnoringOtherApps:"), YES);
        }
    }
}
