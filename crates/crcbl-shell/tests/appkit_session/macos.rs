//! The session: `run` and the subjects it drives, one module each.

use crcbl_shell::{
    DisplayMode,
    LogicalSize,
    Shell,
    ShellBackend,
    SizeConstraints,
    WindowDesc,
    WindowRole,
    open_backend,
    session_support,
};

use clipboard::{
    clipboard,
    clipboard_peer,
};
use harness::{
    REQUESTED,
    TITLE,
    appkit_agrees,
    injection_skipped,
    install_logger,
    take_activation,
    wait_for,
};
use input::{
    injected_input,
    input,
    text_input,
    warp_round_trip,
};
use modes::{
    a_borderless_window_names_its_monitor,
    a_window_born_borderless_round_trips,
    borderless_round_trip,
    hidden_window_stays_hidden,
    resize,
};
use panels::panels;
use popups::popups;
use waker::waker;

mod clipboard;
mod frontmost;
mod harness;
mod input;
mod modes;
mod panels;
mod popups;
mod quartz;
mod waker;

pub fn run() {
    install_logger();
    println!("crcbl appkit session: opening the AppKit backend on the main thread");

    let mut shell = match open_backend(ShellBackend::AppKit) {
        Ok(shell) => shell,
        Err(error) => panic!(
            "crcbl appkit session: the AppKit backend would not open: {error}\n\
             If this is the first run, the finding is that a GitHub macOS \
             runner does not give a process a WindowServer session."
        ),
    };
    checks_before_the_first_window(shell.as_ref());

    // **`accept_drops: true`**, so that the drop path is registered on a
    // real window rather than only on the throwaway view of
    // `checks_before_the_first_window`. There is no way to *deliver* a drop
    // from inside this process — a drag comes from another application's
    // mouse — so what this earns is that nothing about the registration refuses
    // a window that also has a tracking area and a first responder.
    let window = shell
        .create_window(&WindowDesc {
            title: TITLE,
            app_id: "sh.kryptic.crcbl.appkit-session",
            size: REQUESTED,
            constraints: SizeConstraints::min(LogicalSize::new(320.0, 180.0)),
            mode: DisplayMode::Windowed,
            resizable: true,
            visible: true,
            accept_drops: true,
            role: WindowRole::Toplevel,
            transparent: false,
        })
        .expect("create_window");

    // The seam's hard ordering constraint: no size until the window system
    // has configured the window, whatever the platform knew at create time.
    assert_eq!(
        shell.window_state(window).expect("state").size(),
        None,
        "a window has no size until the window system says so"
    );

    let size = wait_for(&mut shell, "the first Resized", |shell| {
        shell
            .window_state(window)
            .ok()
            .and_then(|state| state.size())
    });
    println!("crcbl appkit session: configured at {size:?}");
    assert!(
        size.width > 0 && size.height > 0,
        "a configured window has an extent a swapchain could be built at: {size:?}"
    );

    // The surface handle exists as soon as the window does, and a mode
    // change is the only thing that invalidates it.
    shell.surface_target(window).expect("surface_target");

    // **The one precondition this harness arranges for itself**, before
    // anything reads the window: see [`frontmost`] for why it is here and
    // not in the backend. Its answer decides only whether input may be
    // injected — nothing below it is gated on the keyboard.
    let activation = take_activation(&mut shell);

    let facts = appkit_agrees(size);
    input(&mut shell, window, size);
    text_input(&mut shell, window);
    match &activation {
        Ok(active) => {
            println!(
                "crcbl appkit session: this process is frontmost and its window has the \
                 keyboard, so input can be injected: {active:?}"
            );
            warp_round_trip(&mut shell, window, size);
            injected_input(&mut shell, window, size);
        }
        Err(refused) => injection_skipped(refused),
    }
    clipboard(&mut shell, window);
    clipboard_peer(&mut shell, window);
    waker(&mut shell);
    resize(&mut shell, window, facts.backing_scale);

    borderless_round_trip(&mut shell, window, &facts);

    // A second window, created hidden, is flipped borderless after the main
    // window's own round trip is fully asserted — so the regression this
    // guards cannot disturb a single one of that round trip's assertions.
    hidden_window_stays_hidden(&mut shell);

    // And a third, born borderless rather than flipped into it: the creation
    // arm and the "nothing saved" way back were the two paths no window here
    // had ever taken.
    a_window_born_borderless_round_trips(&mut shell);

    // And a fourth, which names the monitor it wants: the `Some(id)` arm of
    // the creation lookup, and the refusal that stands beside it.
    a_borderless_window_names_its_monitor(&mut shell);

    // And the two panels lyr and pikr are: a bar and a launcher.
    panels(&mut shell);

    // And the popups a bar opens: placed against their parent, and gone
    // before it.
    popups(&mut shell);

    shell.destroy_window(window).expect("destroy_window");
    assert!(
        shell.window_state(window).is_err(),
        "a destroyed window is a stale handle"
    );
    println!("crcbl appkit session: a window opened, changed mode twice and closed");
}

/// What is asserted of the open shell before any window exists: its backend,
/// its screens and the AppKit objects the host tests cannot create.
fn checks_before_the_first_window(shell: &dyn Shell) {
    assert_eq!(shell.backend(), ShellBackend::AppKit);
    println!(
        "crcbl appkit session: opened, caps {:?}, {} monitor(s)",
        shell.caps(),
        shell.monitors().len()
    );
    assert!(
        !shell.monitors().is_empty(),
        "a session with a window server has at least one screen"
    );

    // The checks that need AppKit *objects* rather than only the
    // Objective-C runtime, run now that `NSApplication` is up and this is
    // the main thread. Each of them was, or would have been, a `#[test]`
    // that passes on a developer's host and fails on the runner — see
    // `crcbl_shell::session_support`, which states the rule.
    for (name, outcome) in [
        (
            "every cursor shape",
            session_support::every_cursor_shape_exists(),
        ),
        (
            "the dragged-type registration",
            session_support::dragged_types_register_on_a_view(),
        ),
        (
            "the general pasteboard",
            session_support::pasteboard_round_trip(),
        ),
    ] {
        match outcome {
            Ok(()) => println!("crcbl appkit session: {name} answered"),
            Err(detail) => panic!("crcbl appkit session: {name} — {detail}"),
        }
    }
}
