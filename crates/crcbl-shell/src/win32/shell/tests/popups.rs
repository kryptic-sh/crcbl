//! Popup placement, keyboard grab, Escape dismissal, and passthrough tests.

use crcbl_core::KeyCode;
use crcbl_core::input::ButtonState;

use super::super::super::ffi::{
    self,
    Point,
    msg,
    value,
};
use super::super::Win32Shell;
use super::desktop::shell;
use super::harness::{
    focus_and_confirm,
    hwnd_of,
    menu_against,
    send_focus,
    send_key,
    styles_and_rect,
    window,
};
use crate::{
    LogicalSize,
    Shell,
    ShellError,
    ShellEvent,
    WindowDesc,
};

/// A popup descriptor against `parent`.
fn popup_desc(title: &str, size: LogicalSize, popup: crate::PopupDesc) -> WindowDesc<'_> {
    WindowDesc {
        title,
        size,
        role: crate::WindowRole::Popup(popup),
        ..WindowDesc::default()
    }
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_menu_opens_below_its_button_and_goes_with_its_window() {
    use super::super::super::ffi::style;
    let mut shell = shell();
    let parent = window(&mut shell);
    shell.pump(&mut |_| {});
    let parent_hwnd = hwnd_of(&shell, parent);
    let scale = shell
        .window_state(parent)
        .expect("live")
        .scale_factor()
        .expect("configured");
    let menu = shell
        .create_window(&popup_desc(
            "crcbl popup menu",
            LogicalSize::new(200.0, 150.0),
            menu_against(parent, crate::PopupInput::Pointer),
        ))
        .expect("a popup");
    shell.pump(&mut |_| {});
    let mut origin = Point::default();
    // SAFETY: the parent's client origin, converted in place.
    unsafe { ffi::ClientToScreen(parent_hwnd, &raw mut origin) };
    let px = |logical: f64| (logical * scale).round() as i32;
    let (_, ex_style, rect) = styles_and_rect(hwnd_of(&shell, menu));
    assert_eq!(
        (rect.left, rect.top),
        (origin.x + px(10.0), origin.y + px(30.0)),
        "below the button, left edges aligned"
    );
    assert_eq!(
        shell.window_state(menu).expect("live").size(),
        Some(LogicalSize::new(200.0, 150.0).to_physical(scale))
    );
    assert_ne!(
        ex_style & style::EX_NO_ACTIVATE,
        0,
        "a pointer popup takes no keyboard"
    );

    let mut destroyed = Vec::new();
    shell.pump(&mut |_| {});
    shell.destroy_window(parent).expect("destroy");
    shell.pump(&mut |event| {
        if let ShellEvent::WindowDestroyed { window } = event {
            destroyed.push(window);
        }
    });
    assert_eq!(
        destroyed,
        [menu, parent],
        "the popup first, then its window"
    );
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_repositioned_menu_follows_its_new_anchor_at_its_new_size() {
    let mut shell = shell();
    let parent = window(&mut shell);
    shell.pump(&mut |_| {});
    let parent_hwnd = hwnd_of(&shell, parent);
    let scale = shell
        .window_state(parent)
        .expect("live")
        .scale_factor()
        .expect("configured");
    let menu = shell
        .create_window(&popup_desc(
            "crcbl repositioned menu",
            LogicalSize::new(200.0, 150.0),
            menu_against(parent, crate::PopupInput::Pointer),
        ))
        .expect("a popup");
    shell.pump(&mut |_| {});

    let moved_to = crate::LogicalRect::new(
        crate::LogicalPoint::new(60.0, 10.0),
        LogicalSize::new(100.0, 20.0),
    );
    shell
        .reposition_popup(menu, moved_to, LogicalSize::new(240.0, 90.0))
        .expect("reposition");
    shell.pump(&mut |_| {});
    let mut origin = Point::default();
    // SAFETY: the parent's client origin, converted in place.
    unsafe { ffi::ClientToScreen(parent_hwnd, &raw mut origin) };
    let px = |logical: f64| (logical * scale).round() as i32;
    let (_, _, rect) = styles_and_rect(hwnd_of(&shell, menu));
    assert_eq!(
        (rect.left, rect.top),
        (origin.x + px(60.0), origin.y + px(30.0)),
        "below the new anchor, left edges aligned"
    );
    assert_eq!(
        shell.window_state(menu).expect("live").size(),
        Some(LogicalSize::new(240.0, 90.0).to_physical(scale)),
        "the new size arrived as a resize"
    );
    assert!(
        matches!(
            shell.reposition_popup(parent, moved_to, LogicalSize::new(1.0, 1.0)),
            Err(ShellError::InvalidDescriptor(_))
        ),
        "a toplevel is not a popup"
    );
    shell.destroy_window(parent).expect("destroy");
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_grabbing_popup_closes_when_it_loses_the_keyboard_and_a_pointer_one_does_not() {
    let mut shell = shell();
    let parent = window(&mut shell);
    shell.pump(&mut |_| {});
    let grab = shell
        .create_window(&popup_desc(
            "crcbl popup grab",
            LogicalSize::new(200.0, 150.0),
            menu_against(parent, crate::PopupInput::Grab),
        ))
        .expect("a popup");
    let pointer = shell
        .create_window(&popup_desc(
            "crcbl popup pointer",
            LogicalSize::new(200.0, 150.0),
            menu_against(parent, crate::PopupInput::Pointer),
        ))
        .expect("a popup");
    shell.pump(&mut |_| {});
    // A popup loses the keyboard only if it had it: the foreground as well as
    // its thread's focus, which a desktop shared with other processes need
    // not have granted when the popup was shown.
    let grab_hwnd = hwnd_of(&shell, grab);
    focus_and_confirm(&mut shell, grab, grab_hwnd);
    send_focus(grab_hwnd, false);
    send_focus(hwnd_of(&shell, pointer), false);
    let mut asked = Vec::new();
    shell.pump(&mut |event| {
        if let ShellEvent::CloseRequested { window } = event {
            asked.push(window);
        }
    });
    assert_eq!(asked, [grab], "only the grabbing popup is dismissed");
    shell.destroy_window(parent).expect("destroy");
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn escape_on_a_grabbing_popup_is_delivered_then_asks_it_to_close() {
    /// `VK_ESCAPE`.
    const VK_ESCAPE: usize = 0x1B;
    let mut shell = shell();
    let parent = window(&mut shell);
    shell.pump(&mut |_| {});
    let grab = shell
        .create_window(&popup_desc(
            "crcbl popup escape grab",
            LogicalSize::new(200.0, 150.0),
            menu_against(parent, crate::PopupInput::Grab),
        ))
        .expect("a popup");
    let pointer = shell
        .create_window(&popup_desc(
            "crcbl popup escape pointer",
            LogicalSize::new(200.0, 150.0),
            menu_against(parent, crate::PopupInput::Pointer),
        ))
        .expect("a popup");
    shell.pump(&mut |_| {});
    // A desktop shared with other processes may already have taken the
    // keyboard from the grabbing popup, which asked it to close; that
    // request is kept, so the one below can only come from the Escape.
    if shell.window_state(grab).expect("live").close_pending {
        shell
            .reply_close_request(grab, crate::CloseReply::Keep)
            .expect("keep");
    }
    let (grab_hwnd, pointer_hwnd) = (hwnd_of(&shell, grab), hwnd_of(&shell, pointer));
    // The key edges and the requests, in the order they were queued.
    let pump_edges = |shell: &mut Win32Shell| {
        let mut edges = Vec::new();
        shell.pump(&mut |event| match event {
            ShellEvent::Key {
                window,
                key_code: Some(KeyCode::Escape),
                state,
                repeat,
                ..
            } => edges.push((window, Some((state, repeat)))),
            ShellEvent::CloseRequested { window } => edges.push((window, None)),
            _ => {}
        });
        edges
    };

    send_key(grab_hwnd, msg::KEY_DOWN, VK_ESCAPE, 0x0001, false, false);
    assert_eq!(
        pump_edges(&mut shell),
        [(grab, Some((ButtonState::Pressed, false))), (grab, None)],
        "the key, then the request"
    );
    // Kept open — a submenu backing out — so a repeat and a release ask
    // nothing, and the next fresh press asks again.
    shell
        .reply_close_request(grab, crate::CloseReply::Keep)
        .expect("keep");
    send_key(grab_hwnd, msg::KEY_DOWN, VK_ESCAPE, 0x0001, false, true);
    send_key(grab_hwnd, msg::KEY_UP, VK_ESCAPE, 0x0001, false, true);
    assert!(
        pump_edges(&mut shell).iter().all(|(_, key)| key.is_some()),
        "neither a repeat nor a release dismisses"
    );
    send_key(grab_hwnd, msg::KEY_DOWN, VK_ESCAPE, 0x0001, false, false);
    assert_eq!(pump_edges(&mut shell).last(), Some(&(grab, None)));

    // A popup that does not hold the keyboard only hears the key.
    send_key(pointer_hwnd, msg::KEY_DOWN, VK_ESCAPE, 0x0001, false, false);
    assert_eq!(
        pump_edges(&mut shell),
        [(pointer, Some((ButtonState::Pressed, false)))]
    );
    shell.destroy_window(parent).expect("destroy");
}

#[test]
#[ignore = "opens windows on the real desktop: run-win32-e2e.ps1 runs it"]
fn a_passthrough_popup_is_not_there_for_the_pointer() {
    let mut shell = shell();
    let parent = window(&mut shell);
    shell.pump(&mut |_| {});
    let hit = |shell: &mut Win32Shell, input| {
        let popup = shell
            .create_window(&popup_desc(
                "crcbl popup hit test",
                LogicalSize::new(200.0, 150.0),
                menu_against(parent, input),
            ))
            .expect("a popup");
        shell.pump(&mut |_| {});
        let hwnd = hwnd_of(shell, popup);
        let (_, _, rect) = styles_and_rect(hwnd);
        let inside = ((rect.top + 5) << 16) as isize | (rect.left + 5) as isize;
        // SAFETY: a hit-test message to this shell's own window, with a point
        // inside it in the packed screen coordinates `WM_NCHITTEST` takes.
        let answer = unsafe { ffi::SendMessageW(hwnd, msg::NC_HIT_TEST, 0, inside) };
        shell.destroy_window(popup).expect("destroy");
        answer
    };
    assert_eq!(
        hit(&mut shell, crate::PopupInput::Passthrough),
        value::HT_TRANSPARENT
    );
    assert_ne!(
        hit(&mut shell, crate::PopupInput::Pointer),
        value::HT_TRANSPARENT
    );
    shell.destroy_window(parent).expect("destroy");
}
