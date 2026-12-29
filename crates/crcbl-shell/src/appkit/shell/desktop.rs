//! Desktop-wide AppKit state: presentation options and secure event input.

use crate::DisplayMode;

use super::super::ffi;
use super::super::geometry;
use super::super::keys::{
    self,
    Secure,
    SecureInput,
};
use super::AppKitShell;

impl AppKitShell {
    /// Puts the menu bar and the Dock where the current set of windows wants
    /// them.
    ///
    /// Presentation options are a **process** property — there is one menu bar —
    /// so they cannot be a per-window setting the way a style mask is. This is
    /// the Win32 backend's cursor-clip problem in a different costume, and it
    /// gets the same answer: the shell owns the desktop-wide state, derives it
    /// from all its windows, and hands it back on the way out.
    ///
    /// Written only when it changes, because `setPresentationOptions:` is a
    /// visible transition rather than an idempotent assignment.
    pub(in super::super) fn refresh_presentation(&mut self) {
        let borderless = self
            .windows
            .iter()
            .any(|(_, state)| state.effective_mode.is_borderless());
        // Through `geometry` rather than inline, so the pairing rule — the
        // menu-bar bit is only legal beside a Dock bit, and an illegal
        // combination *raises* — is enforced in the one place that has a test.
        let wanted = geometry::presentation_options(if borderless {
            DisplayMode::Borderless { monitor: None }
        } else {
            DisplayMode::Windowed
        });
        if wanted == self.presentation {
            crcbl_core::log::debug!("presentation: already {wanted:#x}, nothing sent");
            return;
        }
        // **Printed before the send, not after.** `setPresentationOptions:`
        // raises on a combination it dislikes, and an Objective-C exception
        // unwinding into Rust aborts the process — so a line printed afterwards
        // is a line that never runs on the one occasion it is wanted. This
        // backend has already paid for a `crcbl_core::log::warn!` with no logger behind it
        // and for a duration where a value belonged; a diagnostic that reports
        // only on the paths that did not fail is the same defect again.
        crcbl_core::log::debug!(
            "presentation: setting {wanted:#x} (was {:#x}), borderless windows {borderless}, \
             {} window(s)",
            self.presentation,
            self.windows.len()
        );
        self.presentation = wanted;
        // SAFETY: `self.app` is the live `NSApplication` singleton, and `wanted`
        // is one of the two combinations `geometry::presentation_options`
        // produces — never the menu-bar bit on its own, which would raise.
        unsafe { ffi::msg_set_usize(self.app, ffi::sel(c"setPresentationOptions:"), wanted) };
        crcbl_core::log::debug!("presentation: {wanted:#x} accepted");
    }

    /// Holds secure event input while the window with the keyboard has a
    /// password or PIN field, and gives it back otherwise.
    ///
    /// Desktop-wide state again, with the presentation options' answer: derived
    /// from every window, written only when it changes, and handed back on the
    /// way out. Called wherever either input changes — a field set or cleared,
    /// the keyboard moving, a window going — so no exit path can leave the
    /// enable behind. [`keys::SecureInput`] is what keeps the session-wide
    /// count paired, and [`keys::wants_secure_input`] the rule.
    pub(super) fn refresh_secure_input(&mut self) {
        let wanted = self.windows.iter().any(|(_, state)| {
            keys::wants_secure_input(state.focused, self.shared.field_of(state.key))
        });
        Self::apply_secure_input(&mut self.secure_input, wanted);
    }

    /// Makes the call `secure` owes `wanted`, if any.
    ///
    /// A failed enable is not held: the system's count did not move, so a
    /// later disable would cancel somebody else's. The state is put back, the
    /// way [`refresh_pointer_capture`](Self::refresh_pointer_capture) puts its
    /// own back, and the failure is said out loud.
    pub(super) fn apply_secure_input(secure: &mut SecureInput, wanted: bool) {
        let status = match secure.want(wanted) {
            Secure::Nothing => return,
            // SAFETY: takes nothing and returns an `OSStatus`; nothing of ours
            // is read.
            Secure::Enable => unsafe { ffi::EnableSecureEventInput() },
            // SAFETY: as above.
            Secure::Disable => unsafe { ffi::DisableSecureEventInput() },
        };
        if status != 0 {
            crcbl_core::log::warn!(
                "{} returned OSStatus {status}",
                if wanted {
                    "EnableSecureEventInput"
                } else {
                    "DisableSecureEventInput"
                }
            );
            if wanted {
                secure.want(false);
            }
        }
    }
}
