use super::shim::{
    STATE_ALT,
    STATE_ALT_GRAPH,
    STATE_CTRL,
    STATE_EDGE,
    STATE_REPEAT,
    STATE_SHIFT,
    STATE_SUPER,
};
use super::*;
use crcbl_core::input::{
    ButtonState,
    ContactId,
    Modifiers,
    PointerButton,
    TouchPhase,
};

/// **The shim packs the state word with the engine's bits**: every
/// `STATE_` constant `web/engine/shell.js` exports is the one this module
/// reads, bit for bit, and it exports no other. The two files are the two
/// halves of one ABI and nothing else holds them together.
#[test]
fn the_shims_state_bits_are_the_engines() {
    let js = include_str!("../../../../web/engine/shell.js");
    let engine = [
        ("STATE_CTRL", STATE_CTRL),
        ("STATE_SHIFT", STATE_SHIFT),
        ("STATE_ALT", STATE_ALT),
        ("STATE_SUPER", STATE_SUPER),
        ("STATE_EDGE", STATE_EDGE),
        ("STATE_REPEAT", STATE_REPEAT),
        ("STATE_ALT_GRAPH", STATE_ALT_GRAPH),
    ];
    for (name, value) in engine {
        let line = format!("export const {name} = 1 << {};", value.trailing_zeros());
        assert!(
            js.contains(&line),
            "shell.js does not export `{line}`, which the engine reads"
        );
    }
    assert_eq!(
        js.matches("export const STATE_").count(),
        engine.len(),
        "shell.js exports a STATE_ bit the engine does not read"
    );
}

/// A shell with the one window the backend allows, ready for the shim.
fn shell_with_window(canvas: u32) -> (WebShell, WindowId) {
    let mut shell = WebShell::new(canvas);
    let window = shell
        .create_window(&WindowDesc::default())
        .expect("the first window");
    (shell, window)
}

fn drain(shell: &mut WebShell) -> Vec<ShellEvent> {
    let mut events = Vec::new();
    shell.pump(&mut |event| events.push(event));
    events
}

/// Where each event says the pointer is — motion, button and wheel alike.
///
/// One reader for all three because the lock's rule is one rule: under it
/// none of them has a position, and a test that only looked at motion would
/// pass on a backend that still reported the frozen point on every click.
fn positions(events: &[ShellEvent]) -> Vec<Option<PhysicalPoint>> {
    events
        .iter()
        .map(|event| match event {
            ShellEvent::PointerMotion { abs, .. } => *abs,
            ShellEvent::Button { position, .. } | ShellEvent::Wheel { position, .. } => *position,
            other => panic!("not a pointer event: {other:?}"),
        })
        .collect()
}

/// The relative motion of every [`PointerMotion`](ShellEvent::PointerMotion),
/// and nothing else — the other two carry none.
fn raw_deltas(events: &[ShellEvent]) -> Vec<Option<(f64, f64)>> {
    events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::PointerMotion { raw_delta, .. } => Some(*raw_delta),
            _ => None,
        })
        .collect()
}

/// A frame is answered once, at the next pump, and not for a canvas whose
/// window was destroyed first.
#[test]
fn a_requested_frame_comes_at_the_next_pump() {
    let (mut shell, window) = shell_with_window(13);
    assert!(!shell.caps().contains(ShellCaps::FRAME_CALLBACK));
    shell.request_frame(window).expect("a frame");
    shell.request_frame(window).expect("the same frame");
    assert_eq!(drain(&mut shell), [ShellEvent::FrameReady { window }]);
    assert_eq!(drain(&mut shell), [], "nothing asked again");

    shell.request_frame(window).expect("a frame");
    shell.destroy_window(window).expect("destroy");
    assert!(
        !drain(&mut shell).contains(&ShellEvent::FrameReady { window }),
        "the request went with the window"
    );
    assert!(matches!(
        shell.request_frame(window),
        Err(ShellError::InvalidWindow { .. })
    ));
}

#[test]
fn a_window_has_no_size_until_the_shim_reports_one() {
    let (shell, window) = shell_with_window(7);
    assert_eq!(shell.backend(), ShellBackend::Web);
    let state = shell.window_state(window).expect("valid window");
    assert!(!state.is_configured());
    assert_eq!(state.size(), None);
}

/// The test whose absence let the entry points stay wired to nothing: a
/// browser resize must reach `pump` and configure the window.
#[test]
fn a_shim_resize_reaches_pump_and_configures_the_window() {
    let (mut shell, window) = shell_with_window(3);
    // SAFETY: the shim ABI; nothing is dereferenced by this entry point.
    unsafe { shim::__crcbl_web_resize(3, 1920, 1080, 2.0) };

    let events = drain(&mut shell);
    assert_eq!(
        events,
        vec![ShellEvent::Resized {
            window,
            size: PhysicalSize::new(1920, 1080),
            scale_factor: 2.0,
        }]
    );
    let state = shell.window_state(window).expect("valid window");
    assert_eq!(state.size(), Some(PhysicalSize::new(1920, 1080)));
    assert_eq!(state.scale_factor(), Some(2.0));
    // The virtual monitor follows the canvas.
    assert_eq!(
        shell.monitors()[0].bounds,
        PhysicalRect::new(0, 0, 1920, 1080)
    );
}

/// The trait's default, which this backend keeps: a canvas is resized by
/// the page, with no commit for a frame to ride, so there is no hook. A
/// stale handle is still refused.
#[test]
fn the_default_present_hook_is_none_for_a_live_window_only() {
    let (mut shell, window) = shell_with_window(0);
    assert!(matches!(shell.present_hook(window), Ok(None)));
    shell.destroy_window(window).expect("destroy");
    assert!(matches!(
        shell.present_hook(window),
        Err(ShellError::InvalidWindow { .. })
    ));
}

#[test]
fn shim_events_before_a_window_exists_are_dropped_not_accumulated() {
    let mut shell = WebShell::new(0);
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_resize(0, 800, 600, 1.0) };
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_close(0) };
    assert_eq!(drain(&mut shell), Vec::new());

    let window = shell
        .create_window(&WindowDesc::default())
        .expect("the first window");
    // And a resize for a canvas this shell does not own goes nowhere.
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_resize(9, 800, 600, 1.0) };
    assert_eq!(drain(&mut shell), Vec::new());
    assert_eq!(shell.window_state(window).expect("state").size(), None);
}

/// A key event delivered exactly the way the JS shim delivers one.
///
/// The other key tests build `&str`s in Rust and hand out their pointers,
/// which no browser can do: JS has no address inside wasm memory except one
/// an export gave it. This drives the real path — read the scratch address
/// and its capacity, copy both strings in, pass the two `(ptr, len)` pairs
/// — and it is the test whose absence let `__crcbl_web_key` be specified
/// without being callable (P5.8).
#[test]
fn the_key_scratch_is_how_a_browser_gets_a_string_into_wasm() {
    let (mut shell, window) = shell_with_window(2);

    let code = "KeyA";
    let key = "a";
    let capacity = shim::__crcbl_web_key_scratch_capacity() as usize;
    assert!(capacity >= code.len() + key.len());
    let base = shim::__crcbl_web_key_scratch_ptr();
    assert!(!base.is_null());
    // The address must not move between calls, or a shim that reads it once
    // — as the sample shim does — writes into freed memory forever after.
    assert_eq!(base, shim::__crcbl_web_key_scratch_ptr());

    // What `new Uint8Array(memory.buffer, base, n).set(bytes)` does.
    // SAFETY: `base` is the start of a `KEY_SCRATCH_CAPACITY`-byte buffer
    // in thread-local storage that lives for the whole thread, and the two
    // strings were just checked to fit in it. Nothing else aliases it: the
    // buffer is only ever reached through this pointer.
    unsafe {
        core::ptr::copy_nonoverlapping(code.as_ptr(), base, code.len());
        core::ptr::copy_nonoverlapping(key.as_ptr(), base.add(code.len()), key.len());
    }

    // SAFETY: both pointers name initialised bytes inside that buffer, and
    // nothing writes to it for the duration of the call — the shim's half
    // of the contract on `borrow_str`.
    unsafe {
        shim::__crcbl_web_key(
            2,
            base,
            code.len() as u32,
            base.add(code.len()),
            key.len() as u32,
            1234.5,
            STATE_EDGE | STATE_SHIFT,
        );
    }

    let events = drain(&mut shell);
    // The key edge *and* the character it committed, in that order — the
    // pair the X11 and Wayland backends push and the pair a text field
    // needs. This is the only test that gets both out of the buffer a
    // browser actually writes into.
    let [
        ShellEvent::Key {
            window: got_window,
            key_code,
            keysym,
            state,
            repeat,
            modifiers,
            ..
        },
        ShellEvent::TextCommit {
            window: text_window,
            text,
            ..
        },
    ] = events.as_slice()
    else {
        panic!("expected a key event and the text it committed, got {events:?}");
    };
    assert_eq!(*got_window, window);
    assert_eq!(*key_code, KeyCode::from_name("KeyA"));
    assert_eq!(*keysym, Keysym::from_char('a'));
    assert_eq!(*state, ButtonState::Pressed);
    assert!(!*repeat);
    assert_eq!(*modifiers, Modifiers::SHIFT);
    assert_eq!(*text_window, window);
    assert_eq!(text, "a");
}

/// **The rules `__crcbl_web_key` applies to a commit**, each shown by the
/// event it does or does not produce.
///
/// Driven through the entry point rather than through [`text_of`], because
/// the three conditions that matter — the edge, the modifiers, the repeat
/// — are the entry point's and not the helper's, and a test of the helper
/// alone would pass over a backend that emitted a commit on every `keyup`.
#[test]
fn a_press_commits_the_character_it_produced_and_a_shortcut_commits_none() {
    let (mut shell, window) = shell_with_window(0);

    /// Every commit `state` produces for `key`, as text.
    fn typed(shell: &mut WebShell, key: &str, state: u32) -> Vec<String> {
        let code = b"KeyA";
        // SAFETY: both slices outlive the call and are valid UTF-8.
        unsafe {
            shim::__crcbl_web_key(
                0,
                code.as_ptr(),
                code.len() as u32,
                key.as_ptr(),
                key.len() as u32,
                1.0,
                state,
            );
        }
        drain(shell)
            .into_iter()
            .filter_map(|event| match event {
                ShellEvent::TextCommit { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    assert_eq!(typed(&mut shell, "a", STATE_EDGE), vec!["a".to_string()]);
    assert_eq!(
        typed(&mut shell, "A", STATE_EDGE | STATE_SHIFT),
        vec!["A".to_string()],
        "the browser composed the layout already; Shift is not a shortcut"
    );
    assert_eq!(
        typed(&mut shell, "é", STATE_EDGE | STATE_ALT),
        vec!["é".to_string()],
        "Alt alone is the third level of a European layout, not a shortcut"
    );
    assert_eq!(
        typed(&mut shell, "a", STATE_EDGE | STATE_REPEAT),
        vec!["a".to_string()],
        "a held key types over and over, which is what the console's own \
         toggle swallows repeats for"
    );

    assert!(
        typed(&mut shell, "a", 0).is_empty(),
        "a release commits nothing on any backend"
    );
    assert!(
        typed(&mut shell, "a", STATE_EDGE | STATE_CTRL).is_empty(),
        "Ctrl+A selects all; it does not type an a"
    );
    assert!(
        typed(&mut shell, "a", STATE_EDGE | STATE_SUPER).is_empty(),
        "and neither does Meta+A"
    );
    assert_eq!(
        typed(
            &mut shell,
            "@",
            STATE_EDGE | STATE_CTRL | STATE_ALT | STATE_ALT_GRAPH
        ),
        vec!["@".to_string()],
        "AltGr+Q on a German layout arrives as Ctrl+Alt with AltGraph, and types"
    );
    assert!(
        typed(&mut shell, "q", STATE_EDGE | STATE_CTRL | STATE_ALT).is_empty(),
        "Ctrl+Alt without AltGraph is a shortcut on a layout that has no AltGr"
    );
    assert!(
        typed(&mut shell, "Enter", STATE_EDGE).is_empty(),
        "a key that produced a name rather than a character produced no text"
    );
    assert!(
        typed(&mut shell, "\u{1b}", STATE_EDGE).is_empty(),
        "and a lone control character is not text either"
    );

    // The events themselves were drained above; the window is still the one
    // they were queued for, which is what makes the counts above about this
    // canvas rather than about a shell that had stopped queueing anything.
    assert!(shell.window_state(window).is_ok());
}

#[test]
fn focus_and_close_come_from_the_shim_rather_than_being_assumed() {
    let (mut shell, window) = shell_with_window(0);
    assert!(
        !shell.window_state(window).expect("state").focused,
        "a fresh canvas is not focused until the browser says so"
    );
    assert!(matches!(
        shell.reply_close_request(window, CloseReply::Keep),
        Err(ShellError::NoPendingCloseRequest { .. })
    ));

    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_focus(0, STATE_EDGE) };
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_close(0) };
    let events = drain(&mut shell);
    assert_eq!(events.len(), 2);
    let state = shell.window_state(window).expect("state");
    assert!(state.focused);
    assert!(state.close_pending);

    shell
        .reply_close_request(window, CloseReply::Keep)
        .expect("answered");
    assert!(!shell.window_state(window).expect("state").close_pending);
    assert!(shell.window_state(window).is_ok(), "still open");
}

#[test]
fn agreeing_to_close_destroys_the_window() {
    let (mut shell, window) = shell_with_window(0);
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_close(0) };
    drain(&mut shell);
    shell
        .reply_close_request(window, CloseReply::Close)
        .expect("answered");
    assert_eq!(
        drain(&mut shell),
        vec![ShellEvent::WindowDestroyed { window }]
    );
    assert!(shell.window_state(window).is_err());
}

#[test]
fn a_destroyed_window_stops_answering_every_method() {
    let (mut shell, window) = shell_with_window(4);
    shell.destroy_window(window).expect("destroy");
    assert_eq!(
        drain(&mut shell),
        vec![ShellEvent::WindowDestroyed { window }]
    );

    assert!(shell.window_state(window).is_err());
    assert!(shell.surface_target(window).is_err());
    assert!(shell.set_title(window, "gone").is_err());
    assert!(shell.set_visible(window, true).is_err());
    assert!(shell.set_mode(window, DisplayMode::Windowed).is_err());
    assert!(
        shell
            .set_constraints(window, SizeConstraints::NONE)
            .is_err()
    );
    assert!(shell.set_cursor(window, None).is_err());
    assert!(shell.set_pointer_mode(window, PointerMode::Free).is_err());
    assert!(shell.destroy_window(window).is_err());
    assert!(shell.reply_close_request(window, CloseReply::Keep).is_err());

    // A replacement canvas window is a different handle.
    let next = shell
        .create_window(&WindowDesc::default())
        .expect("the canvas is still there");
    assert_ne!(next, window);
    assert!(shell.window_state(window).is_err());
    assert!(shell.window_state(next).is_ok());
}

#[test]
fn a_second_window_is_unsupported_because_caps_say_so() {
    let (mut shell, _) = shell_with_window(0);
    assert!(!shell.caps().contains(ShellCaps::MULTI_WINDOW));
    assert!(matches!(
        shell.create_window(&WindowDesc::default()),
        Err(ShellError::Unsupported { .. })
    ));
}

#[test]
fn a_mode_naming_a_monitor_that_is_not_there_is_refused() {
    let (mut shell, window) = shell_with_window(0);
    assert!(matches!(
        shell.set_mode(
            window,
            DisplayMode::Borderless {
                monitor: Some(crate::MonitorId(u32::MAX)),
            },
        ),
        Err(ShellError::NoSuchMonitor(u32::MAX))
    ));
}

#[test]
fn the_descriptor_is_recorded_rather_than_dropped() {
    let mut shell = WebShell::new(0);
    let constraints = SizeConstraints::min(crate::LogicalSize::new(320.0, 240.0));
    let window = shell
        .create_window(&WindowDesc {
            title: "sandbox",
            visible: false,
            mode: DisplayMode::Borderless { monitor: None },
            constraints,
            ..WindowDesc::default()
        })
        .expect("window");
    let state = shell.window_state(window).expect("state");
    assert!(!state.visible);
    assert_eq!(
        state.requested_mode,
        DisplayMode::Borderless { monitor: None }
    );
    assert_eq!(state.requested_constraints, constraints);
    assert_eq!(shell.title, "sandbox");
}

/// **A borderless request is honoured only once the page says it was.**
///
/// The whole of the browser's fullscreen story in one sequence: the request
/// is recorded and is not yet fact; the shim's `fullscreenchange` makes it
/// fact; an exit the engine never asked for — Escape, which reaches no key
/// handler — takes it away again and the window reports the mode it really
/// has rather than the one that was asked for.
#[test]
fn fullscreen_is_the_pages_answer_not_the_engines_request() {
    let (mut shell, window) = shell_with_window(9);
    // SAFETY: the shim ABI; nothing is dereferenced by these entry points.
    unsafe { shim::__crcbl_web_resize(9, 800, 600, 1.0) };
    drain(&mut shell);

    shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("the window is live");
    let state = shell.window_state(window).expect("state");
    assert_eq!(
        state.requested_mode,
        DisplayMode::Borderless { monitor: None }
    );
    assert_eq!(
        state.effective_mode(),
        Some(DisplayMode::Windowed),
        "a request the page has not answered is not a fact",
    );
    assert!(!state.mode_request_honoured());

    // The page granted it, and the canvas grew to the display.
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_fullscreen(9, shim::STATE_EDGE) };
    unsafe { shim::__crcbl_web_resize(9, 1920, 1080, 1.0) };
    drain(&mut shell);
    let state = shell.window_state(window).expect("state");
    assert_eq!(
        state.effective_mode(),
        Some(DisplayMode::Borderless { monitor: None })
    );
    assert!(state.mode_request_honoured());
    assert_eq!(state.size(), Some(PhysicalSize::new(1920, 1080)));

    // Escape. No key reaches the engine and no `set_mode` is made, so the
    // request still says borderless while the window is not.
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_fullscreen(9, 0) };
    drain(&mut shell);
    let state = shell.window_state(window).expect("state");
    assert_eq!(state.effective_mode(), Some(DisplayMode::Windowed));
    assert_eq!(
        state.requested_mode,
        DisplayMode::Borderless { monitor: None }
    );
    assert!(
        !state.mode_request_honoured(),
        "a toggle reading the request back would still be showing fullscreen",
    );
}

/// The mode survives the two orders a browser can deliver the change in.
///
/// `fullscreenchange` and the `ResizeObserver` callback it causes are two
/// separate tasks, and nothing specifies which runs first. Reading the flag
/// inside the resize handler would be right in one order and wrong in the
/// other; `pump` takes it before the queue for exactly that reason.
#[test]
fn the_mode_is_right_whichever_order_the_resize_and_the_change_arrive_in() {
    for resize_first in [true, false] {
        let (mut shell, window) = shell_with_window(11);
        // SAFETY: the shim ABI.
        unsafe { shim::__crcbl_web_resize(11, 800, 600, 1.0) };
        drain(&mut shell);

        if resize_first {
            // SAFETY: the shim ABI.
            unsafe { shim::__crcbl_web_resize(11, 1920, 1080, 1.0) };
            unsafe { shim::__crcbl_web_fullscreen(11, shim::STATE_EDGE) };
        } else {
            // SAFETY: the shim ABI.
            unsafe { shim::__crcbl_web_fullscreen(11, shim::STATE_EDGE) };
            unsafe { shim::__crcbl_web_resize(11, 1920, 1080, 1.0) };
        }
        drain(&mut shell);

        let state = shell.window_state(window).expect("state");
        assert_eq!(
            state.effective_mode(),
            Some(DisplayMode::Borderless { monitor: None }),
            "resize_first = {resize_first}",
        );
        assert_eq!(state.size(), Some(PhysicalSize::new(1920, 1080)));
    }
}

#[test]
fn caps_and_behaviour_agree() {
    let (mut shell, window) = shell_with_window(0);
    let caps = shell.caps();
    assert_eq!(
        caps,
        ShellCaps::HW_UPSCALE
            | ShellCaps::FRACTIONAL_SCALE
            | ShellCaps::TOUCH
            | ShellCaps::POINTER_LOCK
            | ShellCaps::RAW_POINTER_MOTION
            | ShellCaps::CURSOR_SHAPE,
        "every other bit names something this backend does not do"
    );
    // The three that used to be advertised with nothing behind them.
    assert!(!caps.contains(ShellCaps::TEXT_IME));
    assert!(!caps.contains(ShellCaps::TEXT_COMPOSE));
    assert!(!caps.contains(ShellCaps::WINDOW_POSITION));
    assert!(!caps.contains(ShellCaps::SERVER_DECORATIONS));

    // And the two that are set are set because there is something behind
    // them, which is the whole point of this test: the lock is asked for
    // through an entry point the shim polls, and while the shim reports it
    // granted a motion carries the delta the camera reads and no position.
    assert!(caps.has_mouselook());
    assert_eq!(shim::__crcbl_web_pointer_lock_wanted(0), 0);
    shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("the lock is asked for, not refused");
    assert_eq!(
        shim::__crcbl_web_pointer_lock_wanted(0),
        1,
        "the request has to reach the shim, or no gesture can complete it"
    );
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_lock(0, STATE_EDGE) };
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_motion(0, 1.0, 640.0, 360.0, 3.0, -4.0) };
    let events = drain(&mut shell);
    let [ShellEvent::PointerMotion { abs, raw_delta, .. }] = events.as_slice() else {
        panic!("expected one PointerMotion, got {events:?}");
    };
    assert_eq!(*raw_delta, Some((3.0, -4.0)));
    assert_eq!(*abs, None, "there is no position under a lock");

    // Confine is the one pointer mode a browser has no answer for, and it
    // still says so.
    assert!(!caps.contains(ShellCaps::POINTER_CONFINE));
    assert!(matches!(
        shell.set_pointer_mode(window, PointerMode::Confined),
        Err(ShellError::Unsupported { .. })
    ));
}

/// The lock's two halves are separate, and only the *effective* one shapes
/// an event.
///
/// A request nobody has clicked on yet is exactly the state a page is in
/// between `set_pointer_mode` and the player's next gesture, and reporting a
/// delta there would be a camera turning while the cursor is still visible.
/// Releasing has to put the position back, or a menu opened after a
/// firefight has nothing to hit-test.
#[test]
fn a_lock_nobody_granted_is_not_a_lock() {
    let (mut shell, window) = shell_with_window(0);
    shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("recorded");
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_motion(0, 1.0, 10.0, 20.0, 5.0, 5.0) };
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_button(0, 2.0, 10.0, 20.0, 0, STATE_EDGE) };
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_wheel(0, 3.0, 10.0, 20.0, 0.0, -1.0, 0) };
    let events = drain(&mut shell);
    let expected = Some(PhysicalPoint::new(10.0, 20.0));
    assert_eq!(
        positions(&events),
        vec![expected, expected, expected],
        "the browser has not locked anything yet"
    );
    assert_eq!(raw_deltas(&events), vec![None]);

    // Granted, and every one of the three loses its position.
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_lock(0, STATE_EDGE) };
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_motion(0, 4.0, 10.0, 20.0, 5.0, 5.0) };
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_button(0, 5.0, 10.0, 20.0, 0, STATE_EDGE) };
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_wheel(0, 6.0, 10.0, 20.0, 0.0, -1.0, 0) };
    let events = drain(&mut shell);
    assert_eq!(positions(&events), vec![None, None, None]);
    assert_eq!(raw_deltas(&events), vec![Some((5.0, 5.0))]);

    // And released — by Escape, which reaches nothing else — it all comes
    // back.
    shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("recorded");
    assert_eq!(shim::__crcbl_web_pointer_lock_wanted(0), 0);
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_lock(0, 0) };
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_motion(0, 7.0, 11.0, 21.0, 5.0, 5.0) };
    let events = drain(&mut shell);
    assert_eq!(
        positions(&events),
        vec![Some(PhysicalPoint::new(11.0, 21.0))]
    );
    assert_eq!(raw_deltas(&events), vec![None]);
}

/// The keyword the bridge publishes for the shim to read.
///
/// Taken through the length export and the bridge together rather than off
/// the pointer: this module compiles for a 64-bit host under `cfg(test)`,
/// where `__crcbl_web_cursor_ptr` truncates a real address and the bytes it
/// names are not the ones the shim would read on wasm32.
fn published_cursor(shell: &WebShell) -> &'static str {
    shell.shared.borrow().cursor_css
}

/// **The cursor the engine sets reaches the shim, hiding included.**
///
/// The two exports are one value in two halves, so the length is checked
/// against the keyword every time: a length that stopped tracking the
/// string would have the shim read a prefix, and `no` is not `none`.
///
/// The pointer is checked against the static the keyword comes from, which
/// is what says the export publishes *this* request rather than some other
/// string that happens to be the right length.
#[test]
fn the_cursor_is_published_as_a_css_keyword() {
    let (mut shell, window) = shell_with_window(0);
    assert_eq!(
        published_cursor(&shell),
        "default",
        "a fresh window starts on the platform's arrow",
    );

    shell
        .set_cursor(window, Some(CursorIcon::Crosshair))
        .expect("recorded");
    assert_eq!(published_cursor(&shell), "crosshair");
    assert_eq!(
        shim::__crcbl_web_cursor_len(0) as usize,
        "crosshair".len(),
        "the length export stopped agreeing with the string",
    );
    assert_eq!(
        shim::__crcbl_web_cursor_ptr(0),
        CursorIcon::Crosshair.as_css_name().as_ptr() as usize as u32,
        "the pointer export names a string that is not the request",
    );

    shell.set_cursor(window, None).expect("recorded");
    assert_eq!(
        published_cursor(&shell),
        "none",
        "hiding is a CSS keyword like any other, and this is how it is spelled",
    );
    assert_eq!(shim::__crcbl_web_cursor_len(0) as usize, "none".len());

    // A shim asking about some other canvas is told nothing, exactly as it
    // is about the lock: both halves answer zero, which is "no request".
    assert_eq!(shim::__crcbl_web_cursor_ptr(9), 0);
    assert_eq!(shim::__crcbl_web_cursor_len(9), 0);
}

/// A canvas with no window behind it must not be left with a hidden cursor.
///
/// Withdrawn to the empty string rather than back to `default`, because
/// there is a difference: this shell has no window, so it is asking for
/// nothing, and the shim clears the inline style instead of pinning the
/// canvas to a keyword the page never chose.
#[test]
fn destroying_the_window_withdraws_the_cursor_request() {
    let (mut shell, window) = shell_with_window(0);
    shell.set_cursor(window, None).expect("recorded");
    assert_eq!(shim::__crcbl_web_cursor_len(0) as usize, "none".len());

    shell.destroy_window(window).expect("destroy");
    assert_eq!(published_cursor(&shell), "");
    assert_eq!(shim::__crcbl_web_cursor_len(0), 0);
    assert_eq!(shim::__crcbl_web_cursor_ptr(0), 0);

    // And a new window starts the request again rather than staying silent.
    shell
        .create_window(&WindowDesc::default())
        .expect("the canvas is still there");
    assert_eq!(published_cursor(&shell), "default");
}

/// A canvas with no window behind it must not keep the pointer pinned.
#[test]
fn destroying_the_window_withdraws_the_lock_request() {
    let (mut shell, window) = shell_with_window(0);
    shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("recorded");
    assert_eq!(shim::__crcbl_web_pointer_lock_wanted(0), 1);
    shell.destroy_window(window).expect("destroy");
    assert_eq!(shim::__crcbl_web_pointer_lock_wanted(0), 0);
    // And a shim talking about some other canvas is answered about that
    // one, not about this shell's request.
    shell
        .create_window(&WindowDesc::default())
        .expect("the canvas is still there");
    assert_eq!(shim::__crcbl_web_pointer_lock_wanted(9), 0);
}

/// **A lock the browser takes back is the player stepping out.**
///
/// Escape is the gesture, and it is the one key this backend can never see:
/// a browser spends it on the lock and delivers no `keydown` anywhere, so a
/// demo whose hint says Escape pauses stayed locked and never paused. The
/// exit itself is what says the player left, and it is reported as the
/// focus loss a loop already pauses on — asserted here as the event,
/// because that is the whole of what this backend can promise: what the
/// engine does with a focus loss is `crcbl::engine::lose_focus`'s.
///
/// The two exits after it are the controls, and each is a way this could
/// pause a run nobody stepped out of.
#[test]
fn a_lock_the_browser_takes_back_arrives_as_a_focus_loss() {
    let (mut shell, window) = shell_with_window(0);
    // SAFETY: the shim ABI; nothing is dereferenced by these entry points.
    unsafe { shim::__crcbl_web_focus(0, STATE_EDGE) };
    drain(&mut shell);
    assert!(shell.window_state(window).expect("state").focused);

    shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("recorded");
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_lock(0, STATE_EDGE) };
    assert!(
        drain(&mut shell).is_empty(),
        "taking the lock is not an event"
    );

    // Escape, arriving as the only thing the browser sends for it: the lock
    // is gone while the engine still wants it.
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_lock(0, 0) };
    let events = drain(&mut shell);
    assert!(
        matches!(
            events.as_slice(),
            [ShellEvent::Focus { focused: false, .. }]
        ),
        "an unasked exit is the focus loss a loop pauses on, got {events:?}",
    );
    assert!(
        !shell.window_state(window).expect("state").focused,
        "and the shell reports what it just said",
    );

    // The same zero again, which is both a repeat of a state that has not
    // changed and what a refused request looks like: `pointerlockerror`
    // fires on a lock that was never granted and leaves
    // `pointerLockElement` exactly as it was. Neither is a player stepping
    // out of anything.
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_lock(0, 0) };
    assert!(drain(&mut shell).is_empty(), "one exit, one event");

    // And the release the engine asked for is not the player leaving
    // either: the request is withdrawn first, and the shim's next poll is
    // what calls `exitPointerLock`.
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_lock(0, STATE_EDGE) };
    drain(&mut shell);
    shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("recorded");
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_lock(0, 0) };
    assert!(
        drain(&mut shell).is_empty(),
        "a lock this shell gave up is not a lock the browser took back",
    );
}

#[test]
fn keys_come_from_the_physical_code_and_carry_their_own_timestamp() {
    let (mut shell, window) = shell_with_window(0);
    // The engine has been running 40 ms; the browser called that instant
    // 1000 ms, so an event stamped 1002.5 ms is 42.5 ms on our clock.
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_frame(1000.0) };
    shell.align_event_clock(Duration::from_millis(40));

    let code = b"KeyW";
    let key = "w".as_bytes();
    // SAFETY: both slices outlive the call and are valid UTF-8.
    unsafe {
        shim::__crcbl_web_key(
            0,
            code.as_ptr(),
            code.len() as u32,
            key.as_ptr(),
            key.len() as u32,
            1002.5,
            STATE_EDGE | STATE_SHIFT | STATE_CTRL | STATE_REPEAT,
        );
    }
    let events = drain(&mut shell);
    let [
        ShellEvent::Key {
            window: got,
            time,
            scancode,
            key_code,
            keysym,
            state,
            repeat,
            modifiers,
            ..
        },
    ] = events.as_slice()
    else {
        // `Ctrl` is held, so this press is a shortcut and commits no text —
        // which makes this the control for the commit rule as well as a
        // check of the timestamp.
        panic!("expected one Key event and no commit, got {events:?}");
    };
    assert_eq!(*got, window);
    assert_eq!(*key_code, Some(KeyCode::KeyW));
    assert_eq!(*keysym, Keysym::from_char('w'));
    assert_eq!(*state, ButtonState::Pressed);
    assert!(*repeat);
    assert_eq!(*modifiers, Modifiers::CTRL | Modifiers::SHIFT);
    assert_ne!(*scancode, Scancode(0), "an unnamed key is still bindable");
    // Sub-millisecond precision survives.
    assert_eq!(*time, EventTime::from_micros(42_500));
}

#[test]
fn two_events_in_one_frame_have_different_timestamps() {
    let (mut shell, _) = shell_with_window(0);
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_frame(0.0) };
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_motion(0, 4.0, 10.0, 20.0, 1.0, 0.0) };
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_motion(0, 12.0, 11.0, 21.0, 1.0, 1.0) };
    let events = drain(&mut shell);
    let times: Vec<Option<EventTime>> = events.iter().map(ShellEvent::time).collect();
    assert_eq!(
        times,
        vec![
            Some(EventTime::from_millis(4)),
            Some(EventTime::from_millis(12))
        ],
        "a frame must not quantize the events inside it"
    );
}

#[test]
fn pointer_buttons_and_wheels_arrive_with_modifiers() {
    let (mut shell, _) = shell_with_window(0);
    // SAFETY: the shim ABI.
    unsafe {
        shim::__crcbl_web_pointer_button(0, 1.0, 5.0, 6.0, 2, STATE_EDGE | STATE_ALT | STATE_SUPER);
    }
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_wheel(0, 2.0, 5.0, 6.0, 0.0, -120.0, 0) };
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_pointer_focus(0, 3.0, 5.0, 6.0, 0) };
    let events = drain(&mut shell);
    assert_eq!(
        events.iter().map(ShellEvent::name).collect::<Vec<&str>>(),
        ["Button", "Wheel", "PointerFocus"]
    );
    let ShellEvent::Button {
        button,
        position,
        modifiers,
        ..
    } = &events[0]
    else {
        panic!("expected a Button");
    };
    assert_eq!(*button, PointerButton::Right);
    assert_eq!(*position, Some(PhysicalPoint::new(5.0, 6.0)));
    assert_eq!(*modifiers, Modifiers::ALT | Modifiers::SUPER);
    let ShellEvent::PointerFocus {
        entered, position, ..
    } = &events[2]
    else {
        panic!("expected a PointerFocus");
    };
    assert!(!*entered);
    assert_eq!(*position, None, "a leave has no position");
}

/// Two fingers reach the queue as two contacts, and a lift ends the right
/// one.
///
/// The shim's job in one sequence: both contacts arrive, they keep their own
/// ids and their own positions, moving one leaves the other where it was,
/// and the phases are the ones the DOM event types mean. Before this entry
/// point the second contact was dropped in JS and there was nothing here to
/// test.
#[test]
fn every_contact_reaches_the_queue_with_its_own_id_and_place() {
    use shim::{
        TOUCH_BEGAN,
        TOUCH_CANCELLED,
        TOUCH_ENDED,
        TOUCH_MOVED,
    };
    let (mut shell, window) = shell_with_window(0);
    // SAFETY: the shim ABI; nothing is dereferenced by this entry point.
    unsafe {
        shim::__crcbl_web_touch(0, 1.0, 10.0, 20.0, 3, TOUCH_BEGAN);
        shim::__crcbl_web_touch(0, 2.0, 300.0, 400.0, 4, TOUCH_BEGAN);
        shim::__crcbl_web_touch(0, 3.0, 310.0, 405.0, 4, TOUCH_MOVED);
        shim::__crcbl_web_touch(0, 4.0, 10.0, 20.0, 3, TOUCH_ENDED);
        shim::__crcbl_web_touch(0, 5.0, 310.0, 405.0, 4, TOUCH_CANCELLED);
        // A phase this ABI does not name is dropped, not guessed at.
        shim::__crcbl_web_touch(0, 6.0, 0.0, 0.0, 5, 99);
    }

    let events = drain(&mut shell);
    let contacts: Vec<(WindowId, ContactId, TouchPhase, PhysicalPoint)> = events
        .iter()
        .map(|event| {
            let ShellEvent::Touch {
                window,
                contact,
                phase,
                position,
                ..
            } = event
            else {
                panic!("expected only touch events, got {events:?}");
            };
            (*window, *contact, *phase, *position)
        })
        .collect();
    assert_eq!(
        contacts,
        vec![
            (
                window,
                ContactId(3),
                TouchPhase::Began,
                PhysicalPoint::new(10.0, 20.0)
            ),
            (
                window,
                ContactId(4),
                TouchPhase::Began,
                PhysicalPoint::new(300.0, 400.0)
            ),
            (
                window,
                ContactId(4),
                TouchPhase::Moved,
                PhysicalPoint::new(310.0, 405.0)
            ),
            (
                window,
                ContactId(3),
                TouchPhase::Ended,
                PhysicalPoint::new(10.0, 20.0)
            ),
            (
                window,
                ContactId(4),
                TouchPhase::Cancelled,
                PhysicalPoint::new(310.0, 405.0)
            ),
        ]
    );
    // Each contact carries the DOM event's own timestamp, like every other
    // input this backend queues.
    assert_eq!(events[2].time(), Some(EventTime::from_millis(3)));
}

#[test]
fn a_sub_unit_device_pixel_ratio_is_reported_verbatim() {
    let (mut shell, window) = shell_with_window(0);
    // A zoomed-out page genuinely reports below 1; clamping it up produced a
    // swapchain larger than the canvas.
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_resize(0, 640, 360, 0.5) };
    drain(&mut shell);
    assert_eq!(
        shell.window_state(window).expect("state").scale_factor(),
        Some(0.5)
    );
    // Nonsense still falls back rather than poisoning the swapchain size.
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_resize(0, 640, 360, f64::NAN) };
    drain(&mut shell);
    assert_eq!(
        shell.window_state(window).expect("state").scale_factor(),
        Some(1.0)
    );
}

#[test]
fn unsupported_operations_name_the_capability() {
    let (mut shell, window) = shell_with_window(0);
    assert!(
        shell
            .warp_pointer(window, PhysicalPoint::new(100.0, 200.0))
            .is_err()
    );
    assert!(
        shell
            .set_pointer_mode(window, PointerMode::Confined)
            .is_err()
    );
    assert!(shell.clipboard_offer(window, &[]).is_err());
    assert!(
        shell
            .clipboard_request(window, crate::MimeType::TextUtf8)
            .is_err()
    );
    assert!(!shell.clipboard_readable(window));
    // Free needs no capability, and the lock is the one this backend grew.
    shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("free is always available");
    shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("the Pointer Lock API is what POINTER_LOCK names");
}

#[test]
fn surface_target_is_the_canvas() {
    let (shell, window) = shell_with_window(3);
    assert_eq!(
        shell.surface_target(window).expect("valid window"),
        SurfaceTarget::Web { canvas_id: 3 }
    );
}

#[test]
fn foreign_handles_are_rejected() {
    let (shell, _) = shell_with_window(0);
    let foreign = WindowId::from_bits(0xDEAD_BEEF_0001_0001).expect("valid bits");
    assert!(shell.window_state(foreign).is_err());
    assert!(shell.surface_target(foreign).is_err());
}

/// The web backend keeps `Shell::open_url`'s provided default, which is
/// what every backend without `OPEN_URL` answers: the handle is checked
/// first, then the request is refused by name rather than dropped.
#[test]
fn opening_a_url_is_the_provided_refusal() {
    let (mut shell, window) = shell_with_window(0);
    let url = crate::WebUrl::parse("https://example.com/").expect("a web URL");
    assert!(!shell.caps().contains(ShellCaps::OPEN_URL));
    assert!(matches!(
        shell.open_url(window, &url),
        Err(ShellError::Unsupported {
            backend: ShellBackend::Web,
            what: "opening a URL",
        })
    ));
    let foreign = WindowId::from_bits(0xDEAD_BEEF_0001_0001).expect("valid bits");
    assert!(matches!(
        shell.open_url(foreign, &url),
        Err(ShellError::InvalidWindow { .. })
    ));
}

#[test]
fn key_codes_are_the_w3c_code_names() {
    assert_eq!(key_code_of("KeyA"), Some(KeyCode::KeyA));
    assert_eq!(key_code_of("Space"), Some(KeyCode::Space));
    assert_eq!(key_code_of("ArrowLeft"), Some(KeyCode::ArrowLeft));
    assert_eq!(key_code_of("F1"), Some(KeyCode::F1));
    assert_eq!(key_code_of(""), None);
    assert_eq!(key_code_of("Fn"), None);
    // Distinct scancodes for keys with no name, so both stay bindable.
    assert_ne!(scancode_of("Fn"), scancode_of("Lang1"));
    assert_eq!(keysym_of("Shift"), Keysym::NONE);
    assert_eq!(keysym_of("é"), Keysym::from_char('é'));
}

#[test]
fn the_canvas_id_comes_from_the_shim() {
    // Not from `CRCBL_CANVAS_ID`: `std::env::var` on
    // `wasm32-unknown-unknown` always answers `NotPresent`, so a canvas id
    // read from the environment was always the fallback.
    // SAFETY: the shim ABI.
    unsafe { shim::__crcbl_web_canvas(11) };
    assert_eq!(canvas_id(), 11);
    let shell = open(canvas_id()).expect("opens");
    assert!(
        shell
            .surface_target(WindowId::from_bits(0x0000_0001_0000_000B).expect("bits"))
            .is_err(),
        "and it has no window until one is created"
    );
}
