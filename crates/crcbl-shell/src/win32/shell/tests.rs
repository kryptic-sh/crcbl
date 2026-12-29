// Every test here takes the real desktop through `desktop::shell` and most open
// visible windows, so each is `#[ignore]`d: an unattended `cargo test` or
// nextest sweep opens none. `tests/run-win32-e2e.ps1`, which CI's `windows`
// job runs, selects them with `--run-ignored all` beside the
// e2e binary and fails a run that executed none.

use super::Win32Shell;
#[cfg(feature = "accesskit")]
use harness::{
    hwnd_of,
    window,
};

#[cfg(feature = "accesskit")]
mod accessibility;
mod clipboard;
mod desktop;
mod harness;
mod input;
mod lifecycle;
mod panels;
mod popups;
mod waits;
