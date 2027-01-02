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
pub(super) fn flip(
    shell: &mut Box<dyn Shell>,
    window: WindowId,
    mode: DisplayMode,
) -> PhysicalSize {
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
