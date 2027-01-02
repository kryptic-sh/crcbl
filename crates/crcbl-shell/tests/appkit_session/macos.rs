//! The session: `run` and the subjects it drives, one module each.

use crcbl_shell::{
    DisplayMode,
    LogicalSize,
    PhysicalSize,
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
    appkit_says,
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
    flip,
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

    // **`accept_drops: true`**, so that the drop path is registered on a
    // real window rather than only on the throwaway view above. There is no
    // way to *deliver* a drop from inside this process — a drag comes from
    // another application's mouse — so what this earns is that nothing
    // about the registration refuses a window that also has a tracking area
    // and a first responder.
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
    let borderless = flip(
        &mut shell,
        window,
        DisplayMode::Borderless { monitor: None },
    );
    println!("crcbl appkit session: borderless at {borderless:?}");
    // Judged against `NSScreen` rather than against the request: borderless
    // here is "a frameless window at screen size", and both halves of that
    // are things AppKit will say out loud.
    let covering = appkit_says("borderless");

    let windowed = flip(&mut shell, window, DisplayMode::Windowed);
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

    // A second window, created hidden, is flipped borderless after the main
    // window's own round trip is fully asserted — so the regression this
    // guards cannot disturb a single one of the assertions above.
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
