//! Test-only scaffolding: map a window's surface so a compositor will manage
//! it, and give its seat real input devices.
//!
//! **Compiled only with the `wayland-e2e` feature**, which nothing but
//! `tests/run-wayland-e2e.sh` and the CI job it drives turns on.
//!
//! # Why there is a virtual keyboard and pointer in here
//!
//! A wlroots **headless** compositor has no input devices, so its `wl_seat`
//! advertises `capabilities = 0` and a client bound to it receives no key, no
//! button and no motion, ever. Driving sway's IPC does not help:
//! `swaymsg seat seat0 cursor move 100 100` returns `"success": true` and moves
//! nothing, because there is no cursor to move.
//!
//! [`VirtualInput`](crate::wayland_test_support::VirtualInput) creates a
//! `zwp_virtual_keyboard_v1` and a
//! `zwlr_virtual_pointer_v1` on that seat instead. Everything they send goes
//! through the compositor's **whole** input path — focus, surface hit-testing,
//! serials, XKB state, frame batching — before it comes back to the client
//! under test, which cannot tell it from a physical mouse. That is the
//! difference between testing our own plumbing and testing the thing that has
//! to work.
//!
//! It also gets the seat-capability lifecycle for free: the seat starts empty,
//! gains `pointer | keyboard` when
//! [`VirtualInput::attach`](crate::wayland_test_support::VirtualInput::attach)
//! runs, and loses
//! them again when it is dropped — the mid-session hotplug the backend has to
//! survive.
//!
//! # Why this has to exist, and why it is not in the shell
//!
//! This is the most important thing P0.5a learned from a real compositor. On
//! Wayland a surface is **mapped exactly while it has a buffer**, and an
//! unmapped `xdg_toplevel`:
//!
//! * gets exactly one `xdg_surface.configure`, whose `xdg_toplevel.configure`
//!   carries `0 × 0` — "you choose";
//! * is not in the window manager's tree, so `swaymsg [app_id=…] resize` and
//!   `swaymsg [app_id=…] kill` match nothing at all;
//! * does not get a new configure for `set_fullscreen`, because the compositor
//!   has nothing to place.
//!
//! So *every* interesting configure — a real geometry, a fullscreen size, a
//! user resize, a close request — is downstream of attaching a buffer. And
//! attaching a buffer is **the renderer's job**: at P1 `crcbl-vk`'s swapchain
//! presents, which attaches, which maps. The windowing rules in
//! `docs/backends.md` put presentation in the HAL, so a shell that carried a `wl_shm` pool around
//! would own a second, worse presentation path forever.
//!
//! The resolution is this module: the smallest possible stand-in for the
//! swapchain — one zero-filled `wl_shm` buffer — behind a feature flag, so the
//! end-to-end suite can drive the *whole* lifecycle a year before the renderer
//! exists. It is deleted when P1's swapchain can do it for real.
//!
//! It deliberately goes through the public seam: it takes a `&dyn Shell` and
//! reads the handles out of [`SurfaceTarget`], exactly as `crcbl-vk` will. If
//! that is not enough information to present, the seam is wrong, and this is
//! the cheapest possible check of that.

mod drag;
mod hotplug;
mod input_method;
mod virtual_input;

pub use drag::DragSource;
pub use hotplug::GlobalHotplug;
pub use input_method::InputMethod;
pub use virtual_input::VirtualInput;

use core::ffi::{
    c_char,
    c_int,
    c_uint,
    c_void,
};
use core::ptr;
use std::cell::{
    Cell,
    RefCell,
};
use std::collections::HashMap;
use std::ffi::CString;

use crcbl_core::SurfaceTarget;

use super::ffi::{
    self,
    WlArgument,
    WlDisplay,
    WlMessage,
    WlProxy,
};
use super::protocol::wayland::{
    wl_registry,
    wl_shm,
    wl_shm_pool,
    wl_surface,
};
use crate::{
    PhysicalSize,
    Shell,
    ShellError,
    WindowId,
};

unsafe extern "C" {
    fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
    fn ftruncate(fd: c_int, length: i64) -> c_int;
    fn write(fd: c_int, buf: *const c_void, count: usize) -> isize;
    fn close(fd: c_int) -> c_int;
    fn shutdown(fd: c_int, how: c_int) -> c_int;
}

/// `SHUT_RDWR`, the same value on Linux and the BSDs.
const SHUT_RDWR: c_int = 2;

/// State the registry dispatcher below fills in.
struct ShmBinding {
    registry: *mut WlProxy,
    shm: *mut WlProxy,
}

/// Binds `wl_shm` when the registry advertises it, and ignores everything else.
///
/// A private registry rather than one bound by the shell: `wl_shm` is not a
/// global the window lifecycle needs, and adding it to the backend so that a
/// test could reach it would put shared-memory presentation into the shipping
/// code path.
unsafe extern "C" fn bind_shm(
    user_data: *const c_void,
    _target: *mut c_void,
    opcode: u32,
    message: *const WlMessage,
    args: *mut WlArgument,
) -> c_int {
    // SAFETY: `user_data` is the `*mut ShmBinding` passed to
    // `wl_proxy_add_dispatcher` in `map_window`. It points into a `Box` that
    // outlives the registry proxy — which `map_window` destroys before it
    // returns, so no later `global`/`global_remove` can reach a freed
    // allocation. It used to point at `map_window`'s own stack frame, and an
    // output hotplug after that frame was gone re-entered here through it.
    let state = unsafe { &mut *user_data.cast::<ShmBinding>().cast_mut() };
    // SAFETY: this dispatcher is attached only to a `wl_registry`, and these
    // are the arguments libwayland passed it.
    let global = unsafe { registry_global(opcode, message, args) };
    if let Some((name, interface, version)) = global
        && interface.as_c_str() == wl_shm::NAME
        && state.shm.is_null()
    {
        // SAFETY: the registry is live, and binding from inside a dispatch is
        // ordinary libwayland usage — the request is queued, not reentrant.
        state.shm =
            unsafe { wl_registry::bind(state.registry, name, &wl_shm::INTERFACE, version.min(1)) };
    }
    0
}

/// A `wl_registry.global` event's name, interface and version, with the
/// interface copied out of libwayland's closure storage.
///
/// # Safety
///
/// `opcode`, `message` and `args` must be what libwayland passed a dispatcher
/// attached to a `wl_registry`.
unsafe fn registry_global(
    opcode: u32,
    message: *const WlMessage,
    args: *mut WlArgument,
) -> Option<(u32, CString, u32)> {
    // SAFETY: the caller passes a registry dispatcher's own arguments, so
    // `args` is that interface's array for `opcode`, and the interface string
    // is copied before the closure returns.
    unsafe {
        ffi::with_dispatcher_args(message, args, |args| {
            match wl_registry::decode_event(opcode, args) {
                Some(wl_registry::Event::Global {
                    name,
                    interface,
                    version,
                }) => Some((name, interface.to_owned(), version)),
                _ => None,
            }
        })
    }
}

/// Swallows the events of objects this module creates but does not read.
///
/// `wl_shm.format` and `wl_buffer.release` both arrive; a proxy with no
/// dispatcher at all makes libwayland log a warning per event, which buries the
/// compositor log the harness prints on failure.
unsafe extern "C" fn ignore(
    _user_data: *const c_void,
    _target: *mut c_void,
    _opcode: u32,
    _message: *const WlMessage,
    _args: *mut WlArgument,
) -> c_int {
    0
}

/// Attaches a zero-filled buffer to `window`'s surface, so the compositor maps
/// it.
///
/// Call it *after* the first configure, which is when `xdg-shell` first permits
/// a buffer. The next `pump` will see the compositor's real geometry.
///
/// The buffer is the size the window was last told, presented as a presenter
/// would, through the window's hook; see [`present_at`].
///
/// # Errors
///
/// [`ShellError::InvalidWindow`] for a stale handle, or
/// [`ShellError::Backend`] if the compositor has no `wl_shm` or the anonymous
/// file could not be created.
///
/// # Panics
///
/// Never; every fallible step is reported as an error.
pub fn map_window(shell: &dyn Shell, window: WindowId) -> Result<(), ShellError> {
    let size = shell
        .window_state(window)?
        .size()
        .ok_or_else(|| ShellError::Backend("map_window before the first configure".to_string()))?;
    present_at(shell, window, size)
}

/// Attaches and commits a zero-filled buffer of `size` to `window`'s surface,
/// as a presenter does: [`will_present`](crate::PresentHook::will_present) on
/// the window's hook just before the commit, and
/// [`presented`](crate::PresentHook::presented) after it. The hook is kept for
/// the window's next frames, on this thread, as a presenter keeps its own.
///
/// [`map_window`] at a size the caller chooses, which stands in for a frame
/// drawn at any size: the one the caller was told, or one it drew before it
/// heard.
///
/// # Errors
///
/// As [`map_window`], but for the configure, which it does not need.
pub fn present_at(
    shell: &dyn Shell,
    window: WindowId,
    size: crate::PhysicalSize,
) -> Result<(), ShellError> {
    let hook = kept_hook(shell, window)?;
    attach(shell, window, size, hook.as_ref())?;
    if let Some(hook) = hook {
        hook.presented();
    }
    Ok(())
}

thread_local! {
    /// The hook [`present_at`] presents each window through, kept as a
    /// presenter keeps its own: a window whose last hook is dropped stops
    /// waiting for frames, which a hook taken and dropped around each frame
    /// would make of every window here.
    ///
    /// Keyed by the surface as well as the handle: handles start at the same
    /// value in every shell, and a test with a second session would otherwise
    /// present its window through the first session's hook. An entry goes
    /// with its window, in [`forget`].
    static HOOKS: RefCell<HashMap<(usize, WindowId), crate::PresentHook>> =
        RefCell::new(HashMap::new());

    /// The size of each surface's last configure, recorded by the backend as
    /// it applies one: what [`last_configure`] reads. Kept here, by surface,
    /// rather than in the shell, so reading it needs nothing of the shell but
    /// its surface target. An entry goes with its window, in [`forget`].
    static CONFIGURES: RefCell<HashMap<usize, PhysicalSize>> = RefCell::new(HashMap::new());

    /// Every `wl_keyboard.key` release dispatched on this thread, counted by
    /// the backend: what [`key_releases_dispatched`] reads.
    static KEY_RELEASES: Cell<u64> = const { Cell::new(0) };
}

/// How many key releases a shell on this thread has heard from the compositor,
/// counted as each is dispatched and so before any [`Shell::pump`] acts on it.
/// Reading it reads nothing from the socket, which is what tells a test that a
/// release had arrived without it waiting for one.
pub fn key_releases_dispatched() -> u64 {
    KEY_RELEASES.get()
}

/// Counts one release; see [`key_releases_dispatched`].
pub(super) fn record_key_release() {
    KEY_RELEASES.set(KEY_RELEASES.get() + 1);
}

/// `window`'s kept hook, taken from the shell the first time.
fn kept_hook(
    shell: &dyn Shell,
    window: WindowId,
) -> Result<Option<crate::PresentHook>, ShellError> {
    let key = (surface_key(shell, window)?, window);
    if let Some(hook) = HOOKS.with_borrow(|hooks| hooks.get(&key).cloned()) {
        return Ok(Some(hook));
    }
    let hook = shell.present_hook(window)?;
    if let Some(hook) = &hook {
        HOOKS.with_borrow_mut(|hooks| hooks.insert(key, hook.clone()));
    }
    Ok(hook)
}

/// [`present_at`] without the hook: a frame committed by a client that
/// presents through its own swapchain and never tells the shell, which is
/// what keeps the window committing everything as it comes.
///
/// # Errors
///
/// As [`present_at`].
pub fn present_raw(
    shell: &dyn Shell,
    window: WindowId,
    size: crate::PhysicalSize,
) -> Result<(), ShellError> {
    attach(shell, window, size, None)
}

/// The size of the compositor's last configure of `window`, before anything
/// waiting for a frame is laid over it, as the window state is: what the
/// compositor has applied, where [`Shell::window_state`] says what the caller
/// was told. `None` before the first configure.
///
/// # Errors
///
/// [`ShellError::InvalidWindow`] for a stale handle.
pub fn last_configure(
    shell: &dyn Shell,
    window: WindowId,
) -> Result<Option<crate::PhysicalSize>, ShellError> {
    let surface = surface_key(shell, window)?;
    Ok(CONFIGURES.with_borrow(|configures| configures.get(&surface).copied()))
}

/// What the backend tells this module of a configure: the size the
/// compositor configured `surface` at, for [`last_configure`].
pub(super) fn record_configure(surface: *mut WlProxy, size: PhysicalSize) {
    CONFIGURES.with_borrow_mut(|configures| configures.insert(surface as usize, size));
}

/// What the backend tells this module as it destroys a window: what it kept
/// for the window goes, so a later surface at the same address starts clean.
pub(super) fn forget(surface: *mut WlProxy, window: WindowId) {
    let key = surface as usize;
    CONFIGURES.with_borrow_mut(|configures| configures.remove(&key));
    let hook = HOOKS.with_borrow_mut(|hooks| hooks.remove(&(key, window)));
    drop(hook);
}

/// `window`'s surface as a key into this module's maps.
fn surface_key(shell: &dyn Shell, window: WindowId) -> Result<usize, ShellError> {
    let SurfaceTarget::Wayland { surface, .. } = shell.surface_target(window)? else {
        return Err(ShellError::Backend(
            "not a Wayland window; this helper is only for the Wayland backend".to_string(),
        ));
    };
    Ok(surface.as_ptr() as usize)
}

/// Attaches and commits the buffer [`present_at`] and [`present_raw`] stand
/// in for a frame with, telling `hook` first if there is one.
fn attach(
    shell: &dyn Shell,
    window: WindowId,
    size: crate::PhysicalSize,
    hook: Option<&crate::PresentHook>,
) -> Result<(), ShellError> {
    let SurfaceTarget::Wayland {
        display, surface, ..
    } = shell.surface_target(window)?
    else {
        return Err(ShellError::Backend(
            "not a Wayland window; this helper is only for the Wayland backend".to_string(),
        ));
    };

    let lib = ffi::load().map_err(|detail| ShellError::Backend(detail.to_string()))?;
    let display: *mut WlDisplay = display.as_ptr().cast();
    let surface: *mut WlProxy = surface.as_ptr().cast();

    // Boxed, not a local: the pointer goes to `wl_proxy_add_dispatcher` and
    // libwayland keeps it for as long as the registry proxy lives. A local left
    // `bind_shm` holding a pointer into a dead stack frame, which any later
    // `wl_registry.global`/`global_remove` — an output hotplug, which this
    // suite provokes deliberately — would have followed. `VirtualInput::attach`
    // and `DragSource::attach` box theirs for the same reason.
    let mut binding = Box::new(ShmBinding {
        registry: ptr::null_mut(),
        shm: ptr::null_mut(),
    });
    // SAFETY: the display belongs to the shell and is live for as long as the
    // shell is borrowed. The registry, the roundtrip and the dispatcher all run
    // on this thread, and the boxed `binding` outlives the registry proxy.
    unsafe {
        binding.registry =
            super::protocol::wayland::wl_display::get_registry(ffi::display_as_proxy(display));
        if binding.registry.is_null() {
            return Err(ShellError::Backend("wl_display.get_registry".to_string()));
        }
        (lib.proxy_add_dispatcher)(
            binding.registry,
            bind_shm,
            ptr::from_mut(binding.as_mut()).cast(),
            ptr::null_mut(),
        );
        // Two round trips: the first delivers the globals, the second the
        // `wl_shm.format` events that follow the bind.
        if (lib.display_roundtrip)(display) < 0 || (lib.display_roundtrip)(display) < 0 {
            (lib.proxy_destroy)(binding.registry);
            return Err(ShellError::Backend("roundtrip failed".to_string()));
        }
    }
    let shm = binding.shm;
    // The private registry has done its one job. Destroying it here — rather
    // than leaking one per call, as this used to — is also what makes
    // `bind_shm` unreachable from now on.
    // SAFETY: the registry was created on this connection above and nothing
    // else refers to it. `wl_registry` has no protocol destructor, so a
    // client-side destroy is the whole of it.
    unsafe { (lib.proxy_destroy)(binding.registry) };
    if shm.is_null() {
        return Err(ShellError::Backend(
            "the compositor does not advertise wl_shm".to_string(),
        ));
    }
    // SAFETY: `shm` was just bound on this connection.
    unsafe { (lib.proxy_add_dispatcher)(shm, ignore, ptr::null(), ptr::null_mut()) };
    // Last before the commit, as a presenter tells it, and after the
    // roundtrips above, which dispatch the shell's events.
    if let Some(hook) = hook {
        hook.will_present(size);
    }
    let result = attach_shm_buffer(lib, display, surface, size, shm);
    // SAFETY: `shm` is live and unused from here; the pool created from it is a
    // separate object that deliberately outlives it. `wl_shm.release` only
    // exists at version 2 and this binds version 1, so a client-side destroy is
    // the only way to say it.
    unsafe { (lib.proxy_destroy)(shm) };
    result
}

/// Wraps an anonymous file in a `wl_buffer` and attaches it to `surface`.
///
/// Split out of [`map_window`] so the private registry and `wl_shm` have
/// exactly one place to be destroyed, whichever step fails.
fn attach_shm_buffer(
    lib: &'static ffi::Lib,
    display: *mut WlDisplay,
    surface: *mut WlProxy,
    size: crate::PhysicalSize,
    shm: *mut WlProxy,
) -> Result<(), ShellError> {
    let stride = i64::from(size.width) * 4;
    let length = stride * i64::from(size.height);
    // SAFETY: the name is a NUL-terminated literal; `memfd_create` returns a
    // new descriptor or -1, and takes no ownership of anything.
    let fd = unsafe { memfd_create(c"crcbl-e2e".as_ptr(), 0) };
    if fd < 0 {
        return Err(ShellError::Backend("memfd_create failed".to_string()));
    }
    // SAFETY: `fd` is the descriptor just returned, and `length` is positive.
    if unsafe { ftruncate(fd, length) } != 0 {
        // SAFETY: closing the descriptor we just opened, once.
        unsafe { close(fd) };
        return Err(ShellError::Backend("ftruncate failed".to_string()));
    }

    // SAFETY: every proxy is live on this connection, `fd` names a file of
    // exactly `length` bytes, and the buffer geometry matches it — which is
    // what `wl_shm` validates and disconnects the client over. The pool and
    // buffer are intentionally not destroyed: this helper's connection is torn
    // down by the end of the test that called it.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the sizes come from a compositor configure and are far below i32::MAX"
    )]
    unsafe {
        let pool = wl_shm::create_pool(shm, fd, length as i32);
        (lib.proxy_add_dispatcher)(pool, ignore, ptr::null(), ptr::null_mut());
        let buffer = wl_shm_pool::create_buffer(
            pool,
            0,
            size.width as i32,
            size.height as i32,
            stride as i32,
            wl_shm::format::ARGB8888,
        );
        (lib.proxy_add_dispatcher)(buffer, ignore, ptr::null(), ptr::null_mut());
        wl_surface::attach(surface, buffer, 0, 0);
        wl_surface::damage(surface, 0, 0, size.width as i32, size.height as i32);
        wl_surface::commit(surface);
        (lib.display_flush)(display);
        close(fd);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Driving two clients in a known order
// ---------------------------------------------------------------------------

/// Blocks until the compositor has **processed** every request this connection
/// has sent, and dispatches the events that came back.
///
/// [`Shell::pump`] reads whatever has arrived by the time it runs; it cannot
/// say whether the compositor has yet acted on what was sent. The difference
/// is the whole test wherever *two* clients are involved and the order between
/// them is the thing under test — a `wl_data_offer.receive` on one connection
/// only becomes a `wl_data_source.send` on the other once the compositor has
/// processed it, and a test that pumped for a while instead would be asserting
/// against the scheduler.
///
/// Used in that pairing: roundtrip the reader, so every `receive` it issued has
/// been processed and every `send` they produced is queued on the writer's
/// connection; then roundtrip the writer, so all of them are dispatched before
/// its next [`Shell::pump`] acts on any of them.
///
/// What it dispatches is queued, not applied — the backend's own dispatcher
/// fills its event sink and the next `pump` is where it acts, exactly as
/// [`GlobalHotplug`]'s synthetic events do.
///
/// # Errors
///
/// [`ShellError::InvalidWindow`] for a stale handle, or
/// [`ShellError::Backend`] if this is not a Wayland window, if
/// libwayland-client cannot be loaded, or if the connection is gone.
pub fn roundtrip(shell: &dyn Shell, window: WindowId) -> Result<(), ShellError> {
    let SurfaceTarget::Wayland { display, .. } = shell.surface_target(window)? else {
        return Err(ShellError::Backend(
            "not a Wayland window; this helper is only for the Wayland backend".to_string(),
        ));
    };
    let lib = ffi::load().map_err(|detail| ShellError::Backend(detail.to_string()))?;
    let display: *mut WlDisplay = display.as_ptr().cast();
    // SAFETY: the display belongs to the shell and is live for as long as the
    // shell is borrowed. The roundtrip runs on this thread, and everything it
    // dispatches goes through the dispatcher the backend attached to its own
    // proxies — which pushes into the sink and returns, taking no reference to
    // the shell this call is holding.
    if unsafe { (lib.display_roundtrip)(display) } < 0 {
        return Err(ShellError::Backend("roundtrip failed".to_string()));
    }
    Ok(())
}

/// Reads what the compositor has sent into libwayland's queues **without
/// dispatching any of it** — what Mesa's Vulkan WSI does to the shell's events
/// when it reads the shared display during a present. Waits up to `timeout_ms`
/// for the socket to become readable.
///
/// Answers whether it read: `false` when nothing arrived in time, or when
/// events were already queued, in which case `wl_display_prepare_read`
/// refuses and there is nothing for this helper to add.
///
/// # Errors
///
/// As [`roundtrip`], and [`ShellError::Backend`] if the read itself fails.
pub fn read_without_dispatching(
    shell: &dyn Shell,
    window: WindowId,
    timeout_ms: c_int,
) -> Result<bool, ShellError> {
    let SurfaceTarget::Wayland { display, .. } = shell.surface_target(window)? else {
        return Err(ShellError::Backend(
            "not a Wayland window; this helper is only for the Wayland backend".to_string(),
        ));
    };
    let lib = ffi::load().map_err(|detail| ShellError::Backend(detail.to_string()))?;
    let display: *mut WlDisplay = display.as_ptr().cast();
    // SAFETY: the display belongs to the shell and is live while it is
    // borrowed, and this runs on the shell's thread. `prepare_read` is paired
    // with exactly one `read_events` or `cancel_read`, as libwayland requires;
    // nothing here dispatches, so no dispatcher runs.
    unsafe {
        if (lib.display_prepare_read)(display) != 0 {
            return Ok(false);
        }
        let fd = (lib.display_get_fd)(display);
        if !ffi::poll_readable_with(fd, &[], timeout_ms) {
            (lib.display_cancel_read)(display);
            return Ok(false);
        }
        if (lib.display_read_events)(display) < 0 {
            return Err(ShellError::Backend(
                "wl_display_read_events failed".to_string(),
            ));
        }
    }
    Ok(true)
}

/// Cuts the shell's connection the way a compositor that died does: the
/// socket is shut both ways under libwayland, so the next read finds it
/// closed. The descriptor stays open, and the shell's own teardown closes it.
///
/// # Errors
///
/// As [`roundtrip`], and [`ShellError::Backend`] if `shutdown` fails.
pub fn sever(shell: &dyn Shell, window: WindowId) -> Result<(), ShellError> {
    let SurfaceTarget::Wayland { display, .. } = shell.surface_target(window)? else {
        return Err(ShellError::Backend(
            "not a Wayland window; this helper is only for the Wayland backend".to_string(),
        ));
    };
    let lib = ffi::load().map_err(|detail| ShellError::Backend(detail.to_string()))?;
    let display: *mut WlDisplay = display.as_ptr().cast();
    // SAFETY: the display belongs to the shell and is live while it is
    // borrowed; `shutdown` changes the socket's state and frees nothing.
    let severed = unsafe { shutdown((lib.display_get_fd)(display), SHUT_RDWR) };
    if severed != 0 {
        return Err(ShellError::Backend(format!(
            "shutdown failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    Ok(())
}

/// The most clipboard payloads one selection may have in flight at once.
///
/// The backend's bound, re-exported: the module that owns it is crate-private,
/// and a test that spelled the number instead would go on passing against a cap
/// that had moved. See `linux::transfer::PENDING_WRITES_CAPACITY` for why there
/// is one and why the **newest** request past it is the one refused.
pub const MAX_PENDING_CLIPBOARD_WRITES: usize = crate::linux::transfer::PENDING_WRITES_CAPACITY;

// ---------------------------------------------------------------------------
// Virtual input devices
// ---------------------------------------------------------------------------

/// The XKB keymap [`VirtualInput`] uploads.
///
/// **Hand-written and self-contained on purpose.** Two properties matter:
///
/// * **Determinism.** A test that asserts `KeyW` produces the keysym `w` must
///   not depend on the developer's or the runner's configured layout. This
///   keymap always says `w`.
/// * **No `include`.** The usual `include "complete"` in `xkb_types` and
///   `xkb_compat` reads `xkeyboard-config`'s data files off disk, so a runner
///   without that package would fail in a way that looks like our bug. Every
///   key type, interpretation and modifier map this suite needs is spelled out
///   here.
///
/// It covers a deliberately small keyboard: enough letters to type with, both
/// Shift keys, Control, Alt, Caps Lock, Space, Return, Backspace and an arrow.
/// Modifier keys carry `repeat = False`, which is what makes the key-repeat
/// test meaningful — a keymap where everything repeats would prove nothing
/// about the `xkb_keymap_key_repeats` guard.
///
/// Verified to compile with `xkbcli compile-keymap --keymap`.
pub const TEST_KEYMAP: &str = include_str!("e2e-keymap.xkb");
