//! Pointer lock and confinement (`pointer-constraints-v1`) lifecycle.

use core::ptr;

use crate::{
    PointerMode,
    WindowId,
};

#[cfg(doc)]
use super::WlWindow;
use super::ffi::WlProxy;
use super::protocol::pointer_constraints::{
    zwp_locked_pointer_v1,
    zwp_pointer_constraints_v1,
};
use super::{
    ObjectKind,
    WaylandShell,
};

impl WaylandShell {
    /// Rebuilds every window's pointer constraint against the current seats.
    ///
    /// Called when a mode changes and when a seat gains a pointer, because a
    /// constraint is a per-`(surface, pointer)` object and a pointer that did
    /// not exist yet could not have one.
    pub(super) fn reapply_constraints(&mut self) {
        let windows: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|(_, window)| window.pointer_mode.is_captured())
            .map(|(handle, _)| handle.cast())
            .collect();
        for window in windows {
            let mode = self
                .window(window)
                .map_or(PointerMode::Free, |w| w.pointer_mode);
            self.rebuild_constraint(window, mode);
        }
    }

    /// Destroys and recreates one window's constraints for `mode`.
    pub(super) fn rebuild_constraint(&mut self, window: WindowId, mode: PointerMode) {
        let existing = match self.window_mut(window) {
            Ok(state) => {
                state.pointer_mode = mode;
                core::mem::take(&mut state.constraints)
            }
            Err(_) => return,
        };
        for (_, proxy) in existing {
            // SAFETY: each proxy is a live constraint object created below, and
            // the two interfaces share one destructor — see
            // `constraint_destructor`.
            unsafe { self.conn.release(proxy, constraint_destructor()) };
        }
        if mode == PointerMode::Free || self.conn.pointer_constraints.is_null() {
            self.conn.flush();
            return;
        }
        let Ok(surface) = self.window(window).map(|state| state.surface) else {
            return;
        };
        let manager = self.conn.pointer_constraints;
        let pointers: Vec<*mut WlProxy> = self
            .seats
            .iter()
            .map(|seat| seat.pointer)
            .filter(|pointer| !pointer.is_null())
            .collect();
        let mut created = Vec::with_capacity(pointers.len());
        for pointer in pointers {
            // A null region means "the whole surface", and `persistent` means
            // the constraint reactivates whenever the compositor is willing
            // again — the behaviour a game wants across an alt-tab, rather than
            // a one-shot that silently never comes back.
            // SAFETY: the manager, surface and pointer are all live on this
            // connection; a null region is the protocol's own "entire surface".
            let proxy = unsafe {
                match mode {
                    PointerMode::Locked => zwp_pointer_constraints_v1::lock_pointer(
                        manager,
                        surface,
                        pointer,
                        ptr::null_mut(),
                        zwp_pointer_constraints_v1::lifetime::PERSISTENT,
                    ),
                    _ => zwp_pointer_constraints_v1::confine_pointer(
                        manager,
                        surface,
                        pointer,
                        ptr::null_mut(),
                        zwp_pointer_constraints_v1::lifetime::PERSISTENT,
                    ),
                }
            };
            // The `locked`/`unlocked` and `confined`/`unconfined` events say
            // whether the constraint is currently active. Nothing in the seam
            // reports that — `WindowState::pointer_mode` is what was asked for
            // — so they are swallowed rather than left to warn.
            self.conn.watch(proxy, ObjectKind::Ignored);
            created.push((pointer as usize, proxy));
        }
        if let Ok(state) = self.window_mut(window) {
            state.constraints = created;
        }
        self.conn.flush();
    }

    /// Destroys the constraints that name a seat's pointer, because it is going
    /// away.
    ///
    /// Sent as the protocol destructor and sent **first**, before the
    /// `wl_pointer` itself is released: a constraint whose proxy is merely
    /// freed client-side leaves the server-side object alive for the rest of
    /// the session, and on a compositor that keys the lock off the object
    /// rather than the pointer that is a pointer that never comes back.
    ///
    /// Only this seat's constraints go — another seat's mouse is still plugged
    /// in and still locked. The windows keep their
    /// [`PointerMode`], so
    /// [`add_pointer`](Self::add_pointer) restores this seat's when a pointer
    /// reappears.
    pub(super) fn drop_window_constraints_for_seat(&mut self, index: usize) {
        let pointer = self.seats[index].pointer as usize;
        let windows: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|(_, window)| {
                window
                    .constraints
                    .iter()
                    .any(|(owner, _)| *owner == pointer)
            })
            .map(|(handle, _)| handle.cast())
            .collect();
        for window in windows {
            let doomed: Vec<*mut WlProxy> = match self.window_mut(window) {
                Ok(state) => {
                    let (mine, theirs) = state
                        .constraints
                        .iter()
                        .partition::<Vec<_>, _>(|(owner, _)| *owner == pointer);
                    state.constraints = theirs;
                    mine.into_iter().map(|(_, proxy)| proxy).collect()
                }
                Err(_) => continue,
            };
            for proxy in doomed {
                // SAFETY: each is a live constraint object created by
                // `rebuild_constraint`, destroyed exactly once.
                unsafe { self.conn.release(proxy, constraint_destructor()) };
            }
        }
        self.conn.flush();
    }
}

/// The destructor request shared by both constraint interfaces.
///
/// `zwp_locked_pointer_v1.destroy` and `zwp_confined_pointer_v1.destroy` are
/// opcode 0 on both interfaces, take no arguments, and are the only requests
/// this backend ever sends on either — so one function genuinely serves both,
/// and which of the two names it is spelled with is a documentation choice, not
/// a dispatch. Nothing here can dispatch on the kind anyway:
/// [`WlWindow::constraints`] records the pointer and the proxy, not which
/// interface the proxy is. This used to carry a
/// `let _ = zwp_confined_pointer_v1::REQ_DESTROY;` that did nothing but make
/// the call sites' "named per kind" comments look substantiated.
pub(super) const fn constraint_destructor() -> unsafe fn(*mut WlProxy) {
    zwp_locked_pointer_v1::destroy
}
