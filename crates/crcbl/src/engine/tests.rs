//! Unit tests for [`super::Loop`].

mod boot_flow;
// The confirm flow's checks, on the same fixture.
mod confirm_flow;
mod console_flow;
mod context_flow;
mod drive_flow;
// The loop's frame requests, on a null context the fixture presents
// through.
mod frame_gate;
mod harness;
mod hosted_flow;
mod input_flow;
// The game's resolution trace through the loop, on the same fixture.
mod input_trace;
mod menu_flow;
mod pacing;
mod pad_flow;
mod paths_and_errors;
mod settings_flow;

// The Steam limb's checks, which run on this module's fixture.

#[cfg(all(
    feature = "steam",
    target_pointer_width = "64",
    any(target_os = "linux", target_os = "windows", target_os = "macos")
))]
mod steam_limb;
mod touch_flow;
mod traced;
mod ui_scale;
mod window_flow;

use super::*;
use harness::*;
