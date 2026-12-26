//! Pointer and touch capture, the game-facing input types, and their coordinate helpers.

use super::*;

/// Everything the loop remembers about the pointer between frames.
///
/// Two fields that every sample carried separately and resolved by hand: where
/// the cursor was left, and whether its button is still down. Both are needed
/// *across* frames, because pointer motion and button events arrive separately
/// and a click carries a position only on some backends.
///
/// [`Self::pending`] starts a batch from the remembered position and
/// [`Self::resolve`] folds the batch back in, so the rule below lives in one
/// place rather than five.
#[derive(Clone, Copy, Debug, Default)]
pub struct PointerCapture {
    at: Option<glam::Vec2>,
    held: bool,
}

impl PointerCapture {
    /// A pointer that has never been in the window.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            at: None,
            held: false,
        }
    }

    /// Starts a pump batch from where the last frame left the cursor.
    ///
    /// A batch with no pointer event in it has not moved the cursor, and a menu
    /// whose hover state reset every still frame would flicker.
    #[must_use]
    pub fn pending(self) -> Pending {
        Pending::carrying(self.at)
    }

    /// Folds `pending` in and answers what the UI should be asked this frame.
    ///
    /// **`down` must be false on the frame the button came up**, or
    /// `UiState::interact` latches the capture and fires it in the same call —
    /// and a press that started in the corner of the screen would be credited to
    /// whatever the cursor was over at release, which is the exact bug press
    /// capture exists to prevent.
    ///
    /// **Except when the press also arrived this frame:** a click faster than a
    /// frame is one event pair, and it must latch and fire together or a quick
    /// tap does nothing.
    pub fn resolve(&mut self, pending: &Pending) -> crcbl_ui::PointerInput {
        self.at = pending.pointer;
        if pending.pointer_pressed {
            self.held = true;
        }
        let down = pending.pointer_pressed || (self.held && !pending.pointer_released);
        if pending.pointer_released {
            self.held = false;
        }
        crcbl_ui::PointerInput {
            // A pointer that has never been in the window is nowhere, not at the
            // origin — which is a real pixel, inside the HUD.
            pos: self.at.unwrap_or(glam::Vec2::splat(f32::NEG_INFINITY)),
            down,
            released: pending.pointer_released,
            // An edge, and nothing captures it, so it needs none of the
            // primary button's held state: any press this batch carried.
            secondary_pressed: pending.buttons.iter().any(|&(button, pressed)| {
                pressed && button == crcbl_core::input::PointerButton::Right
            }),
        }
    }

    /// Where the cursor was last seen, if it has ever been in the window.
    #[must_use]
    pub const fn at(self) -> Option<glam::Vec2> {
        self.at
    }
}

/// One frame's worth of pointer, as the *game* sees it.
///
/// The pointer's half of [`HostedGame::key_event`], and it is not a `ShellEvent`
/// for the same reason that one is not: what reaches the game is what the menu
/// and the loop did not claim, in the units a game can bind to.
///
/// **The position is normalised to the surface**, −1 at one edge and +1 at the
/// other, +X right and **+Y up**. Framebuffer pixels are the loop's business: a
/// game handed them would redo the DPI arithmetic the windowing layer already
/// did, once per sample, and get it wrong on the displays nobody develops on. A
/// game still owns the step from the surface to its own world — a camera's half
/// width is not the loop's to know.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointerUpdate {
    /// Where the pointer moved to this frame, or `None` on a frame it did not
    /// move.
    ///
    /// **A pointer that leaves the window reports `None` too**, rather than a
    /// last position or a recentring: leaving is not a command, and a game that
    /// was told "the pointer is now nowhere" has no better answer than the one
    /// it already had. [`crcbl_input::Binding::PointerPosition`] holds the last
    /// position for exactly this reason.
    pub at: Option<glam::Vec2>,
    /// How far the pointer travelled this frame, in **framebuffer pixels**, Y
    /// down — or `None` on a frame it did not move.
    ///
    /// # Pixels, in a struct whose other position is normalised
    ///
    /// [`at`](Self::at) is resolution-independent because a *place* on the
    /// surface is; a *distance the hand moved* is not. Normalising it would
    /// divide X by the width and Y by the height, so the same diagonal flick
    /// would come out at two different angles depending on the window's aspect,
    /// and every consumer would immediately multiply the aspect back in. The
    /// shell reports it in pixels ([`ShellEvent::PointerMotion`]'s `raw_delta`),
    /// [`TouchUpdate::pixels`] hands a contact back in the same space, and a
    /// gesture measured against the window's height is what every DCC
    /// application means by "a drag across the viewport".
    ///
    /// # It is not the difference of `at`, and must not be replaced by one
    ///
    /// See [`Pending::motion`]: an absolute position is clamped at the edge of
    /// the display and carries pointer acceleration, and under
    /// [`PointerMode::Locked`] there is none at all. A frame under a lock
    /// therefore reports `at: None` and a `motion`
    /// — and is delivered, which is why the loop dispatches on this field too.
    pub motion: Option<glam::Vec2>,
    /// The primary button went down this frame, over no menu.
    pub pressed: bool,
    /// …and came up.
    pub released: bool,
}

impl PointerUpdate {
    /// Where this pointer is in **framebuffer pixels**, Y down from the top-left,
    /// or `None` when this update carries no absolute position.
    ///
    /// The conversion is the loop's inverse normalisation, with the same Y flip
    /// as [`TouchUpdate::pixels`].
    /// [`motion`](Self::motion) is unrelated: it measures relative travel in
    /// pixels and can arrive while a locked pointer has no absolute position.
    #[must_use]
    pub fn pixels(&self, extent: (u32, u32)) -> Option<glam::Vec2> {
        self.at.map(|at| surface_pixels(at, extent))
    }
}

/// One contact, as the *game* sees it.
///
/// [`PointerUpdate`]'s counterpart for a finger, in the same normalised surface
/// coordinates and for the same reason: −1 at one edge and +1 at the other, +X
/// right and +Y up.
///
/// # What a consumer may rely on
///
/// * A [`Began`](crcbl_core::input::TouchPhase::Began) arrives before anything
///   else for a [`contact`](Self::contact), and an
///   [`Ended`](crcbl_core::input::TouchPhase::Ended) or
///   [`Cancelled`](crcbl_core::input::TouchPhase::Cancelled) is the last. After
///   that the id may name a different finger, so state keyed on it must go.
/// * Two contacts that are down at the same time never share an id.
/// * **A held contact is cancelled if the window loses focus**, exactly as held
///   keys are released and a held pointer button comes up. No platform sends
///   that one, and without it a finger on a stick keeps holding it after the
///   player has alt-tabbed away.
///
/// And the one it must not: there is **no** guarantee that a contact still down
/// produces an event on every frame. A finger resting on the glass moves
/// nothing, so a game that reads a stick's value only on the frames a contact
/// reports must hold the value between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchUpdate {
    /// Which finger.
    pub contact: crcbl_core::input::ContactId,
    /// What it just did.
    ///
    /// [`Cancelled`](crcbl_core::input::TouchPhase::Cancelled) is not a quiet
    /// [`Ended`](crcbl_core::input::TouchPhase::Ended): the system took the
    /// gesture away rather than the player finishing it, so a tap must not fire
    /// and a drag must go back where it started.
    pub phase: crcbl_core::input::TouchPhase,
    /// Where it is, normalised to the surface.
    ///
    /// Present on every phase, including the two that end a contact — the
    /// platform reports where the finger was when it went, and a control that
    /// needs to know where a drag finished cannot ask afterwards.
    pub at: glam::Vec2,
}

impl TouchUpdate {
    /// Where this contact is in **framebuffer pixels**, Y down from the
    /// top-left.
    ///
    /// The one thing a normalised position cannot do is hit-test a widget: an
    /// on-screen control is laid out in the same pixels the [`DrawList`] it
    /// draws into uses, and a circle in normalised coordinates is an ellipse on
    /// a surface that is not square. So the conversion back lives here, beside
    /// the one that got us here, rather than in each game that grows a control —
    /// two halves of one convention, and
    /// `contacts_and_pointers_survive_the_round_trip_through_the_surface` holds
    /// them together.
    ///
    /// [`DrawList`]: crcbl_ui::draw_list::DrawList
    #[must_use]
    pub fn pixels(&self, extent: (u32, u32)) -> glam::Vec2 {
        surface_pixels(self.at, extent)
    }
}

/// The −1…1 a game binds against back to framebuffer pixels, Y down from the
/// top-left — [`normalised`] undone.
///
/// Shared by [`TouchUpdate::pixels`] and by [`pause`], which hit-tests the
/// *pointer* against a rectangle laid out in the same pixels a
/// [`DrawList`](crcbl_ui::draw_list::DrawList) uses.
pub(super) fn surface_pixels(at: glam::Vec2, extent: (u32, u32)) -> glam::Vec2 {
    let width = extent.0.max(1) as f32;
    let height = extent.1.max(1) as f32;
    glam::Vec2::new(
        (at.x + 1.0) * 0.5 * width,
        // The Y flip `normalised` applied, undone.
        (1.0 - at.y) * 0.5 * height,
    )
}

/// `extent` window pixels in logical pixels at `scale` window pixels per
/// logical pixel, each axis rounded to the nearest whole pixel: the layouts it
/// feeds take whole pixels, and the rounding moves an edge by under one
/// logical pixel. At a scale of one it is `extent` exactly.
pub(super) fn logical_extent(extent: (u32, u32), scale: f32) -> (u32, u32) {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a window's pixel count over a positive scale, well inside both types"
    )]
    let logical = |pixels: u32| (pixels as f32 / scale).round() as u32;
    (logical(extent.0), logical(extent.1))
}

/// Framebuffer pixels to the −1…1 the game binds against, +Y up.
pub(super) fn normalised(point: glam::Vec2, extent: (u32, u32)) -> glam::Vec2 {
    let width = extent.0.max(1) as f32;
    let height = extent.1.max(1) as f32;
    glam::Vec2::new(
        point.x / width * 2.0 - 1.0,
        // Window pixels count down from the top and every game's world counts
        // up, so the flip belongs here rather than in each game's sign that
        // nobody can justify from the call site.
        1.0 - point.y / height * 2.0,
    )
}

impl<S: Shell + ?Sized, G: HostedGame> Loop<S, G> {
    /// Offers one contact to the menu on screen, and reports a button it fired.
    ///
    /// # Why a menu hears fingers at all
    ///
    /// Because the pointer cannot carry them. Only the **primary** contact is
    /// reported as the emulated pointer, so a game whose on-screen control is
    /// held — a thumb on horde's stick — owns that pointer for as long as the
    /// thumb is down, and every other finger raises no pointer event anywhere.
    /// The menu was therefore unreachable at exactly the moment a player most
    /// wants it: pause with one thumb still down and `RESUME` could not be
    /// tapped by the other hand until the first was lifted.
    ///
    /// Contacts are a **second device** driving the same widgets, the way
    /// [`MENU_ACTIVATE_KEY`] is. Nothing here synthesizes a pointer: the
    /// position comes from the contact, no [`PointerCapture`] state is touched,
    /// and a game bound to [`Binding::MouseButton`](crcbl_input::Binding) sees
    /// exactly what it saw before.
    ///
    /// # Which fingers are the menu's
    ///
    /// * **Not the one the pointer already carries** — see
    ///   [`Self::pointer_contact`]. A one-finger tap arrives on both streams,
    ///   and a button that fired on each would fire twice.
    /// * **Only one at a time**, and only one whose landing **latched a
    ///   button**. That is the whole of the rule — a press the menu is not
    ///   holding is never followed, so a finger that came down on the field
    ///   before the panel existed cannot fire what appears under it (the menu
    ///   was not on screen for its `Began`, so nothing latched), and a finger
    ///   resting on the panel's background cannot occupy the slot the other hand
    ///   needs. [`Self::menu_owns_press`] is the same rule for the pointer,
    ///   which needs a flag of its own because its press is a *level* the loop
    ///   re-reads every frame rather than an event that arrives once.
    /// * A contact the system **cancelled** drops the press without firing,
    ///   which is the whole reason [`TouchPhase::Cancelled`] is not
    ///   [`TouchPhase::Ended`].
    ///
    /// [`TouchPhase::Cancelled`]: crcbl_core::input::TouchPhase::Cancelled
    /// [`TouchPhase::Ended`]: crcbl_core::input::TouchPhase::Ended
    pub(super) fn route_contact_to_menu(
        &mut self,
        touch: &TouchContact,
    ) -> Option<crcbl_ui::WidgetId> {
        use crcbl_core::input::TouchPhase;

        if self.pointer_contact == Some(touch.contact) {
            return None;
        }
        match touch.phase {
            TouchPhase::Began => {
                // `press_captured` as well as `menu_contact`: the press already
                // latched may be the pointer's, and a second finger arriving on
                // top of one is not the menu's either. First come, first served,
                // which is the rule every control here follows. A confirm
                // prompt over the panel takes no second finger at all — the
                // panel under it is not the one on top, and the emulated
                // pointer is what answers the prompt.
                if self.confirm.is_showing()
                    || self.menu_contact.is_some()
                    || self.menus.press_captured()
                {
                    return None;
                }
                let fired = self.point_contact(touch.at, true, false);
                // A press latches a button or it lands on nothing. Only the
                // first is a press the menu is holding, and only that one is
                // worth remembering — the rest of this finger's gesture is the
                // game's business.
                if self.menus.press_captured() {
                    self.menu_contact = Some(touch.contact);
                }
                fired
            }
            TouchPhase::Moved => {
                if self.menu_contact != Some(touch.contact) {
                    return None;
                }
                self.point_contact(touch.at, true, false)
            }
            TouchPhase::Ended => {
                if self.menu_contact != Some(touch.contact) {
                    return None;
                }
                self.menu_contact = None;
                self.point_contact(touch.at, false, true)
            }
            TouchPhase::Cancelled => {
                if self.menu_contact != Some(touch.contact) {
                    return None;
                }
                self.menu_contact = None;
                self.menus.cancel_press();
                None
            }
        }
    }

    /// One contact's worth of input against this frame's menu: `at` is in
    /// window pixels, and is mapped into the logical pixels the menu is laid
    /// out in.
    ///
    /// The layout is the menu's own, recomputed per call for the reason
    /// [`MenuSet::point`](crcbl_ui::menu::MenuSet::point) recomputes it: it
    /// depends on the framebuffer's size, and a hit test against last frame's
    /// rectangles misses on the frame a rotation lands.
    fn point_contact(
        &mut self,
        at: glam::Vec2,
        down: bool,
        released: bool,
    ) -> Option<crcbl_ui::WidgetId> {
        self.menus.point(
            self.ui_extent(),
            self.gpu.atlas(),
            crcbl_ui::PointerInput {
                pos: at / self.ui_scale,
                down,
                released,
                // A finger has one way to press.
                secondary_pressed: false,
            },
        )
    }
}
