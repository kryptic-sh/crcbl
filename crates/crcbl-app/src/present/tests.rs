//! The presenter against the null backend: the adapter walk, the composite
//! alpha, the swapchain, the frame ring, the pacing and the device's own
//! failures, each injected through the backend's recorder.

use super::*;

use crate::window::wait_for_configure;
use crcbl_shell::HeadlessShell;

use harness::*;

// The backend walk past a backend that refuses the window.
mod backend_walk;

// Opens, submits and read-backs that fail part way leave nothing alive.
mod failed_open;

// The present-feedback start-up lines.
mod feedback;

// Frame requests pacing the presents.
mod frame_gate;

// Fixtures and recorder helpers every test module builds on.
mod harness;

// An offscreen presenter with no window behind it.
mod offscreen;

// Opening a presenter and the adapter walk its start-up runs.
mod open_flow;

// Pacing the display: the resolution, the switches and the waits.
mod pacing_flow;

// The window's present hook, told about every present.
mod present_hook;

// Resizes, out-of-date swapchains and device loss.
mod reconfigure;

// Several windows on one device.
mod shared;

// Submitting frames: batches, retirement and the loop's ring.
mod submission;

// The present-wait span, recorded in a traced child process.
mod traced;

// Composite alpha for transparent windows.
mod transparency;
