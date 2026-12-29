//! The Web/canvas shell backend (P5).
//!
//! Compiled on `wasm32`, where it is the real backend, and under `cfg(test)`,
//! where its own tests drive the JS→wasm entry points exactly as a browser
//! would. **Not** in a native build: there is no shim to call it, and compiling
//! it everywhere exported the shim's `__crcbl_web_*` symbols from every binary
//! that links the engine. The registry entry stays on every target regardless,
//! so `CRCBL_SHELL=web` off wasm names the problem instead of hanging — see
//! [`backend`](crate::backend).
//!
//! Implements [`Shell`] for a browser `<canvas>` driven by a hand-rolled JS
//! shim. The shim calls into wasm through the `extern "C"` entry points in
//! [`shim`]; each one appends to the queue [`pump`](WebShell::pump) drains.
//!
//! # Architecture
//!
//! The windowing rules in `docs/backends.md` choose a JS shim over `wasm-bindgen` /
//! `web-sys`. Everything the browser has to say arrives through one of the
//! `__crcbl_web_*` functions, and there is exactly **one** queue behind them:
//! the [`Bridge`], owned by the live [`WebShell`] through an [`Rc`] and reached
//! from the entry points through a thread-local. An entry point that could not
//! find a live window drops the event and says so in the log, because a browser
//! event with nowhere to go is a shim that started before the engine did.
//!
//! # Capabilities, and why so few
//!
//! [`caps`](WebShell::caps) reports only what this backend *does*, not what a
//! browser could do:
//!
//! | Bit | Why |
//! | --- | --- |
//! | [`HW_UPSCALE`](ShellCaps::HW_UPSCALE) | a CSS-sized canvas is scaled by the compositor for free |
//! | [`FRACTIONAL_SCALE`](ShellCaps::FRACTIONAL_SCALE) | `devicePixelRatio` is fractional and is reported verbatim |
//! | [`TOUCH`](ShellCaps::TOUCH) | the shim forwards every contact through [`__crcbl_web_touch`](shim::__crcbl_web_touch) |
//! | [`POINTER_LOCK`](ShellCaps::POINTER_LOCK) | the shim calls `requestPointerLock` from a gesture and answers with [`__crcbl_web_pointer_lock`](shim::__crcbl_web_pointer_lock) |
//! | [`RAW_POINTER_MOTION`](ShellCaps::RAW_POINTER_MOTION) | under that lock `movementX`/`movementY` are the whole event, asked for with `unadjustedMovement: true` |
//! | [`CURSOR_SHAPE`](ShellCaps::CURSOR_SHAPE) | the shim sets the canvas's CSS `cursor` from [`__crcbl_web_cursor_ptr`](shim::__crcbl_web_cursor_ptr), and every shape is a CSS keyword |
//!
//! Everything else is clear, and each one is a *behaviour* that is missing
//! rather than a platform that lacks it. [`TEXT_IME`](ShellCaps::TEXT_IME) and
//! [`TEXT_COMPOSE`](ShellCaps::TEXT_COMPOSE) are clear because there is no
//! input method or compose state behind the commits this backend makes — see
//! [`text_of`], which reads the composed `KeyboardEvent.key` and nothing else,
//! so a dead key or a candidate window composes nothing;
//! [`POINTER_CONFINE`](ShellCaps::POINTER_CONFINE) because the Pointer Lock API
//! is the only pointer constraint a browser has and it pins rather than
//! confines; [`WINDOW_POSITION`](ShellCaps::WINDOW_POSITION) and
//! [`SERVER_DECORATIONS`](ShellCaps::SERVER_DECORATIONS) because a canvas is
//! placed and framed by the document, not by a window system;
//! [`ASPECT_HINT_HONORED`](ShellCaps::ASPECT_HINT_HONORED) because there is no
//! interactive resize for the browser to constrain;
//! [`FRAME_CALLBACK`](ShellCaps::FRAME_CALLBACK) because a
//! [`FrameReady`](ShellEvent::FrameReady) comes at the next pump: the
//! browser paces when the shim runs a pump at all, from
//! `requestAnimationFrame`, and not this event.
//!
//! # Mouselook, and exactly what `RAW_POINTER_MOTION` promises here
//!
//! This backend used to clear both halves of
//! [`has_mouselook`](ShellCaps::has_mouselook) and say so at length: the DOM
//! delivers `movementX`/`movementY` under Pointer Lock, and those are
//! accelerated by the same OS layer
//! [`RAW_POINTER_MOTION`](ShellCaps::RAW_POINTER_MOTION) exists to bypass. That
//! argument was answered by the platform. `requestPointerLock` takes an options
//! dictionary, and `unadjustedMovement: true` **is** the bypass — the browser
//! asks the OS for raw device motion instead of the pointer's — so the shim
//! asks for it and a first-person camera in a browser gets what it gets
//! natively.
//!
//! The caveat is stated rather than buried, because the bit is a claim about
//! aim: where a browser declines the option the shim retries without it and the
//! deltas are then the OS-adjusted ones. Per MDN's compatibility data the
//! option is implemented by Chrome and Edge from 88, Chrome for Android from
//! 151, Firefox from 152 and Safari from 18.4 — and not by Safari on iOS or by
//! Firefox for Android, which is the one that reports it by rejecting with
//! `NotSupportedError` rather than ignoring the key. So the bit says *this
//! backend reads a relative-motion stream and asked for it unadjusted*, which
//! is the decision a camera needs — differencing absolute positions is wrong
//! here either way — and not *every browser granted it*.
//!
//! # The lock is taken from a gesture, so it is a request the shim completes
//!
//! [`set_pointer_mode`](Shell::set_pointer_mode) records
//! [`Locked`](PointerMode::Locked) and cannot do more, for the reason
//! [`__crcbl_web_fullscreen`](shim::__crcbl_web_fullscreen) gives about
//! fullscreen: a browser grants Pointer Lock only to code running inside a user
//! gesture, and wasm never is. Nor can the Rust side *call* the shim — the
//! whole ABI is exports-plus-polling, and `web/tools/check-exports.mjs` fails
//! the build over a single import — so the request is published rather than
//! pushed. [`__crcbl_web_pointer_lock_wanted`](shim::__crcbl_web_pointer_lock_wanted)
//! is what the shim polls; it arms a one-shot `pointerdown` on the canvas and
//! the player's next click is the gesture that takes the lock.
//!
//! What comes back is [`__crcbl_web_pointer_lock`](shim::__crcbl_web_pointer_lock),
//! and it is the one source of truth about whether the pointer is actually
//! pinned — like fullscreen, the answer may be one nobody asked for, since
//! Escape releases the lock without delivering a key anywhere. While it says
//! locked, [`PointerMotion`](ShellEvent::PointerMotion) carries the delta and
//! no `abs`, and [`Button`](ShellEvent::Button) and [`Wheel`](ShellEvent::Wheel)
//! carry no position: there is no meaningful absolute position under a lock,
//! and the frozen one would make anything reading it appear to work until the
//! day it does not. An exit *this shell never asked for* is also the only lock
//! transition that queues an event — a [`Focus`](ShellEvent::Focus) loss, since
//! that is what the player leaving means to a loop; see
//! [`__crcbl_web_pointer_lock`](shim::__crcbl_web_pointer_lock).
//!
//! # Touch, and the pointer events that come with it
//!
//! A browser reports a finger twice: once as a `PointerEvent` whose
//! `pointerType` is `"touch"`, and — for the **primary** contact only — as the
//! mouse events every page written before touch existed depends on. This
//! backend keeps both. Every contact becomes a [`Touch`](ShellEvent::Touch)
//! through [`__crcbl_web_touch`](shim::__crcbl_web_touch), and the primary one
//! *additionally* becomes [`PointerMotion`](ShellEvent::PointerMotion) and
//! [`Button`](ShellEvent::Button) through the pointer entry points, which is
//! what [`ShellCaps::TOUCH`] obliges a backend that reports contacts to do.
//!
//! The alternative — contacts only, and let the engine synthesize a pointer —
//! was rejected because the browser is already doing that synthesis, correctly,
//! including the `isPrimary` rule that says a second finger landing does not
//! move the mouse. Doing it again a layer up would mean two answers to "where
//! is the pointer" that agree until they do not.
//!
//! # The configure handshake
//!
//! A window created here has no size until the shim reports one through
//! [`__crcbl_web_resize`](shim::__crcbl_web_resize). The first call provides the
//! canvas's layout size; later ones come from `ResizeObserver`. This is the same
//! shape Wayland forces and the reason [`Shell::create_window`] returns nothing
//! but a handle.
//!
//! # Strings cross in a buffer wasm owns
//!
//! [`__crcbl_web_key`](shim::__crcbl_web_key) is the only entry point that
//! takes pointers, and a browser cannot invent an address inside wasm memory —
//! it can only be given one. [`__crcbl_web_key_scratch_ptr`] and
//! [`__crcbl_web_key_scratch_capacity`] are that address and its bound; the
//! shim writes `KeyboardEvent.code` at the start of the buffer and
//! `KeyboardEvent.key` immediately after it, then passes the two `(ptr, len)`
//! pairs. This is the same shape `crcbl-store`'s fetch and OPFS entry points
//! use, and for the same reason.
//!
//! [`__crcbl_web_key_scratch_ptr`]: shim::__crcbl_web_key_scratch_ptr
//! [`__crcbl_web_key_scratch_capacity`]: shim::__crcbl_web_key_scratch_capacity
//!
//! # Timestamps
//!
//! Every input entry point takes the DOM event's own `timeStamp`, in
//! milliseconds with the browser's sub-millisecond resolution, and never the
//! frame's — quantizing every event in a frame to one instant is exactly what
//! [`event`](crate::event) says makes a fast double-tap indistinguishable from a
//! slow one. `timeStamp` and `performance.now()` share the page's time origin,
//! so [`align_event_clock`](Shell::align_event_clock) only has to subtract the
//! `performance.now()` of the last frame from the engine's own elapsed reading.

use std::cell::{
    Cell,
    RefCell,
};
use std::collections::VecDeque;
use std::rc::Rc;

use core::time::Duration;

use crcbl_core::{
    EventTime,
    KeyCode,
    SurfaceTarget,
    input::{
        Keysym,
        Scancode,
    },
};

use crate::{
    ClipboardOffer,
    ClipboardRequestId,
    CloseReply,
    CursorIcon,
    DisplayMode,
    MonitorId,
    MonitorInfo,
    PhysicalPoint,
    PhysicalRect,
    PhysicalSize,
    PointerMode,
    Shell,
    ShellBackend,
    ShellCaps,
    ShellError,
    ShellEvent,
    SizeConstraints,
    WindowConfiguration,
    WindowDesc,
    WindowId,
    WindowState,
};

// ---------------------------------------------------------------------------
// The bridge: the one queue the JS→wasm entry points and `pump` share
// ---------------------------------------------------------------------------

/// What the `extern "C"` entry points and the live [`WebShell`] share.
///
/// The shell owns it; the thread-local below is a *borrow* the entry points use
/// to find it. There is one because the browser calls into wasm with no
/// argument that could name a shell, and a second queue on the side is how the
/// first version of this backend managed to accumulate every browser event
/// forever without delivering one.
#[derive(Debug, Default)]
struct Bridge {
    /// Events the shim has pushed and [`pump`](WebShell::pump) has not drained.
    queue: VecDeque<ShellEvent>,
    /// The live window, or `None` before [`Shell::create_window`] and after
    /// [`Shell::destroy_window`].
    window: Option<WindowId>,
    /// Which canvas that window is on. An entry point naming a different one is
    /// talking about a canvas this shell does not own.
    canvas: u32,
    /// `performance.now()` as of the last `requestAnimationFrame` callback.
    frame_ms: f64,
    /// What to add to a DOM `timeStamp` to put it on the engine's clock. See
    /// [`Shell::align_event_clock`].
    clock_offset_ms: f64,
    /// Whether the canvas is the document's `fullscreenElement`, as the shim
    /// last reported through
    /// [`__crcbl_web_fullscreen`](shim::__crcbl_web_fullscreen).
    ///
    /// Not an event, because there is no `ShellEvent` for "the mode changed" —
    /// a mode change is observed through
    /// [`WindowConfiguration::mode`](crate::WindowConfiguration::mode), and the
    /// size change that comes with it arrives as an ordinary
    /// [`Resized`](ShellEvent::Resized) from the shim's `ResizeObserver`.
    /// [`pump`](WebShell::pump) copies this into the shell before it drains the
    /// queue, so the two orders the browser can produce — `fullscreenchange`
    /// before the resize, or after it — settle on the same configuration.
    fullscreen: bool,
    /// Whether [`set_pointer_mode`](Shell::set_pointer_mode) last asked for
    /// [`Locked`](PointerMode::Locked).
    ///
    /// Published for the shim to poll through
    /// [`__crcbl_web_pointer_lock_wanted`](shim::__crcbl_web_pointer_lock_wanted)
    /// rather than pushed at it, because a browser artifact imports nothing:
    /// see the module docs.
    pointer_lock_wanted: bool,
    /// The CSS `cursor` value the canvas should carry, as a keyword.
    ///
    /// Published for the shim to poll, for the same reason
    /// [`Self::pointer_lock_wanted`] is. It is a string rather than a number
    /// because [`CursorIcon::as_css_name`] already answers in the browser's own
    /// vocabulary — every variant of that enum is a CSS keyword — so publishing
    /// the bytes leaves the shim nothing to translate and no numbered table to
    /// keep in step with the enum.
    ///
    /// `"none"` is how a hidden cursor is spelled in CSS, so
    /// [`set_cursor(window, None)`](Shell::set_cursor) needs no special case.
    ///
    /// **Empty means "not ours"**, which is not the same as any keyword: before
    /// a window exists and after one is destroyed there is no request to make,
    /// and the shim clears the inline style rather than pinning the canvas to a
    /// value the page never asked for.
    cursor_css: &'static str,
    /// Whether the canvas is the document's `pointerLockElement`, as the shim
    /// last reported through
    /// [`__crcbl_web_pointer_lock`](shim::__crcbl_web_pointer_lock).
    ///
    /// The *effective* half, and the one the pointer entry points read: a
    /// request that no gesture has completed yet, or one the browser released
    /// on its own, must not make an event claim a relative delta it does not
    /// have.
    pointer_locked: bool,
}

type Shared = Rc<RefCell<Bridge>>;

thread_local! {
    /// The live shell's bridge, or `None` when there is no shell on this
    /// thread. Thread-local rather than global because [`Shell`] is deliberately
    /// not `Send`.
    static BRIDGE: RefCell<Option<Shared>> = const { RefCell::new(None) };

    /// The canvas id the shim announced through
    /// [`__crcbl_web_canvas`](shim::__crcbl_web_canvas), read by [`canvas_id`].
    static CANVAS: Cell<u32> = const { Cell::new(0) };

    /// Where the shim writes `KeyboardEvent.code` and `KeyboardEvent.key`.
    ///
    /// A fixed array in thread-local storage, so its address is stable for the
    /// life of the thread: a `Vec` could reallocate and a pointer the shim
    /// cached would then name freed memory. `Cell::as_ptr` hands the address
    /// out without a borrow and without `unsafe` — nothing on the Rust side
    /// ever reads *through* the cell, because
    /// [`__crcbl_web_key`](shim::__crcbl_web_key) reads the raw pointer the
    /// shim passed back in.
    static KEY_SCRATCH: Cell<[u8; KEY_SCRATCH_CAPACITY]> =
        const { Cell::new([0; KEY_SCRATCH_CAPACITY]) };
}

/// How many bytes the key scratch buffer holds.
///
/// The two strings a `keydown` carries share it: the shim writes
/// `KeyboardEvent.code` at the start and `KeyboardEvent.key` immediately after,
/// then passes both pointers. `code` is a W3C identifier — the longest is
/// `MediaTrackPrevious`, 18 bytes — and `key` is one composed character or a
/// name of similar length, so 256 is roughly an order of magnitude of headroom
/// over anything a browser can produce. A shim whose two strings do not fit
/// must drop the event rather than truncate it: half a `code` is a *different*
/// key, and would bind to one.
pub const KEY_SCRATCH_CAPACITY: usize = 256;

/// CSS's own spelling of a hidden cursor, which is what `set_cursor(_, None)`
/// publishes.
///
/// Not in [`CursorIcon`] because hiding is the other axis — see that type's
/// module docs — and a variant for it would put the two back in one enum.
const HIDDEN_CURSOR_CSS: &str = "none";

/// Runs `f` against the live shell's bridge.
///
/// Returns `false` when there is no shell on this thread — before
/// [`WebShell::new`] or after the shell was dropped — which is the only honest
/// thing an entry point can do with an event that has nowhere to go.
fn with_bridge(f: impl FnOnce(&mut Bridge)) -> bool {
    BRIDGE.with(|slot| match slot.borrow().as_ref() {
        Some(shared) => {
            f(&mut shared.borrow_mut());
            true
        }
        None => false,
    })
}

/// Queues the event `make` builds, if `canvas` names the live window.
fn queue_for(canvas: u32, make: impl FnOnce(WindowId, &Bridge) -> ShellEvent) {
    let mut queued = false;
    let had_shell = with_bridge(|bridge| {
        if bridge.canvas != canvas {
            return;
        }
        let Some(window) = bridge.window else {
            return;
        };
        let event = make(window, bridge);
        bridge.queue.push_back(event);
        queued = true;
    });
    if !queued {
        // Not an error the shim can recover from, but the first thing to look
        // at when "the canvas never gets input": either the page started
        // pumping before `create_window`, or it is talking about a canvas this
        // shell was not opened for.
        crcbl_core::log::debug!(
            "web shim event for canvas {canvas} dropped: {}",
            if had_shell {
                "no live window on that canvas"
            } else {
                "no shell on this thread"
            }
        );
    }
}

/// The canvas id the shim announced, or `0`.
///
/// The shim announces it; there is deliberately no environment variable, because
/// `std::env::var` on `wasm32-unknown-unknown` always answers `NotPresent` and a
/// canvas id read from it would silently always be the fallback.
pub fn canvas_id() -> u32 {
    CANVAS.with(Cell::get)
}

/// Puts a DOM `event.timeStamp` on the engine's clock.
///
/// Keeps the sub-millisecond fraction the browser reports: truncating to whole
/// milliseconds re-introduces most of the quantization the per-event timestamp
/// exists to avoid. A non-finite or negative result — a shim passing nonsense,
/// or an engine clock aligned to before the page's time origin — becomes
/// [`EventTime::ZERO`] rather than panicking inside `Duration`.
fn event_time(bridge: &Bridge, time_ms: f64) -> EventTime {
    let millis = time_ms + bridge.clock_offset_ms;
    if millis.is_finite() && millis > 0.0 {
        EventTime::from_duration(Duration::from_secs_f64(millis / 1000.0))
    } else {
        EventTime::ZERO
    }
}

/// A stable [`Scancode`] for a browser `KeyboardEvent.code`.
///
/// The browser states a key's *physical* identity as a string, and `Scancode` is
/// a `u32`, so this is a 32-bit FNV-1a of it. Like every other platform's
/// scancode numbering it is meaningless to compare against a literal; it exists
/// so a key this engine has no [`KeyCode`] name for is still bindable and
/// round-trips through a profile instead of collapsing to zero.
fn scancode_of(code: &str) -> Scancode {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in code.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    Scancode(hash)
}

/// The [`KeyCode`] for a browser `KeyboardEvent.code`.
///
/// A table lookup rather than a table: [`KeyCode::as_str`] is documented as the
/// stable name used in binding assets, and those names *are* the W3C
/// `code` values (`KeyA`, `Digit0`, `ArrowLeft`, `F1`, `NumpadEnter`, …). The
/// deprecated `keyCode` number this used to switch on is layout-dependent,
/// unspecified across browsers, and gone.
fn key_code_of(code: &str) -> Option<KeyCode> {
    KeyCode::from_name(code)
}

/// The [`Keysym`] for a browser `KeyboardEvent.key`.
///
/// `key` is the *composed* result, so it is a single character for anything
/// that produces one and a name like `"Shift"` or `"ArrowUp"` otherwise. Only
/// the first case has a keysym; the rest report [`Keysym::NONE`], as they do on
/// the Linux backends.
fn keysym_of(key: &str) -> Keysym {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(character), None) => Keysym::from_char(character),
        _ => Keysym::NONE,
    }
}

/// What a `keydown` commits as text, or `None` for one that commits none.
///
/// The browser has already applied the layout: `KeyboardEvent.key` is the
/// *composed* result, so it is the character a key produced — `"a"`, `"A"`,
/// `"é"` — or a name like `"Shift"`, `"Enter"` or `"ArrowUp"` for a key that
/// produced none. Only the first case is text, which is the same shape
/// [`keysym_of`] reads it in.
///
/// A single **control** character is rejected as well, because
/// [`ShellEvent::TextCommit`] means *text*: this is the filter every other
/// backend applies to what its platform hands it — `is_text` in `win32::keys`
/// and in `appkit::keys`, and the `all(char::is_control)` guard in
/// `linux::xkb` that Wayland and X11 share — so they all agree that typing
/// Enter commits nothing.
///
/// The caller decides the two things a string cannot say: that this was a
/// press rather than a release, and that no `Ctrl` or `Meta` was held. See
/// [`__crcbl_web_key`](shim::__crcbl_web_key), which is the only caller.
fn text_of(key: &str) -> Option<String> {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(character), None) if !character.is_control() => Some(character.to_string()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// extern "C" entry points — called from JS
// ---------------------------------------------------------------------------

pub(crate) mod shim;

// ---------------------------------------------------------------------------
// WebShell — the backend
// ---------------------------------------------------------------------------

/// The web backend: one `<canvas>`, the shim's event queue, and a virtual
/// monitor sized to the canvas.
#[derive(Debug)]
pub struct WebShell {
    canvas_id: u32,
    shared: Shared,
    /// The live window, mirrored from [`Bridge::window`] so every method can
    /// reject a stale handle without borrowing the shared cell.
    window: Option<WindowId>,
    /// The generation the next window is issued with. Bumped on every create so
    /// a handle from a destroyed window never resolves again.
    next_generation: u32,
    title: String,
    visible: bool,
    requested_mode: DisplayMode,
    requested_constraints: SizeConstraints,
    monitors: Vec<MonitorInfo>,
    configured: Option<WindowConfiguration>,
    focused: bool,
    /// The canvas is the document's fullscreen element, as of the last
    /// [`pump`](Shell::pump). This is the *effective* half of the mode: see
    /// [`Bridge::fullscreen`].
    fullscreen: bool,
    pointer_mode: PointerMode,
    cursor: Option<CursorIcon>,
    close_pending: bool,
    /// [`Shell::request_frame`]s the next pump answers.
    frames: crate::frame::FrameRequests,
}

impl WebShell {
    /// Creates a web shell for the canvas registered as `canvas_id`.
    ///
    /// Registers this shell as the one the `extern "C"` entry points deliver to,
    /// replacing any previous registration on this thread. It has **no window**
    /// yet: [`create_window`](Shell::create_window) makes one, and until then
    /// every browser event is dropped with a log line.
    #[must_use]
    pub fn new(canvas_id: u32) -> Self {
        let monitors = vec![MonitorInfo {
            id: MonitorId(1),
            name: "canvas".to_string(),
            connector: None,
            bounds: PhysicalRect::new(0, 0, 1280, 720),
            work_area: PhysicalRect::new(0, 0, 1280, 720),
            scale_factor: 1.0,
            refresh_millihertz: 60_000,
            is_primary: true,
        }];

        let shared: Shared = Rc::new(RefCell::new(Bridge {
            canvas: canvas_id,
            ..Bridge::default()
        }));
        BRIDGE.with(|slot| *slot.borrow_mut() = Some(Rc::clone(&shared)));

        Self {
            canvas_id,
            shared,
            window: None,
            next_generation: 1,
            title: String::new(),
            visible: false,
            requested_mode: DisplayMode::Windowed,
            requested_constraints: SizeConstraints::NONE,
            monitors,
            configured: None,
            focused: false,
            fullscreen: false,
            pointer_mode: PointerMode::Free,
            cursor: Some(CursorIcon::Default),
            close_pending: false,
            frames: crate::frame::FrameRequests::default(),
        }
    }

    /// `Ok` only for the one live window.
    ///
    /// Trait obligation 1: a destroyed handle must fail cleanly rather than
    /// reach the canvas it used to name — which is why `destroy_window` clears
    /// `self.window` and every method routes through here.
    fn check(&self, window: WindowId) -> Result<(), ShellError> {
        if self.window == Some(window) {
            Ok(())
        } else {
            Err(ShellError::invalid_window(window))
        }
    }

    fn unsupported(what: &'static str) -> ShellError {
        ShellError::Unsupported {
            backend: ShellBackend::Web,
            what,
        }
    }

    /// The mode the canvas is actually presented in.
    ///
    /// [`Borderless`](DisplayMode::Borderless) exactly when the canvas is the
    /// document's fullscreen element — a fullscreen canvas *is* a frameless
    /// surface covering a display with the video mode untouched, which is what
    /// that variant means. `monitor` is `None` because a page cannot choose
    /// one; the browser puts the element on whichever display the window is on,
    /// the same limitation Wayland has and the same reason `None` is documented
    /// as the only honourable value there.
    const fn effective_mode(&self) -> DisplayMode {
        if self.fullscreen {
            DisplayMode::Borderless { monitor: None }
        } else {
            DisplayMode::Windowed
        }
    }

    fn configure(&mut self, size: PhysicalSize, scale_factor: f64) {
        self.configured = Some(WindowConfiguration {
            size,
            scale_factor,
            mode: self.effective_mode(),
        });
        if let Some(monitor) = self.monitors.first_mut() {
            monitor.bounds = PhysicalRect::new(0, 0, size.width, size.height);
            monitor.work_area = PhysicalRect::new(0, 0, size.width, size.height);
            monitor.scale_factor = scale_factor;
        }
    }
}

impl Drop for WebShell {
    fn drop(&mut self) {
        // Only if it is still ours: a second shell created on this thread has
        // taken the slot, and clearing it would silence that one instead.
        BRIDGE.with(|slot| {
            let mut slot = slot.borrow_mut();
            if slot
                .as_ref()
                .is_some_and(|current| Rc::ptr_eq(current, &self.shared))
            {
                *slot = None;
            }
        });
    }
}

impl Shell for WebShell {
    fn backend(&self) -> ShellBackend {
        ShellBackend::Web
    }

    fn caps(&self) -> ShellCaps {
        // Built up rather than subtracted from `DESKTOP`: a bit added to
        // `ShellCaps` must be opted into here by someone who implemented it,
        // not inherited by a backend that has never heard of it. See the module
        // docs for why each of the others is clear.
        ShellCaps::HW_UPSCALE
            | ShellCaps::FRACTIONAL_SCALE
            | ShellCaps::TOUCH
            | ShellCaps::POINTER_LOCK
            | ShellCaps::RAW_POINTER_MOTION
            | ShellCaps::CURSOR_SHAPE
    }

    /// Creates the canvas window.
    ///
    /// `desc.size` is dropped, and that is the platform rather than an
    /// omission: a canvas's size is the document's, set by CSS and reported back
    /// through [`__crcbl_web_resize`](shim::__crcbl_web_resize) — exactly as a
    /// Wayland compositor decides and answers with a configure. Everything else
    /// in the descriptor is recorded and readable from
    /// [`window_state`](Shell::window_state).
    ///
    /// `desc.accept_drops` is likewise inert: this backend clears
    /// [`ShellCaps::DRAG_DROP`] and never emits
    /// [`DroppedFile`](ShellEvent::DroppedFile), so the hint has nobody to
    /// reach — the same answer X11 gives it.
    ///
    /// # Errors
    ///
    /// [`ShellError::Unsupported`] for a second window: this backend clears
    /// [`ShellCaps::MULTI_WINDOW`] and there is one canvas.
    fn create_window(&mut self, desc: &WindowDesc<'_>) -> Result<WindowId, ShellError> {
        crate::role::check(desc, self.caps(), self.backend(), |monitor| {
            self.monitor(monitor).is_some()
        })?;
        if self.window.is_some() {
            return Err(Self::unsupported("a second window"));
        }
        // A fresh generation every time, so a handle from a destroyed window
        // never resolves against the canvas that replaced it.
        let generation = self.next_generation;
        self.next_generation = self.next_generation.saturating_add(1);
        let window = WindowId::from_bits((u64::from(generation) << 32) | u64::from(self.canvas_id))
            .expect("the generation is never zero");

        self.window = Some(window);
        self.title = desc.title.to_string();
        self.visible = desc.visible;
        self.requested_mode = desc.mode;
        self.requested_constraints = desc.constraints;
        // No size until the shim reports one; see the module docs.
        self.configured = None;
        self.focused = false;
        self.close_pending = false;
        self.pointer_mode = PointerMode::Free;
        self.cursor = Some(CursorIcon::Default);
        self.shared.borrow_mut().cursor_css = CursorIcon::Default.as_css_name();
        // The lock request the bridge publishes is already clear: a second
        // window is refused above until the first is destroyed, and that is
        // where it is withdrawn.
        self.shared.borrow_mut().window = Some(window);
        Ok(window)
    }

    fn destroy_window(&mut self, window: WindowId) -> Result<(), ShellError> {
        self.check(window)?;
        self.window = None;
        self.configured = None;
        self.focused = false;
        self.close_pending = false;
        self.pointer_mode = PointerMode::Free;
        {
            let mut bridge = self.shared.borrow_mut();
            bridge.window = None;
            // The shim's next poll releases the lock, and this is the only
            // place that withdraws the request: a canvas with no window behind
            // it must not keep the pointer pinned, and the frames between a
            // destroy and the next create are frames the shim is polling.
            bridge.pointer_lock_wanted = false;
            // And the cursor stops being this shell's business at all, rather
            // than staying at whatever the destroyed window last asked for —
            // a canvas with no window behind it must not be left hidden.
            bridge.cursor_css = "";
            // Anything the shim queued for this window before it went away
            // would be delivered naming a handle the consumer has just been
            // told is dead.
            bridge.queue.retain(|event| event.window() != Some(window));
            bridge
                .queue
                .push_back(ShellEvent::WindowDestroyed { window });
        }
        Ok(())
    }

    fn window_state(&self, window: WindowId) -> Result<WindowState, ShellError> {
        self.check(window)?;
        Ok(WindowState {
            configuration: self.configured,
            requested_mode: self.requested_mode,
            requested_constraints: self.requested_constraints,
            focused: self.focused,
            visible: self.visible,
            pointer_mode: self.pointer_mode,
            close_pending: self.close_pending,
        })
    }

    /// Records the title.
    ///
    /// A canvas has no title bar; a shim is free to mirror this into
    /// `document.title`, and nothing here can check whether it did.
    fn set_title(&mut self, window: WindowId, title: &str) -> Result<(), ShellError> {
        self.check(window)?;
        self.title = title.to_string();
        Ok(())
    }

    fn set_visible(&mut self, window: WindowId, visible: bool) -> Result<(), ShellError> {
        self.check(window)?;
        self.visible = visible;
        Ok(())
    }

    /// Records the requested mode.
    ///
    /// **A request, and this backend cannot grant it itself.** A browser gives
    /// fullscreen only to code running inside a user-gesture handler, and
    /// nothing on the Rust side ever is: the engine reads a key one frame after
    /// the `keydown` that carried it. The page's shim calls `requestFullscreen`
    /// from the gesture and reports the outcome through
    /// [`__crcbl_web_fullscreen`](shim::__crcbl_web_fullscreen), which is what
    /// moves [`WindowConfiguration::mode`] — so a request made here is honoured
    /// a frame or two later on a page whose shim does that, and never on one
    /// that does not. Read [`WindowState::mode_request_honoured`] rather than
    /// the request, exactly as on a compositor that may refuse.
    fn set_mode(&mut self, window: WindowId, mode: DisplayMode) -> Result<(), ShellError> {
        self.check(window)?;
        if let DisplayMode::Borderless {
            monitor: Some(monitor),
        } = mode
            && self.monitor(monitor).is_none()
        {
            return Err(ShellError::NoSuchMonitor(monitor.0));
        }
        self.requested_mode = mode;
        Ok(())
    }

    /// Records the constraints.
    ///
    /// Hints only, and this backend has nobody to hint to — the canvas is sized
    /// by the document. See [`Shell::set_constraints`], which says no platform
    /// reports effective constraints back.
    fn set_constraints(
        &mut self,
        window: WindowId,
        constraints: SizeConstraints,
    ) -> Result<(), ShellError> {
        self.check(window)?;
        self.requested_constraints = constraints;
        Ok(())
    }

    fn monitors(&self) -> &[MonitorInfo] {
        &self.monitors
    }

    fn pump(&mut self, sink: &mut dyn FnMut(ShellEvent)) {
        // Drained into a local first: the sink may call back into a shim entry
        // point, which borrows the same cell.
        let (events, fullscreen): (Vec<ShellEvent>, bool) = {
            let mut bridge = self.shared.borrow_mut();
            (bridge.queue.drain(..).collect(), bridge.fullscreen)
        };
        // Taken before the sink runs, so a request it makes is the next
        // pump's.
        let live = self.window;
        let frames: Vec<ShellEvent> = self
            .frames
            .take_due(|window| live == Some(window))
            .collect();
        // Before the queue, and applied to the *existing* configuration too: a
        // `fullscreenchange` and the resize it causes arrive in either order,
        // and one that arrives second must not leave the mode describing the
        // other. Taking it here rather than in an event handler is also what
        // makes an Escape-driven exit — which produces no key event at all —
        // visible to the frame that follows it.
        if fullscreen != self.fullscreen {
            self.fullscreen = fullscreen;
            let mode = self.effective_mode();
            if let Some(config) = &mut self.configured {
                config.mode = mode;
            }
        }
        for event in events {
            match &event {
                ShellEvent::Resized {
                    size, scale_factor, ..
                } => self.configure(*size, *scale_factor),
                ShellEvent::Focus { focused, .. } => self.focused = *focused,
                ShellEvent::CloseRequested { .. } => self.close_pending = true,
                _ => {}
            }
            sink(event);
        }
        for frame in frames {
            sink(frame);
        }
    }

    /// Does nothing, because there is nothing a module can run from here.
    ///
    /// The browser queues DOM events into the bridge itself, from callbacks it
    /// runs only between calls into the module, so a load that holds the main
    /// thread holds every one of them and no call made during it can let one
    /// through. The browser's answer to a long load is to return: split it
    /// across frames, the way `crcbl::engine::PolledBoot` splits start-up.
    fn keep_alive(&mut self) {}

    /// Returns immediately, always — a browser main thread cannot block, which
    /// is why [`ShellCaps::EVENT_WAIT`] is clear.
    fn wait_events(&mut self, _timeout: Option<Duration>) {}

    /// Puts the shim's `event.timeStamp` values on the engine's clock.
    ///
    /// `timeStamp` and `performance.now()` share the page's time origin, so the
    /// whole conversion is one subtraction: the engine says how long it has been
    /// running, the last `requestAnimationFrame` said what the browser called
    /// that same instant, and the difference is the offset. Discharges the
    /// trait's "timestamps are rebased" obligation, which this backend
    /// previously left to a default that assumed the two clocks already
    /// coincided.
    fn align_event_clock(&mut self, elapsed: Duration) {
        let mut bridge = self.shared.borrow_mut();
        bridge.clock_offset_ms = elapsed.as_secs_f64() * 1000.0 - bridge.frame_ms;
    }

    fn surface_target(&self, window: WindowId) -> Result<SurfaceTarget, ShellError> {
        self.check(window)?;
        Ok(SurfaceTarget::Web {
            canvas_id: self.canvas_id,
        })
    }

    /// Frees or locks the pointer.
    ///
    /// **A request the shim completes**, like [`set_mode`](Shell::set_mode)
    /// above and for the same reason: `requestPointerLock` is granted only
    /// inside a user gesture. `Ok` here means the mode was recorded and
    /// published for the shim to poll through
    /// [`__crcbl_web_pointer_lock_wanted`](shim::__crcbl_web_pointer_lock_wanted),
    /// not that the pointer is pinned — the player's next click on the canvas
    /// is what does that, and a page with no shim never does it at all.
    /// [`window_state`](Shell::window_state) reports the request, exactly as
    /// [`WindowState::requested_mode`] does; what a consumer can observe of the
    /// *effective* lock is a [`PointerMotion`](ShellEvent::PointerMotion) with
    /// a `raw_delta` and no `abs`.
    ///
    /// Releasing is not gated on anything: `Free` reaches the shim by the same
    /// poll and `exitPointerLock` needs no gesture.
    ///
    /// # Errors
    ///
    /// [`ShellError::Unsupported`] for [`Confined`](PointerMode::Confined): the
    /// Pointer Lock API pins the pointer or leaves it alone, and there is no
    /// third answer for [`POINTER_CONFINE`](ShellCaps::POINTER_CONFINE) to
    /// name.
    fn set_pointer_mode(&mut self, window: WindowId, mode: PointerMode) -> Result<(), ShellError> {
        self.check(window)?;
        if !self.caps().contains(mode.required_cap()) {
            return Err(Self::unsupported(mode.as_str()));
        }
        self.pointer_mode = mode;
        self.shared.borrow_mut().pointer_lock_wanted = mode == PointerMode::Locked;
        Ok(())
    }

    /// Sets the cursor shape, or hides the cursor with `None`.
    ///
    /// **Published for the shim to poll**, like the pointer lock above and
    /// unlike it in one way that matters: nothing here needs a user gesture, so
    /// the shim applies this on its next frame and the request always lands.
    /// What it lands on is the canvas's inline CSS `cursor`, out of
    /// [`__crcbl_web_cursor_ptr`](shim::__crcbl_web_cursor_ptr) and
    /// [`__crcbl_web_cursor_len`](shim::__crcbl_web_cursor_len); a page with no
    /// shim keeps the cursor the document gave it.
    ///
    /// Every [`CursorIcon`] is drawable here, which is not true of every
    /// backend: the enum's variants are CSS keywords and a browser has all of
    /// them. `None` becomes `none`, CSS's own spelling of a hidden cursor.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] for a stale handle.
    fn set_cursor(
        &mut self,
        window: WindowId,
        cursor: Option<CursorIcon>,
    ) -> Result<(), ShellError> {
        self.check(window)?;
        self.cursor = cursor;
        self.shared.borrow_mut().cursor_css =
            cursor.map_or(HIDDEN_CURSOR_CSS, CursorIcon::as_css_name);
        Ok(())
    }

    fn warp_pointer(
        &mut self,
        window: WindowId,
        _position: PhysicalPoint,
    ) -> Result<(), ShellError> {
        self.check(window)?;
        Err(Self::unsupported("pointer warp"))
    }

    /// Answered at the next pump, which the shim runs from
    /// `requestAnimationFrame`.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] for a stale handle.
    fn request_frame(&mut self, window: WindowId) -> Result<(), ShellError> {
        self.check(window)?;
        self.frames.request(window);
        Ok(())
    }

    fn reply_close_request(
        &mut self,
        window: WindowId,
        reply: CloseReply,
    ) -> Result<(), ShellError> {
        self.check(window)?;
        if !self.close_pending {
            return Err(ShellError::NoPendingCloseRequest { window });
        }
        self.close_pending = false;
        match reply {
            // The two answers differ, which they did not before: agreeing to
            // close is what actually ends the window's life here, exactly as
            // calling `destroy_window` would.
            CloseReply::Close => self.destroy_window(window),
            CloseReply::Keep => Ok(()),
        }
    }

    fn clipboard_offer(
        &mut self,
        _window: WindowId,
        _offers: &[ClipboardOffer<'_>],
    ) -> Result<(), ShellError> {
        Err(Self::unsupported("clipboard"))
    }

    fn clipboard_request(
        &mut self,
        _window: WindowId,
        _mime: crate::MimeType,
    ) -> Result<ClipboardRequestId, ShellError> {
        Err(Self::unsupported("clipboard"))
    }

    fn clipboard_readable(&self, _window: WindowId) -> bool {
        false
    }
}

/// Creates a web shell for `canvas_id`.
///
/// Called from the backend registry for `CRCBL_SHELL=web` and
/// `open_backend(Web)`; see [`canvas_id`] for where the id comes from.
///
/// # Errors
///
/// None today — the browser objects only when a canvas is used.
pub fn open(canvas_id: u32) -> Result<WebShell, ShellError> {
    Ok(WebShell::new(canvas_id))
}

#[cfg(test)]
mod tests;
