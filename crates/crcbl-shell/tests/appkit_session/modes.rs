//! Mode flips, resizes and the monitor a borderless window names.

use crcbl_shell::{
    DisplayMode,
    LogicalSize,
    MonitorId,
    PhysicalSize,
    Shell,
    ShellError,
    SizeConstraints,
    WindowDesc,
    WindowId,
    WindowRole,
    session_support,
};

use super::harness::{
    REQUESTED,
    TITLE,
    appkit_says,
    wait_for,
};

/// A resize AppKit performed, delivered as one
/// [`ShellEvent::Resized`](crcbl_shell::ShellEvent::Resized) at the size the
/// window system ended at.
///
/// `-[NSWindow setContentSize:]` is what a user dragging the window's edge
/// produces, minus the modal drag loop that `pump` cannot return from — the
/// same substitution the Win32 suite makes with `SetWindowPos`, and for the
/// same reason: CI has nobody to hold a mouse button.
pub(super) fn resize(shell: &mut Box<dyn Shell>, window: WindowId, scale: f64) {
    /// The content size to ask for, in points. Small enough to fit on the
    /// 1024×768 display both CI runners turned out to have.
    const POINTS: (f64, f64) = (512.0, 384.0);
    session_support::resize_window(TITLE, POINTS.0, POINTS.1).expect("resize_window");

    let expected = PhysicalSize::new(
        (POINTS.0 * scale).round() as u32,
        (POINTS.1 * scale).round() as u32,
    );
    let got = wait_for(shell, "the resize AppKit was asked for", |shell| {
        shell
            .window_state(window)
            .ok()
            .and_then(|state| state.size())
            .filter(|size| *size == expected)
    });
    // And AppKit's own account of the same window, which is what makes this
    // a resize rather than the seam echoing a number back.
    let after = appkit_says("after the resize");
    assert_eq!(
        after.content_points,
        [POINTS.0, POINTS.1],
        "-[NSWindow setContentSize:] took: {after:?}"
    );
    println!("crcbl appkit session: resized to {got:?} backing pixels");
}

/// Asks for a mode and waits until the window system has answered it.
fn flip(shell: &mut Box<dyn Shell>, window: WindowId, mode: DisplayMode) -> PhysicalSize {
    shell.set_mode(window, mode).expect("set_mode");
    let what = if matches!(mode, DisplayMode::Windowed) {
        "windowed"
    } else {
        "borderless"
    };
    wait_for(shell, what, |shell| {
        let state = shell.window_state(window).ok()?;
        // Both halves: the request has to be *honoured*, and there has to be
        // a size to render at afterwards. A mode that reported success with
        // no extent behind it would pass on the first check alone.
        state
            .mode_request_honoured()
            .then(|| state.size())
            .flatten()
    })
}

/// A window hidden at creation must stay hidden across a mode change.
///
/// `apply_mode` used to order the window front unconditionally in the
/// borderless arm — `makeKeyAndOrderFront:` behind no `isVisible` check —
/// so `set_mode(Borderless)` popped a hidden window on screen and took key
/// focus with it, and `window_state().visible` reported true for a window
/// nobody showed. Creation guards its own show behind `desc.visible` and
/// the Win32 sibling carries `WS_VISIBLE` across its style change; this
/// step pins the same guarantee on AppKit, which reads `isVisible` for the
/// truth.
///
/// A second window, deliberately: the main window is visible and key for
/// the whole session, so only a separate one can carry hidden state. Its
/// title is distinct, because [`session_support::window_facts`] finds
/// windows by title.
///
/// Visibility is judged through the seam (`window_state().visible`), and
/// the keyboard through AppKit's own `isKeyWindow` readback — the half
/// [`session_support::window_facts`] answers without any activation.
pub(super) fn hidden_window_stays_hidden(shell: &mut Box<dyn Shell>) {
    const HIDDEN_TITLE: &str = "crcbl appkit session — hidden mode flip";
    let hidden = shell
        .create_window(&WindowDesc {
            title: HIDDEN_TITLE,
            app_id: "sh.kryptic.crcbl.appkit-session",
            size: REQUESTED,
            constraints: SizeConstraints::min(LogicalSize::new(320.0, 180.0)),
            mode: DisplayMode::Windowed,
            resizable: true,
            visible: false,
            accept_drops: false,
            role: WindowRole::Toplevel,
            transparent: false,
        })
        .expect("create_window");

    // Creation must not show it.
    assert!(
        !shell.window_state(hidden).expect("state").visible,
        "a window created visible: false is not on screen"
    );

    // The flip, and a pump until the window system has honoured it.
    let _ = flip(shell, hidden, DisplayMode::Borderless { monitor: None });
    assert!(
        !shell.window_state(hidden).expect("state").visible,
        "set_mode(Borderless) must not show a hidden window: apply_mode used to order it \
         front unconditionally, so window_state().visible reported true for a window nobody \
         showed"
    );
    let facts = session_support::window_facts(HIDDEN_TITLE)
        .expect("the hidden window is still this process's to read");
    assert!(
        !facts.is_key,
        "a hidden window takes no key focus across a mode change: {facts:?}"
    );

    shell.destroy_window(hidden).expect("destroy_window");
    println!("crcbl appkit session: a window hidden at creation stayed hidden across a mode flip");
}

/// A window **born** borderless has no saved placement to restore, so the
/// way back has to build one rather than inherit it.
///
/// Every other window here is created windowed and flipped, which left two
/// paths unrun. `create_native_window`'s borderless arm places a new window
/// at the target screen's own frame rather than at a centred windowed
/// rectangle, and `apply_mode`'s `saved.is_none()` branch builds the titled
/// mask and the requested size that a window which was never windowed needs
/// in order to leave borderless at all. Without that branch the mask would
/// stay borderless while the effective mode read `Windowed`, which is the
/// seam reporting a mode the window is not in.
///
/// Hidden, like [`hidden_window_stays_hidden`]'s window: what this asserts is
/// placement and style, not presentation, so there is nothing to show — and
/// no test in this tree gets to open a window on the user's display.
pub(super) fn a_window_born_borderless_round_trips(shell: &mut Box<dyn Shell>) {
    const BORN_TITLE: &str = "crcbl appkit session — born borderless";

    let born = shell
        .create_window(&WindowDesc {
            title: BORN_TITLE,
            app_id: "sh.kryptic.crcbl.appkit-session",
            size: REQUESTED,
            constraints: SizeConstraints::min(LogicalSize::new(320.0, 180.0)),
            mode: DisplayMode::Borderless { monitor: None },
            resizable: true,
            visible: false,
            accept_drops: false,
            role: WindowRole::Toplevel,
            transparent: false,
        })
        .expect("create_window");

    assert!(
        !shell.window_state(born).expect("state").visible,
        "a window created visible: false is not on screen, whichever style it is born in"
    );

    // The seam's rule holds for this arm too: there is no extent until the
    // window system has configured the window.
    let covering = wait_for(
        shell,
        "the born-borderless window's first Resized",
        |shell| shell.window_state(born).ok().and_then(|state| state.size()),
    );
    assert!(
        covering.width > 0 && covering.height > 0,
        "a configured window has an extent a swapchain could be built at: {covering:?}"
    );

    // **The creation arm, judged against `NSScreen`.** Borderless here means
    // a frameless window at the target screen's size, and a window with no
    // title bar has its frame and its content rectangle be the same
    // rectangle — so a window created with `initWithContentRect:` at the
    // screen's frame covers that screen exactly, and not the windowed
    // request.
    let born_facts = session_support::window_facts(BORN_TITLE)
        .expect("the born-borderless window is this process's to read");
    let screen = born_facts
        .screen_frame
        .expect("a window created against a screen is on one");
    assert!(
        !born_facts.titled,
        "a window created borderless has no title bar; the style mask is {:#x}",
        born_facts.style_mask
    );
    assert_eq!(
        born_facts.frame, screen,
        "a window created borderless covers the screen it was created against, exactly — \
         not the centred windowed rectangle. frame {:?}, screen {screen:?}",
        born_facts.frame
    );

    // **The way back with nothing saved.** This is `apply_mode`'s
    // `saved.is_none()` branch: it must build a titled mask and the size the
    // window asked for, because this window has never had either.
    let windowed = flip(shell, born, DisplayMode::Windowed);
    let restored = session_support::window_facts(BORN_TITLE)
        .expect("the born-borderless window is this process's to read");
    assert!(
        restored.titled,
        "leaving borderless builds a titled mask; the style mask is {:#x}",
        restored.style_mask
    );
    assert_eq!(
        restored.content_points,
        [REQUESTED.width, REQUESTED.height],
        "the way back uses the size the window asked for, which it has never had: frame {:?}",
        restored.frame
    );
    assert!(
        windowed.width < covering.width && windowed.height < covering.height,
        "the restored window is smaller than the screen it was covering: {windowed:?} \
         against {covering:?}"
    );

    // And borderless again, so the pair is a round trip rather than a
    // one-way change that leaves nothing reading the window's second state.
    let _ = flip(shell, born, DisplayMode::Borderless { monitor: None });
    assert!(
        !shell.window_state(born).expect("state").visible,
        "neither flip may show a window created hidden"
    );
    let again = session_support::window_facts(BORN_TITLE)
        .expect("the born-borderless window is this process's to read");
    assert!(
        !again.titled,
        "the second borderless flip drops the title bar again; the style mask is {:#x}",
        again.style_mask
    );
    assert_eq!(
        again.frame, screen,
        "and covers the screen again: frame {:?}, screen {screen:?}",
        again.frame
    );

    shell.destroy_window(born).expect("destroy_window");
    println!(
        "crcbl appkit session: a window born borderless covered its screen, restored the \
         requested placement and went back"
    );
}

/// **The monitor a borderless window names is resolved, and one that is not
/// attached is refused rather than falling back to the primary.**
///
/// Every borderless window this session made before now named no monitor, so
/// `create_window`'s `Some(id)` arm — the lookup, and the refusal beside it —
/// had never run.
///
/// **The refusal is what makes the lookup observable on a machine with one
/// display.** With a single screen attached, "the window covers monitor 0"
/// and "the window covers the primary" are the same rectangle, so a backend
/// that ignored the id entirely would satisfy the placement assertion below;
/// it could not, however, refuse an id no screen has — which is the first
/// half, and the half a second display would not be needed to catch. The
/// placement assertion is the shape a two-display machine discriminates on.
///
/// Hidden, like its siblings: placement and style are the subject, so there
/// is nothing to show.
pub(super) fn a_borderless_window_names_its_monitor(shell: &mut Box<dyn Shell>) {
    const NAMED_TITLE: &str = "crcbl appkit session — borderless on a monitor";

    assert!(
        !shell.monitors().is_empty(),
        "a Mac with a window server has at least one screen to be borderless on"
    );
    let target = shell.monitors()[0].id;

    // **An id no screen has.** `u32::MAX` rather than a plausible next id, so
    // this cannot start passing because a display was plugged in.
    let absent = MonitorId(u32::MAX);
    let refused = shell.create_window(&WindowDesc {
        title: NAMED_TITLE,
        app_id: "sh.kryptic.crcbl.appkit-session",
        size: REQUESTED,
        constraints: SizeConstraints::min(LogicalSize::new(320.0, 180.0)),
        mode: DisplayMode::Borderless {
            monitor: Some(absent),
        },
        resizable: true,
        visible: false,
        accept_drops: false,
        role: WindowRole::Toplevel,
        transparent: false,
    });
    assert!(
        matches!(refused, Err(ShellError::NoSuchMonitor(id)) if id == absent.0),
        "a borderless request naming a display that is gone must fail rather than quietly \
         land on the primary: {refused:?}"
    );

    let named = shell
        .create_window(&WindowDesc {
            title: NAMED_TITLE,
            app_id: "sh.kryptic.crcbl.appkit-session",
            size: REQUESTED,
            constraints: SizeConstraints::min(LogicalSize::new(320.0, 180.0)),
            mode: DisplayMode::Borderless {
                monitor: Some(target),
            },
            resizable: true,
            visible: false,
            accept_drops: false,
            role: WindowRole::Toplevel,
            transparent: false,
        })
        .expect("create_window on an attached monitor");
    assert!(
        !shell.window_state(named).expect("state").visible,
        "a window created visible: false is not on screen, whichever monitor it names"
    );
    let _covering = wait_for(shell, "the named-monitor window's first Resized", |shell| {
        shell
            .window_state(named)
            .ok()
            .and_then(|state| state.size())
    });

    let facts = session_support::window_facts(NAMED_TITLE)
        .expect("the named-monitor window is this process's to read");
    assert!(
        !facts.titled,
        "a window created borderless has no title bar; the style mask is {:#x}",
        facts.style_mask
    );
    let screen = facts
        .screen_frame
        .expect("a window created against a screen is on one");
    assert_eq!(
        facts.frame, screen,
        "a borderless window covers the monitor it named, exactly: frame {:?}, screen \
         {screen:?}",
        facts.frame
    );
    assert_eq!(
        shell.window_state(named).expect("state").requested_mode,
        DisplayMode::Borderless {
            monitor: Some(target),
        },
        "the seam echoes the monitor the caller named"
    );

    shell.destroy_window(named).expect("destroy_window");
    println!(
        "crcbl appkit session: a borderless window named its monitor, and a monitor that is \
         not attached was refused"
    );
}

/// Flips the shared window borderless and back, and judges both against
/// AppKit's account of it. `facts` is the window before either flip.
pub(super) fn borderless_round_trip(
    shell: &mut Box<dyn Shell>,
    window: WindowId,
    facts: &session_support::WindowFacts,
) {
    // **The whole placement before the flip**, so the way back can be judged
    // on more than its style mask. Position is invisible to the seam —
    // `WindowState` carries an extent and no origin — so AppKit is the only
    // party that can say whether a restore put the window back where it was.
    // `win32/window.rs` restores a whole `WINDOWPLACEMENT` for exactly this
    // reason and the Win32 suite asserts it for exactly this reason.
    let before_borderless = appkit_says("before going borderless").frame;

    // **Both flips run before either is judged**, and that is not a
    // loosening — every assertion below is made about the same snapshot it
    // was made about before, `WindowFacts` being owned data. It is a round
    // trip: the borderless origin is a known open defect, so asserting it
    // here would panic before the *restore* ever ran and throw away half the
    // evidence of a run that costs ten minutes. Both halves are gathered,
    // then both are checked.
    let borderless = flip(shell, window, DisplayMode::Borderless { monitor: None });
    println!("crcbl appkit session: borderless at {borderless:?}");
    // Judged against `NSScreen` rather than against the request: borderless
    // here is "a frameless window at screen size", and both halves of that
    // are things AppKit will say out loud.
    let covering = appkit_says("borderless");

    let windowed = flip(shell, window, DisplayMode::Windowed);
    println!("crcbl appkit session: windowed again at {windowed:?}");
    let restored = appkit_says("windowed again");
    println!(
        "crcbl appkit session: the mode round trip — before {before_borderless:?}, \
         borderless {:?}, restored {:?}; first responder {} -> {} -> {}",
        covering.frame,
        restored.frame,
        facts.first_responder,
        covering.first_responder,
        restored.first_responder
    );

    assert!(
        !covering.titled,
        "a borderless window has no title bar; the style mask is {:#x}",
        covering.style_mask
    );
    // **The keyboard survives the flip**, asserted here and not only after
    // the round trip. `setStyleMask:` takes the first responder off the
    // content view, so a mode change used to leave the window swallowing
    // every keystroke — and a game goes borderless and *stays* there, so a
    // responder that came back only on the way out would be a game that is
    // deaf for exactly as long as anybody is playing it. An end-to-end check
    // would have passed that.
    assert_eq!(
        covering.first_responder, "CrcblView",
        "a borderless window still routes key events to the view: `sendEvent:` delivers to \
         the first responder, so the window being its own is every keystroke going nowhere. \
         {covering:?}"
    );
    let screen = covering
        .screen_frame
        .expect("a visible window is on a screen");
    // **The origin is the half of this the seam cannot see, and the half that
    // was wrong.** The first run to reach here reported the size exactly
    // right and the origin at (192, 160) — the window's *creation* origin,
    // `geometry::centred` of the requested size on the visible frame — which
    // is a screen-sized window hanging off two edges of the display. Every
    // earlier run printed `PhysicalSize { 1024, 768 }` and was happy, because
    // that is all `WindowState` carries. Only asking AppKit for the frame
    // shows it, which is the entire argument for this readback layer: **this
    // is the first defect it caught, and it is the kind only it can catch.**
    //
    // **Two candidate mechanisms are ruled out by evidence and neither
    // should be tried again.**
    //
    // * `constrainFrameRect:toScreen:`. `CrcblWindow` overrides it, the host
    //   test asserting the override is installed passes on the runner, and
    //   the window still comes out at (192, 160). Its default moves a window
    //   *down* to clear the menu bar, which was never this failure's shape.
    // * A corrupted `NSRect` argument. The backend's own trail reported
    //   `setFrame:display: from [192,256,512,416] asked [0,0,1024,768]
    //   landed [0,0,1024,768]` — the rectangle arrived intact and was
    //   applied, so the HFA-in-`v0`–`v3` theory is dead too.
    //
    // * **The pump**, a delegate callback, and macOS state restoration. The
    //   frame is wrong before the first pump, and `setRestorable:NO` took
    //   without changing the outcome.
    //
    // **It was `setPresentationOptions:`**, which returns every window of the
    // application to its *creation* frame — which is why the origin the
    // window reverted to was exactly `centred([0, 63, 1024, 674], 640x480)`,
    // the creation rectangle, on both axes. `apply_mode` now applies the
    // presentation options before the mask and the frame; `appkit::window`'s
    // module docs carry the measurement and the rule.
    assert_eq!(
        covering.frame, screen,
        "borderless covers the screen AppKit says it is on, exactly.\n\
         The window was at {before_borderless:?} before the flip, and everything AppKit says \
         about it while borderless is {covering:?}.\n\
         The mechanism was `setPresentationOptions:`, which returns every window of the \
         application to its **creation** frame — so `apply_mode` now applies the \
         presentation options before the style mask and the frame, and the frame is the \
         last geometry it sets. A failure here means that ordering has been undone or \
         something new below the arm repositions the window; the `apply_mode:` readings in \
         this test's stderr say which statement, because each of them prints the frame \
         after one step."
    );
    assert_eq!(
        borderless,
        PhysicalSize::new(
            (screen[2] * covering.backing_scale).round() as u32,
            (screen[3] * covering.backing_scale).round() as u32,
        ),
        "and the extent the seam reports is that screen in backing pixels, at a scale of \
         {}",
        covering.backing_scale
    );

    assert!(
        restored.titled,
        "a windowed window has its title bar back; the style mask is {:#x}",
        restored.style_mask
    );
    // And the whole rectangle, not just the mask. The backend saves the frame
    // before it goes borderless and puts it back, so a window that was
    // somewhere before a mode round trip is in the same place after one —
    // which is what a player alt-tabbing out of fullscreen expects and what
    // nothing below AppKit could report.
    //
    // **This half was corrupted too and nobody could see it**, because the
    // borderless assertion above fired first for eight rounds. The restore
    // leg came back at `[192,160,640,512]` — the creation frame, moved *and*
    // resized — from the same `setPresentationOptions:` mechanism as the way
    // in. One bug, both directions, and this is the assertion that pins the
    // direction that had none.
    assert_eq!(
        restored.frame, before_borderless,
        "the way back restores the whole placement, origin included, and not merely the size"
    );
    // And the keyboard again, because the way back changes the style mask
    // too and therefore takes the responder a second time.
    assert_eq!(
        restored.first_responder, "CrcblView",
        "and the view still has the keyboard after a full mode round trip: {restored:?}"
    );
}
