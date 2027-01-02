//! The locked pointer's recentre margin, for the backends that warp.
//!
//! X11 and Win32 hold a locked pointer inside its window and warp it back
//! before it comes to rest against an edge. Wayland and AppKit have a real lock
//! and need none of this.

/// How far from the centre a locked pointer may drift before it is warped back.
///
/// A fraction of the window rather than a fixed margin, so the behaviour is the
/// same on a 640×480 window and a 4K one.
pub(crate) const LOCK_RECENTRE_FRACTION: f64 = 0.25;
