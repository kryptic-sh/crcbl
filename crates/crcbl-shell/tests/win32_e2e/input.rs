//! Keyboard, text, pointer, touch, input-region and frame events.

use std::io::{
    BufRead,
    BufReader,
    Write,
};
use std::process::{
    Child,
    ChildStdin,
    Stdio,
};
use std::sync::{
    Arc,
    Mutex,
};
use std::time::{
    Duration,
    Instant,
};

use crcbl_shell::{
    ButtonState,
    ContactId,
    CursorIcon,
    DeviceId,
    DisplayMode,
    KeyCode,
    Keysym,
    LogicalPoint,
    LogicalRect,
    LogicalSize,
    PanelAnchor,
    PanelDesc,
    PhysicalPoint,
    PhysicalRect,
    PointerButton,
    PointerMode,
    PopupDesc,
    PopupInput,
    PopupPlacement,
    ScrollDelta,
    ShellCaps,
    ShellError,
    ShellEvent,
    TouchPhase,
    WindowDesc,
    WindowId,
    WindowRole,
};

use super::desktop;
use super::harness::{
    Session,
    WAIT,
};

/// PS/2 set 1 scan codes, spelled as the sender takes them and as
/// `win32::keys::scancode` reports them.
mod scancode {
    /// `A`.
    pub const A: u32 = 0x1E;
    /// Left `Alt`.
    pub const ALT: u32 = 0x38;
    /// `E`.
    pub const E: u32 = 0x12;
    /// The key right of `;` on a US keyboard: `'`, and on US-International the
    /// dead acute accent.
    pub const QUOTE: u32 = 0x28;
    /// `K`.
    #[cfg(feature = "win32-ime-e2e")]
    pub const K: u32 = 0x25;
    /// `N`.
    #[cfg(feature = "win32-ime-e2e")]
    pub const N: u32 = 0x31;
    /// `Enter`.
    #[cfg(feature = "win32-ime-e2e")]
    pub const ENTER: u32 = 0x1C;
    /// `ArrowUp`, which is `E0`-prefixed — the identity, not a flag beside it.
    pub const ARROW_UP: u32 = 0xE048;
}

// ---------------------------------------------------------------------------
// The input sender
// ---------------------------------------------------------------------------

/// A running `crcbl-e2e-win32-input`, and everything it has said.
///
/// Both of its output streams are drained on threads of their own. That is not
/// tidiness: a child whose stderr pipe fills up blocks in `write`, and a sender
/// blocked in `write` types nothing — which arrives as "the keystroke never
/// came" and points at the backend.
struct Sender {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Arc<Mutex<Vec<String>>>,
}

impl Sender {
    /// Starts the sender and waits for it to say it is up.
    ///
    /// `CARGO_BIN_EXE_*` rather than a path built by hand: cargo sets it for
    /// every `[[bin]]` of this package when it compiles an integration test, so
    /// the binary that runs is the one that was built beside this test — with
    /// the same features and into the same profile.
    fn start() -> Self {
        let mut child = crcbl_spawn::command(env!("CARGO_BIN_EXE_crcbl-e2e-win32-input"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("crcbl-e2e-win32-input is a [[bin]] of this package under win32-e2e");
        let lines = Arc::new(Mutex::new(Vec::new()));
        drain(
            child.stdout.take().expect("stdout was piped"),
            "out: ",
            Arc::clone(&lines),
        );
        drain(
            child.stderr.take().expect("stderr was piped"),
            "err: ",
            Arc::clone(&lines),
        );
        let stdin = child.stdin.take().expect("stdin was piped");
        let sender = Self {
            child,
            stdin: Some(stdin),
            lines,
        };
        sender.wait_for("ready");
        sender
    }

    /// Everything the sender has printed, for a failure message.
    fn lines(&self) -> Vec<String> {
        self.lines
            .lock()
            .expect("the drain threads never panic while holding it")
            .clone()
    }

    /// Waits for a line containing `needle`, or fails printing everything it did
    /// say.
    fn wait_for(&self, needle: &str) {
        let deadline = Instant::now() + WAIT;
        loop {
            if self.lines().iter().any(|line| line.contains(needle)) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "the input sender never said {needle:?} within {WAIT:?}; it said {:?}",
                self.lines()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Sends one command and waits for the sender to acknowledge it.
    ///
    /// Waiting for the acknowledgement is what separates "the input was never
    /// injected" from "it was injected and never arrived", and those are
    /// findings about completely different halves of this machinery.
    fn send(&mut self, command: &str) {
        let stdin = self.stdin.as_mut().expect("still running");
        writeln!(stdin, "{command}").expect("the sender is still reading its stdin");
        stdin
            .flush()
            .expect("the sender is still reading its stdin");
        self.wait_for(&format!("sent {command:?}"));
    }
}

impl Drop for Sender {
    fn drop(&mut self) {
        // Closing stdin is how it is asked to stop; it exits on EOF. Nothing is
        // asserted here: a test already failing must not be buried under a
        // second panic about its helper.
        self.stdin = None;
        let _ = self.child.wait();
    }
}

/// Copies one of a child's streams into a shared list of lines.
fn drain<R: std::io::Read + Send + 'static>(
    stream: R,
    tag: &'static str,
    into: Arc<Mutex<Vec<String>>>,
) {
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { return };
            into.lock()
                .expect("nothing panics while holding this")
                .push(format!("{tag}{line}"));
        }
    });
}

// ---------------------------------------------------------------------------
// Input, injected from another process
// ---------------------------------------------------------------------------

/// A keystroke typed by another process arrives with its position, its symbol
/// and — the part no in-process test could reach — its **text**.
///
/// The text is the whole reason this test is shaped the way it is.
/// `ShellEvent::TextCommit` comes from `WM_CHAR`, and a `WM_CHAR` exists only
/// because `TranslateMessage` ran over a key message *in the queue*. A test that
/// sends `WM_CHAR` with `SendMessageW` — which is what the in-crate suite does,
/// correctly, for what it is testing — proves the reassembly and says nothing
/// about whether a keyboard could ever produce one.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_key_typed_by_another_process_carries_its_position_its_symbol_and_its_text() {
    let mut session = Session::open();
    let window = session.window("keys");
    session.foreground(window);
    session.take_names();

    let mut sender = Sender::start();
    sender.send(&format!("key {}", scancode::A));
    session.pump_until("the keystroke and its release", |session| {
        session.keys().len() >= 2
    });

    let keys = session.keys();
    let (code, key_code, keysym, state, repeat) = keys[0];
    assert_eq!(
        code,
        scancode::A,
        "the raw code is the set 1 position the key message's lParam carried; the sender said \
         {:?}",
        sender.lines()
    );
    assert_eq!(key_code, Some(KeyCode::KeyA), "the physical position");
    assert_eq!(state, ButtonState::Pressed);
    assert!(!repeat, "the first press is not a repeat");
    assert_eq!(
        keysym,
        Keysym::from_char('a'),
        "the layout's symbol, lowercased so a rebind menu reads the same as it does on Linux"
    );
    assert_eq!(keys[1].3, ButtonState::Released);
    assert!(!keys[1].4);

    // `SendInput`'s raw reports carry a null `hDevice`, so an injected key is
    // attributed to the keyboard fallback and never to a real device's id.
    let devices: Vec<DeviceId> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Key { device, .. } => Some(*device),
            _ => None,
        })
        .collect();
    assert!(
        devices.iter().all(|&device| device == DeviceId(1)),
        "injected keys carry the keyboard fallback: {devices:?}"
    );

    // The half that only a queued message can produce.
    let committed: String = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::TextCommit { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        committed,
        "a",
        "a printable key commits text, which needs TranslateMessage in the pump; the events \
         were {:?} and the sender said {:?}",
        session.names(),
        sender.lines()
    );
}

/// A real input method's composition arrives as a pre-edit, its commit as
/// text, and the end of the composition as an empty pre-edit.
///
/// Needs the Microsoft Japanese IME (`ja-JP` in the language list), which is why
/// it is behind `win32-ime-e2e` and not in the suite CI runs; see `Cargo.toml`.
/// It fails, rather than skipping, where the IME is missing: a test that passes
/// on a machine that could not have run it is the trap this suite exists to
/// avoid.
///
/// Typing `k` `a` `n` `a` in hiragana composes `かな`. That is the pre-edit,
/// with the input method's cursor after it (byte 6, since each kana is three
/// bytes). Enter commits it: **one** `TextCommit` of `かな` read from the
/// composition's result, not one per character, and an empty pre-edit when the
/// composition ends.
#[cfg(feature = "win32-ime-e2e")]
#[test]
#[ignore = "needs the Japanese IME; see the win32-ime-e2e feature"]
fn an_input_method_composition_is_a_pre_edit_and_its_result_a_commit() {
    let mut session = Session::open();
    let window = session.window("input method");
    // Before any language switch: without it the Japanese IME is not activated
    // for this thread at all. See `desktop::ThreadLocalInput`.
    let _thread_local = desktop::ThreadLocalInput::enable();
    session.foreground(window);
    // After the foreground, for the reason the dead-key test gives.
    let _layout = desktop::ThreadLayout::activate("00000411")
        .expect("the Japanese layout loads where the Japanese IME is installed");
    let hwnd = session.hwnd(window);
    session
        .shell
        .set_text_input(window, Some(crcbl_shell::TextPurpose::Normal))
        .expect("a live window asks for the input method");
    assert!(
        desktop::open_hiragana(hwnd),
        "the Japanese IME opened in hiragana mode on this window's input context"
    );

    // The caret area, which the backend hands the input method; read back
    // through the input context, since nothing reports where the IME drew.
    let area = PhysicalRect::new(40, 60, 8, 20);
    session
        .shell
        .set_text_input_area(window, Some(area))
        .expect("a live window takes a text input area");
    let placed = desktop::composition_window(hwnd).expect("an input context");
    assert_eq!(
        (placed.position.x, placed.position.y),
        (40, 60),
        "the composition window was told to start at the caret area's corner: {placed:?}"
    );
    // Switching the thread to another input language can move the foreground
    // while the system shows its language indicator, and taking it back
    // re-syncs the thread to the user's own language. So: back to the
    // foreground, then Japanese and the open IME once more, on top.
    session.foreground(window);
    let _again =
        desktop::ThreadLayout::activate("00000411").expect("the Japanese layout is still loaded");
    assert!(
        desktop::open_hiragana(hwnd),
        "the Japanese IME reopened in hiragana mode after the foreground was retaken"
    );
    session.settle();
    session.take_names();

    let mut sender = Sender::start();
    for key in [scancode::K, scancode::A, scancode::N, scancode::A] {
        sender.send(&format!("key {key:#x}"));
    }
    sender.wait_for(&format!("sent \"key {:#x}\"", scancode::A));
    session.pump_until("the composition", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::TextPreedit { text, .. } if text == "かな"))
    });
    let preedit = session.events.iter().rev().find_map(|event| match event {
        ShellEvent::TextPreedit { text, cursor, .. } if !text.is_empty() => {
            Some((text.clone(), *cursor))
        }
        _ => None,
    });
    assert_eq!(
        preedit,
        Some(("かな".to_owned(), Some("かな".len()))),
        "the composition and the cursor after it; the events were {:?}, the sender said {:?}",
        session.names(),
        sender.lines()
    );
    assert!(
        !session.names().contains(&"TextCommit"),
        "nothing is committed while composing: {:?}",
        session.names()
    );
    let showing = desktop::composition_windows_showing();
    assert!(
        showing.is_empty(),
        "the field draws the pre-edit, so the input method shows no composition window of its \
         own beside it: {showing:?}"
    );

    session.events.clear();
    sender.send(&format!("key {:#x}", scancode::ENTER));
    session.pump_until("the commit and the end of the composition", |session| {
        let committed = session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::TextCommit { .. }));
        let ended = session.events.iter().any(
            |event| matches!(event, ShellEvent::TextPreedit { text, cursor: None, .. } if text.is_empty()),
        );
        committed && ended
    });
    let committed: Vec<&str> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::TextCommit { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        committed,
        ["かな"],
        "Enter commits the composition as text, and the whole phrase as one commit: {:?}",
        session.names()
    );
    let ends = session
        .events
        .iter()
        .filter(|event| matches!(event, ShellEvent::TextPreedit { text, .. } if text.is_empty()))
        .count();
    assert_eq!(
        ends,
        1,
        "one end, however many ways the IME says it: {:?}",
        session.names()
    );
}

/// A dead key composes with the next key into one committed character.
///
/// This is what [`ShellCaps::TEXT_COMPOSE`] claims on every backend that sets
/// it. On US-International `'` is a dead acute accent, so
/// `'` then `e` must commit exactly `é` — never the bare accent, never `'e`. The
/// system does the composing (`TranslateMessage` posts `WM_DEADCHAR` and then a
/// `WM_CHAR` carrying the result); what this proves is that the backend lets it,
/// which calling `ToUnicode` on the way through would not, because that
/// consumes the pending accent.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_dead_key_typed_by_another_process_composes_with_the_next_key() {
    let mut session = Session::open();
    let window = session.window("dead key");
    session.foreground(window);
    // After the foreground, not before: with Windows' default of one input
    // method for every app, taking the foreground re-syncs this thread's layout
    // to the user's, which would undo an earlier activation.
    let _layout = desktop::ThreadLayout::activate("00020409")
        .expect("US-International ships with every Windows install");
    session.take_names();

    let mut sender = Sender::start();
    sender.send(&format!("key {:#x}", scancode::QUOTE));
    sender.send(&format!("key {:#x}", scancode::E));
    session.pump_until("both keystrokes and their releases", |session| {
        session.keys().len() >= 4
    });

    let committed: String = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::TextCommit { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        committed,
        "é",
        "the dead accent composes with the vowel into one character; the events were {:?} and \
         the sender said {:?}",
        session.names(),
        sender.lines()
    );
}

/// A second injected press of a key that is already down is **never a fresh
/// press**, and the release that follows is never a repeat.
///
/// # Windows answers this sequence two ways, and which one depends on raw input
///
/// Two `down`s and an `up`, with no release between the downs. The first CI run
/// reported one `Pressed` for the two downs: the second, for a key already down,
/// produced no `WM_KEYDOWN` at all. That is what happens while **no** raw
/// keyboard registration is active. Once one is, and this backend registers the
/// keyboard to name the device behind each key (see `win32::devices`), Windows
/// reports the second down as a `WM_KEYDOWN` with the previous-state bit set:
/// an auto-repeat, which is how a real keyboard's held key arrives. Measured on
/// a desktop on 2026-09-21: ten of ten runs dropped the second down with the
/// keyboard registration switched off, and ten of ten reported it as a repeat
/// with it on. One run earlier that day repeated with nothing of ours
/// registered; another program on that desktop registering raw keyboard input
/// is the likely cause, not verified.
///
/// So the test asserts what holds either way and is the backend's to get
/// right: exactly one press that is not a repeat, at most one more press and
/// that one marked as a repeat, and a release that is not a repeat. A backend
/// that decoded the second down as a fresh press, or read the previous-state
/// bit on a release (where it is always set), fails.
///
/// Genuine typematic timing comes from a physically held key, which no amount
/// of `SendInput` reproduces; `tests/bin/hands_on_win32.rs` covers it with a
/// person at the keyboard.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_second_injected_press_of_a_held_key_is_never_a_fresh_press() {
    let mut session = Session::open();
    let window = session.window("held");
    session.foreground(window);
    session.take_names();

    let mut sender = Sender::start();
    sender.send(&format!("down {}", scancode::A));
    sender.send(&format!("down {}", scancode::A));
    sender.send(&format!("up {}", scancode::A));
    session.pump_until("the release, last", |session| {
        matches!(
            session.keys().last(),
            Some((_, _, _, ButtonState::Released, _))
        )
    });

    let keys = session.keys();
    let states: Vec<_> = keys
        .iter()
        .map(|(_, _, _, state, repeat)| (*state, *repeat))
        .collect();
    let dropped = [
        (ButtonState::Pressed, false),
        (ButtonState::Released, false),
    ];
    let repeated = [
        (ButtonState::Pressed, false),
        (ButtonState::Pressed, true),
        (ButtonState::Released, false),
    ];
    assert!(
        states == dropped || states == repeated,
        "one fresh press, the second down either dropped or reported as a repeat, and a \
         release that is never a repeat however long the key was held: {states:?}; the \
         sender said {:?}",
        sender.lines()
    );
}

/// A bare Alt tap does not swallow the keys that follow it.
///
/// `DefWindowProc` answers the release of an Alt pressed on its own (or of F10)
/// with `WM_SYSCOMMAND`/`SC_KEYMENU` and an `lParam` of zero, and handing that
/// on enters the system's modal menu loop: every key after it is the menu's
/// until Alt is tapped again. A game that binds Alt-chords, or that a player
/// merely brushes Alt in, loses its keyboard. Found by EW, whose bindings
/// include Alt+R, Alt+T and Alt-click.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_bare_alt_tap_leaves_the_keyboard_with_the_window() {
    let mut session = Session::open();
    let window = session.window("alt tap");
    session.foreground(window);
    session.take_names();

    let mut sender = Sender::start();
    sender.send(&format!("key {}", scancode::ALT));
    sender.send(&format!("key {}", scancode::A));
    session.pump_until("the key after the Alt tap", |session| {
        session.keys().iter().any(|&(code, ..)| code == scancode::A)
    });

    let keys = session.keys();
    let pressed: Vec<u32> = keys
        .iter()
        .filter(|key| key.3 == ButtonState::Pressed)
        .map(|key| key.0)
        .collect();
    assert_eq!(
        pressed,
        vec![scancode::ALT, scancode::A],
        "the Alt tap and the key after it both reach the window; the sender said {:?}",
        sender.lines()
    );
}

/// **An unsided Control injected by virtual key holds Ctrl for the next key.**
/// Some automation tools and remote-input stacks send `VK_CONTROL` itself with
/// scan code 0, not `VK_LCONTROL` or a scan code; pikr's report was that
/// `Ctrl+V` sent that way reached the app as a plain `v`. The key after it has
/// to carry `CTRL`.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn an_unsided_control_sent_by_virtual_key_holds_ctrl_for_the_next_key() {
    /// `VK_CONTROL`, the unsided one.
    const VK_CONTROL: u32 = 0x11;

    let mut session = Session::open();
    let window = session.window("unsided");
    session.foreground(window);
    session.take_names();

    let mut sender = Sender::start();
    sender.send(&format!("vkdown {VK_CONTROL}"));
    sender.send(&format!("key {}", scancode::A));
    sender.send(&format!("vkup {VK_CONTROL}"));
    session.pump_until("the A release", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::Key {
                    scancode,
                    state: ButtonState::Released,
                    ..
                } if scancode.0 == scancode::A
            )
        })
    });
    let modifiers = session.events.iter().find_map(|event| match event {
        ShellEvent::Key {
            scancode,
            state: ButtonState::Pressed,
            modifiers,
            ..
        } if scancode.0 == scancode::A => Some(*modifiers),
        _ => None,
    });
    let modifiers = modifiers.unwrap_or_else(|| {
        panic!(
            "no A press; the shell raised {:?}, the sender said {:?}",
            session.take_names(),
            sender.lines()
        )
    });
    assert!(
        modifiers.contains(crcbl_shell::Modifiers::CTRL),
        "the A pressed under an unsided Control carries CTRL: {modifiers:?}; the sender said \
         {:?}",
        sender.lines()
    );
}

/// An extended key keeps its `E0` prefix, which is its identity rather than a
/// flag beside it.
///
/// `ArrowUp` and the numeric keypad's `8` send the same low byte, and only the
/// prefix tells them apart. Reading it out of a message the system built is the
/// thing this adds: the in-crate suite sets bit 24 of the `lParam` itself, which
/// asserts that this project agrees with this project.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn an_extended_key_typed_by_another_process_keeps_its_e0_prefix() {
    let mut session = Session::open();
    let window = session.window("extended");
    session.foreground(window);
    session.take_names();

    let mut sender = Sender::start();
    sender.send(&format!("key {:#x}", scancode::ARROW_UP));
    session.pump_until("the arrow key", |session| !session.keys().is_empty());

    let (code, key_code, _, state, _) = session.keys()[0];
    assert_eq!(
        code,
        scancode::ARROW_UP,
        "the extended prefix is part of the code, not a bit dropped on the way through; the \
         sender said {:?}",
        sender.lines()
    );
    assert_eq!(key_code, Some(KeyCode::ArrowUp));
    assert_eq!(state, ButtonState::Pressed);
    assert!(
        !session.names().contains(&"TextCommit"),
        "an arrow key moves a cursor; it is not a character in a text field: {:?}",
        session.names()
    );
}

/// The pointer's three event kinds, driven from outside this process.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_pointer_driven_by_another_process_moves_clicks_and_scrolls() {
    let mut session = Session::open();
    let window = session.window("pointer");
    session.foreground(window);

    // Parked with the seam's own warp rather than by injecting an absolute
    // move: `POINTER_WARP` is a capability this backend claims, the click below
    // has to land inside the client area, and only the shell knows where that
    // is. Drained afterwards, so the motion this parking produces cannot be
    // read as the motion the test is about.
    session
        .shell
        .warp_pointer(window, PhysicalPoint::new(100.0, 80.0))
        .expect("POINTER_WARP is claimed");
    session.pump_until("the pointer to park", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { .. }))
    });
    session.settle();
    session.events.clear();

    let mut sender = Sender::start();
    sender.send("move 12 9");
    session.pump_until("the injected motion", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { abs: Some(_), .. }))
    });
    let moved_to = session
        .events
        .iter()
        .rev()
        .find_map(|event| match event {
            ShellEvent::PointerMotion { abs: Some(at), .. } => Some(*at),
            _ => None,
        })
        .expect("just waited for it");
    // Not an exact landing: a relative move goes through the system's pointer
    // acceleration, so the distance is the system's business. The direction is
    // not, and a backend that transposed the coordinates would fail here.
    assert!(
        moved_to.x > 100.0 && moved_to.y > 80.0,
        "the pointer moved right and down from where it was parked, to {moved_to:?}; the cursor \
         is at {:?} on a desktop of {:?}",
        desktop::cursor_position(),
        desktop::virtual_screen()
    );

    session.events.clear();
    sender.send("click left");
    session.pump_until("the click", |session| {
        session
            .events
            .iter()
            .filter(|event| matches!(event, ShellEvent::Button { .. }))
            .count()
            >= 2
    });
    let buttons: Vec<_> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Button { button, state, .. } => Some((*button, *state)),
            _ => None,
        })
        .collect();
    assert_eq!(
        buttons,
        vec![
            (PointerButton::Left, ButtonState::Pressed),
            (PointerButton::Left, ButtonState::Released),
        ],
        "one click, two events: {:?}, sender said {:?}",
        session.names(),
        sender.lines()
    );

    session.events.clear();
    sender.send("wheel 1");
    session.pump_until("the wheel", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::Wheel { .. }))
    });
    let wheels: Vec<_> = session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Wheel { delta, .. } => Some(*delta),
            _ => None,
        })
        .collect();
    // The sender's notch is away from the user; the user's scroll-direction
    // setting decides which way it reaches every window, this one included.
    let reversed = desktop::wheel_reversed();
    let away = if reversed { -1.0 } else { 1.0 };
    assert_eq!(
        wheels,
        vec![ScrollDelta::Lines { x: 0.0, y: away }],
        "one notch is one line, and WHEEL_DELTA is not one (wheel reversed in Settings: \
         {reversed}): {:?}, sender said {:?}",
        session.names(),
        sender.lines()
    );
    assert!(
        !session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::Button { .. })),
        "a wheel notch is not a button press: {:?}",
        session.names()
    );

    // The cursor calls, which have no observable of their own through the seam
    // and are asserted to be accepted rather than to have an effect.
    session.shell.set_cursor(window, None).expect("hide");
    session
        .shell
        .set_cursor(window, Some(CursorIcon::Crosshair))
        .expect("shape");
}

/// A passthrough popup shown while the pointer is in its parent leaves the
/// parent's leave notification armed.
///
/// A tooltip is exactly this: the pointer rests on a bar, the bar opens a
/// passthrough popup beside it, and the pointer then leaves both. The bar has
/// to hear [`PointerFocus`](ShellEvent::PointerFocus) with `entered: false`,
/// or it never closes the tooltip. `TrackMouseEvent` is one-shot and showing
/// another window of the thread can cancel it, so this is the order that
/// catches a leave armed only on the entry.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_passthrough_popup_does_not_disarm_its_parents_pointer_leave() {
    let mut session = Session::open();
    let window = session.window("leave");
    session.foreground(window);
    popup_then_leave(
        &mut session,
        window,
        PhysicalPoint::new(300.0, 200.0),
        LogicalRect::new(LogicalPoint::new(20.0, 20.0), LogicalSize::new(60.0, 20.0)),
    );
}

/// The same with lyr's parent: a bar along the top of the screen, which is a
/// `Panel` that never takes the foreground, and a tooltip below one of its
/// modules.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_passthrough_popup_does_not_disarm_its_panels_pointer_leave() {
    let mut session = Session::open();
    let bar = session.window_with(&WindowDesc {
        title: "bar",
        app_id: "sh.kryptic.crcbl.e2e",
        size: LogicalSize::new(0.0, 30.0),
        role: WindowRole::Panel(PanelDesc {
            namespace: "bar",
            anchor: PanelAnchor::TOP | PanelAnchor::LEFT | PanelAnchor::RIGHT,
            ..PanelDesc::default()
        }),
        ..WindowDesc::default()
    });
    popup_then_leave(
        &mut session,
        bar,
        PhysicalPoint::new(310.0, 15.0),
        LogicalRect::new(LogicalPoint::new(280.0, 0.0), LogicalSize::new(60.0, 30.0)),
    );
}

/// Rests the pointer at `rest` in `parent`, opens a passthrough popup below
/// `anchor`, checks the parent was not left by that alone, then warps the
/// pointer to a corner of the primary screen outside both and waits for the
/// parent's leave.
fn popup_then_leave(
    session: &mut Session,
    parent: WindowId,
    rest: PhysicalPoint,
    anchor: LogicalRect,
) {
    /// How far inside the primary screen's corner the pointer is sent.
    const INSET: i32 = 20;

    session
        .shell
        .warp_pointer(parent, rest)
        .expect("POINTER_WARP is claimed");
    session.pump_until("the pointer to enter", |session| {
        session.events.iter().any(|event| {
            matches!(event, ShellEvent::PointerFocus { window: w, entered: true, .. } if *w == parent)
        })
    });
    session.settle();

    let popup = session.window_with(&WindowDesc {
        title: "tooltip",
        app_id: "sh.kryptic.crcbl.e2e",
        size: LogicalSize::new(120.0, 40.0),
        role: WindowRole::Popup(PopupDesc {
            parent,
            anchor,
            placement: PopupPlacement::Below,
            input: PopupInput::Passthrough,
        }),
        ..WindowDesc::default()
    });
    session.settle();
    assert!(
        !session.events.iter().any(|event| matches!(
            event,
            ShellEvent::PointerFocus { window: w, entered: false, .. } if *w == parent
        )),
        "the pointer has not moved, so it has not left: {:?}",
        session.events
    );
    session.events.clear();

    // A corner of the primary screen outside both windows, as a point in the
    // parent's client coordinates, which is what the warp takes.
    let (width, height) = desktop::primary_screen();
    let shown_parent = desktop::window_rect(session.hwnd(parent));
    let shown = desktop::window_rect(session.hwnd(popup));
    let inside = |rect: &desktop::Rect, x: i32, y: i32| {
        (rect.left..rect.right).contains(&x) && (rect.top..rect.bottom).contains(&y)
    };
    let (x, y) = [
        (INSET, INSET),
        (width - INSET, INSET),
        (INSET, height - INSET),
        (width - INSET, height - INSET),
    ]
    .into_iter()
    .find(|&(x, y)| !inside(&shown_parent, x, y) && !inside(&shown, x, y))
    .expect("the windows do not cover every corner of the primary screen");
    let origin = desktop::client_to_screen(session.hwnd(parent), 0, 0);
    session
        .shell
        .warp_pointer(
            parent,
            PhysicalPoint::new(f64::from(x - origin.x), f64::from(y - origin.y)),
        )
        .expect("POINTER_WARP is claimed");
    session.pump_until("the pointer to leave the parent", |session| {
        session.events.iter().any(|event| {
            matches!(event, ShellEvent::PointerFocus { window: w, entered: false, .. } if *w == parent)
        })
    });
}

/// A frame is answered at the next pump, once however many requests shared
/// it, a wait does not sleep while it is due, and a window destroyed first is
/// not answered at all.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_frame_is_answered_at_the_next_pump() {
    /// Far longer than a wait with nothing to sleep through takes.
    const LONG_WAIT: Duration = Duration::from_secs(30);

    let mut session = Session::open();
    assert!(
        !session.shell.caps().contains(ShellCaps::FRAME_CALLBACK),
        "nothing in a plain HWND's messages paces presents"
    );
    let window = session.window("frame");
    let frames = |events: &[ShellEvent], of: WindowId| {
        events
            .iter()
            .filter(|event| matches!(event, ShellEvent::FrameReady { window } if *window == of))
            .count()
    };
    session.pump();
    session.take_names();
    session.shell.request_frame(window).expect("a frame");
    session.shell.request_frame(window).expect("the same frame");
    let start = Instant::now();
    session.shell.wait_events(Some(LONG_WAIT));
    assert!(
        start.elapsed() < LONG_WAIT / 2,
        "slept {:?} with a frame due",
        start.elapsed()
    );
    session.pump();
    assert_eq!(frames(&session.events, window), 1, "{:?}", session.names());
    session.take_names();
    session.pump();
    assert_eq!(frames(&session.events, window), 0, "nothing asked again");

    session.shell.request_frame(window).expect("a frame");
    session.shell.destroy_window(window).expect("destroy");
    session.pump();
    assert_eq!(frames(&session.events, window), 0, "{:?}", session.names());
    assert!(matches!(
        session.shell.request_frame(window),
        Err(ShellError::InvalidWindow { .. })
    ));
}

/// The pointer outside an input region goes to the window beneath, which on
/// Win32 is any process's, and a captioned window keeps its frame, rebuilt
/// when the window grows.
///
/// The judge is `WindowFromPoint`, the system's own hit test, which honours a
/// window region before any window procedure is asked: a window that still
/// answered for the excluded half would be the window a click there reached.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn the_pointer_outside_an_input_region_reaches_the_window_beneath() {
    /// How far the window is grown from outside, so the caption reaches past
    /// the frame the region was first built against.
    const GROWTH: i32 = 200;

    let mut session = Session::open();
    assert!(
        session.shell.caps().contains(ShellCaps::INPUT_REGION),
        "a window region is what this backend claims"
    );
    let window = session.window("input region");
    session.foreground(window);
    let hwnd = session.hwnd(window);
    let client = desktop::client_rect(hwnd);
    let (width, height) = (client.width(), client.height());
    let half = width / 2;
    let region = [PhysicalRect::new(
        half,
        0,
        u32::try_from(width - half).expect("a client area is not negative"),
        u32::try_from(height).expect("a client area is not negative"),
    )];
    session
        .shell
        .set_input_region(window, Some(&region))
        .expect("set_input_region");
    session.settle();
    let at = |x: i32, y: i32| desktop::window_at(desktop::client_to_screen(hwnd, x, y));
    assert_eq!(at(half + half / 2, height / 2), hwnd, "inside the region");
    let beneath = at(half / 2, height / 2);
    assert_ne!(
        beneath,
        hwnd,
        "outside the region the hit test went to {}",
        desktop::describe(beneath)
    );

    // The title bar, which is outside the client area and so outside every
    // rectangle given, is kept.
    let caption = |hwnd: desktop::Handle, x: i32| {
        let outer = desktop::window_rect(hwnd);
        let origin = desktop::client_to_screen(hwnd, 0, 0);
        desktop::Point {
            x,
            y: (outer.top + origin.y) / 2,
        }
    };
    let outer = desktop::window_rect(hwnd);
    let left_of_caption = caption(hwnd, outer.left + outer.width() / 4);
    assert_eq!(
        desktop::window_at(left_of_caption),
        hwnd,
        "the caption at {left_of_caption:?} went to {}",
        desktop::describe(desktop::window_at(left_of_caption))
    );

    session.take_names();
    desktop::resize(hwnd, outer.width() + GROWTH, outer.height());
    session.pump_until("the resize", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::Resized { .. }))
    });
    let grown = caption(hwnd, outer.right + GROWTH / 2);
    assert_eq!(
        desktop::window_at(grown),
        hwnd,
        "the caption the window grew, at {grown:?}, went to {}: the region was not rebuilt \
         around the new frame",
        desktop::describe(desktop::window_at(grown))
    );

    // Borderless and back: the client size returns unchanged, so only the mode
    // change itself can put the frame back into the region.
    session
        .shell
        .set_mode(window, DisplayMode::Borderless { monitor: None })
        .expect("set_mode");
    session.pump_until("the borderless configuration", |session| {
        session
            .shell
            .window_state(window)
            .is_ok_and(|state| state.mode_request_honoured())
    });
    session
        .shell
        .set_mode(window, DisplayMode::Windowed)
        .expect("set_mode");
    session.pump_until("the windowed configuration", |session| {
        session
            .shell
            .window_state(window)
            .is_ok_and(|state| state.effective_mode() == Some(DisplayMode::Windowed))
    });
    let restored = desktop::window_rect(hwnd);
    let back = caption(hwnd, restored.left + restored.width() / 4);
    assert_eq!(
        desktop::window_at(back),
        hwnd,
        "the caption back from borderless, at {back:?}, went to {}: the region was not \
         rebuilt for the returning frame",
        desktop::describe(desktop::window_at(back))
    );

    session
        .shell
        .set_input_region(window, None)
        .expect("the whole window back");
    assert_eq!(at(half / 2, height / 2), hwnd, "the whole window again");
}

/// Both thumb buttons, clicked from another process, arrive as the buttons
/// they are.
///
/// They share one message pair, `WM_XBUTTONDOWN`/`WM_XBUTTONUP`, and are told
/// apart only by the high word of `wParam`, so a backend that read the wrong
/// half or swapped the two ids reports every thumb click as the same button, or
/// as the other one. The hands-on check could only ask a person for Back; this
/// is the one place Forward is pressed at all.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn the_back_and_forward_buttons_clicked_by_another_process_are_told_apart() {
    let mut session = Session::open();
    let window = session.window("thumb buttons");
    session.foreground(window);
    // Parked inside the client area, as for the other clicks: an X button
    // message goes to the window under the cursor.
    session
        .shell
        .warp_pointer(window, PhysicalPoint::new(100.0, 80.0))
        .expect("POINTER_WARP is claimed");
    session.settle();
    session.events.clear();

    let mut sender = Sender::start();
    sender.send("click back");
    sender.send("click forward");
    session.pump_until("both thumb clicks", |session| buttons(session).len() >= 4);
    let clicked: Vec<_> = buttons(&session)
        .into_iter()
        .map(|(button, state, _)| (button, state))
        .collect();
    assert_eq!(
        clicked,
        vec![
            (PointerButton::Back, ButtonState::Pressed),
            (PointerButton::Back, ButtonState::Released),
            (PointerButton::Forward, ButtonState::Pressed),
            (PointerButton::Forward, ButtonState::Released),
        ],
        "XBUTTON1 is Back and XBUTTON2 is Forward: {:?}, sender said {:?}",
        session.names(),
        sender.lines()
    );
}

/// Every touch event delivered so far, flattened for assertion.
fn touches(session: &Session) -> Vec<(ContactId, TouchPhase, PhysicalPoint)> {
    session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Touch {
                contact,
                phase,
                position,
                ..
            } => Some((*contact, *phase, *position)),
            _ => None,
        })
        .collect()
}

/// Every button edge delivered so far, with where it was.
fn buttons(session: &Session) -> Vec<(PointerButton, ButtonState, Option<PhysicalPoint>)> {
    session
        .events
        .iter()
        .filter_map(|event| match event {
            ShellEvent::Button {
                button,
                state,
                position,
                ..
            } => Some((*button, *state, *position)),
            _ => None,
        })
        .collect()
}

/// Sends a `touch` command aimed at a client point of `window`.
fn touch_at(session: &Session, sender: &mut Sender, verb: &str, window: WindowId, x: i32, y: i32) {
    let at = desktop::client_to_screen(session.hwnd(window), x, y);
    sender.send(&format!("touch {verb} {} {}", at.x, at.y));
}

/// One finger, injected from another process, is one contact from landing to
/// lifting, and it also drives the pointer.
///
/// # What this settles
///
/// `InjectTouchInput` needs no touchscreen, which is what makes this runnable
/// on a desktop nobody can touch. The backlog could not say whether the CI
/// runner allows it; a pass on a machine with no digitizer is the answer for
/// the API, and `win32-e2e` running this is the answer for the runner.
///
/// # The emulated pointer is Windows', not this backend's
///
/// [`ShellEvent::Touch`] obliges a backend that reports touch to also report the
/// primary contact as pointer motion and buttons. This backend does not write
/// that emulation: it passes every `WM_POINTER*` on to `DefWindowProc`, which
/// synthesizes the legacy mouse messages the ordinary arms already record. The
/// button assertions are what prove the pass-through happened.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_finger_touched_by_another_process_is_one_contact_and_drives_the_pointer() {
    let mut session = Session::open();
    let window = session.window("touch");
    session.foreground(window);
    session.settle();
    session.events.clear();

    let mut sender = Sender::start();
    touch_at(&session, &mut sender, "down 0", window, 100, 80);
    touch_at(&session, &mut sender, "move 0", window, 140, 110);
    sender.send("touch up 0");
    session.pump_until("the finger to lift", |session| {
        touches(session)
            .iter()
            .any(|&(_, phase, _)| phase.ends_contact())
    });
    // The emulated release can trail the contact's own end by a message or two.
    session.settle();

    let contacts = touches(&session);
    let (first, _, landed) = *contacts.first().expect("just waited for it");
    let (_, last_phase, lifted) = *contacts.last().expect("just waited for it");
    assert!(
        contacts.iter().all(|&(contact, _, _)| contact == first),
        "one finger is one contact: {contacts:?}"
    );
    assert_eq!(contacts[0].1, TouchPhase::Began, "{contacts:?}");
    assert_eq!(last_phase, TouchPhase::Ended, "{contacts:?}");
    assert!(
        contacts[1..contacts.len() - 1]
            .iter()
            .all(|&(_, phase, _)| phase == TouchPhase::Moved),
        "only moves between landing and lifting: {contacts:?}"
    );
    assert_eq!(
        landed,
        PhysicalPoint::new(100.0, 80.0),
        "the finger landed on the client pixel it was aimed at, so the screen-to-client \
         conversion ran: {contacts:?}; the sender said {:?}",
        sender.lines()
    );
    assert_eq!(lifted, PhysicalPoint::new(140.0, 110.0), "{contacts:?}");

    let left: Vec<_> = buttons(&session)
        .into_iter()
        .filter(|&(button, _, _)| button == PointerButton::Left)
        .map(|(_, state, _)| state)
        .collect();
    assert_eq!(
        left,
        vec![ButtonState::Pressed, ButtonState::Released],
        "the primary contact is also a left click, which DefWindowProc synthesizes only if the \
         pointer messages reach it; the events were {:?}",
        session.names()
    );
}

/// A second finger down at the same time is its own contact, and moves no
/// pointer.
///
/// The seam's reason for [`ShellEvent::Touch`] existing at all: a game reading
/// two thumbs needs two identities, and a second finger reported through the
/// pointer would be the first one teleporting.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn a_second_finger_is_its_own_contact_and_moves_no_pointer() {
    let mut session = Session::open();
    let window = session.window("two fingers");
    session.foreground(window);
    session.settle();
    session.events.clear();

    let mut sender = Sender::start();
    touch_at(&session, &mut sender, "down 0", window, 60, 60);
    touch_at(&session, &mut sender, "down 1", window, 300, 200);
    touch_at(&session, &mut sender, "move 1", window, 320, 220);
    sender.send("touch up 1");
    sender.send("touch up 0");
    session.pump_until("both fingers to lift", |session| {
        touches(session)
            .iter()
            .filter(|&&(_, phase, _)| phase.ends_contact())
            .count()
            >= 2
    });
    session.settle();

    let contacts = touches(&session);
    let first = contacts[0].0;
    let second = contacts
        .iter()
        .map(|&(contact, _, _)| contact)
        .find(|&contact| contact != first)
        .unwrap_or_else(|| panic!("two fingers are two contacts: {contacts:?}"));
    let of = |wanted: ContactId| -> Vec<(TouchPhase, PhysicalPoint)> {
        contacts
            .iter()
            .filter(|&&(contact, _, _)| contact == wanted)
            .map(|&(_, phase, position)| (phase, position))
            .collect()
    };
    let first_path = of(first);
    let second_path = of(second);
    assert_eq!(
        first_path.first().map(|&(phase, _)| phase),
        Some(TouchPhase::Began)
    );
    assert_eq!(
        first_path.last().map(|&(phase, _)| phase),
        Some(TouchPhase::Ended)
    );
    // Repeated in every frame while the other finger moves, and never moved.
    assert!(
        first_path
            .iter()
            .all(|&(_, position)| position == PhysicalPoint::new(60.0, 60.0)),
        "the finger that held still stayed where it landed: {first_path:?}"
    );
    assert_eq!(
        second_path.first(),
        Some(&(TouchPhase::Began, PhysicalPoint::new(300.0, 200.0)))
    );
    assert_eq!(
        second_path.last(),
        Some(&(TouchPhase::Ended, PhysicalPoint::new(320.0, 220.0))),
        "{second_path:?}"
    );

    // Given the second finger, `DefWindowProc` read the pair as a pinch and
    // synthesized a Ctrl press and release: a key nobody pressed, on whatever
    // the game bound to Ctrl. The backend keeps secondary contacts away from it.
    let keys = session.keys();
    assert!(
        keys.is_empty(),
        "two fingers type nothing; the keys delivered were {keys:?}"
    );

    // Only the primary contact is emulated: one click, where the first finger
    // was, and nothing anywhere near the second one.
    let clicks = buttons(&session);
    assert_eq!(
        clicks
            .iter()
            .map(|&(button, state, _)| (button, state))
            .collect::<Vec<_>>(),
        vec![
            (PointerButton::Left, ButtonState::Pressed),
            (PointerButton::Left, ButtonState::Released),
        ],
        "only the first finger is a mouse: {clicks:?}; the events were {:#?}",
        session
            .events
            .iter()
            .filter(|event| !matches!(event, ShellEvent::Touch { .. }))
            .collect::<Vec<_>>()
    );
}

/// Injected motion arrives as **raw**, unaccelerated relative motion — the thing
/// a first-person camera reads.
///
/// `WM_INPUT` is the one part of this backend that no in-crate test can reach:
/// a raw report needs an `HRAWINPUT` that only the system can produce, so
/// `input::read_raw_mouse` and the `RIM_TYPE_MOUSE` check have never run. That
/// is what this closes, and it is the assertion here most likely to be answered
/// by the runner rather than by the backend — if `SendInput` does not feed the
/// raw input stack on a `windows-latest` image, the failure below is a finding
/// about the runner.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn injected_motion_arrives_as_raw_relative_motion_for_mouselook() {
    let mut session = Session::open();
    assert!(session.shell.caps().has_mouselook());
    let window = session.window("mouselook");
    session.foreground(window);
    session
        .shell
        .warp_pointer(window, PhysicalPoint::new(100.0, 80.0))
        .expect("POINTER_WARP is claimed");
    session.settle();
    session.events.clear();

    let mut sender = Sender::start();
    sender.send("move 20 15");
    session.pump_until("raw motion", |session| {
        session.events.iter().any(|event| {
            matches!(
                event,
                ShellEvent::PointerMotion {
                    raw_delta: Some(_),
                    ..
                }
            )
        })
    });
    let (dx, dy) = session
        .events
        .iter()
        .find_map(|event| match event {
            ShellEvent::PointerMotion {
                raw_delta: Some(delta),
                ..
            } => Some(*delta),
            _ => None,
        })
        .expect("just waited for it");
    assert!(
        dx > 0.0 && dy > 0.0,
        "the pointer moved right and down: ({dx}, {dy}); the sender said {:?}",
        sender.lines()
    );

    // Locking suppresses the absolute position, which is what
    // `PointerMotion::abs` documents for that mode — and the reason a camera can
    // read `raw_delta` without a position that has stopped meaning anything.
    session
        .shell
        .set_pointer_mode(window, PointerMode::Locked)
        .expect("POINTER_LOCK is claimed");
    session.events.clear();
    sender.send("move 9 7");
    session.pump_until("motion while locked", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { .. }))
    });
    for event in &session.events {
        if let ShellEvent::PointerMotion { abs, .. } = event {
            assert_eq!(*abs, None, "a locked pointer has no meaningful position");
        }
    }
    session
        .shell
        .set_pointer_mode(window, PointerMode::Free)
        .expect("unlock");
}

/// A desktop pixel as the normalized `0..=65535` coordinate a
/// `MOUSEEVENTF_ABSOLUTE` move over the primary monitor takes.
///
/// Rounded to the nearest unit rather than truncated, so the pixel the system
/// maps it back to is the one asked for.
fn normalized(pixel: i32, extent: i32) -> i32 {
    const RANGE: i64 = 65_536;
    let scaled = (i64::from(pixel) * RANGE + i64::from(extent) / 2) / i64::from(extent);
    i32::try_from(scaled.clamp(0, RANGE - 1)).expect("clamped into the normalized range")
}

/// An **absolute** raw report — what a remote-desktop session or a tablet
/// sends — is differenced into relative motion rather than read as a delta.
///
/// Read as a delta, the first absolute report moves a first-person camera by
/// tens of thousands of pixels; `pointer::RawMotion` is what stops that, and
/// until this test no absolute report had ever reached it.
///
/// Two moves, and each one says something the other cannot. The first report
/// of an absolute run has nothing to subtract from, so it must produce **no**
/// raw delta at all — which is also what shows the report arrived absolute: had
/// the system turned the injected move into a relative one, the first move
/// would already be a delta. The second must be the distance between the two
/// points, in pixels, not in normalized units.
#[test]
#[ignore = "needs a Windows desktop; run tests/run-win32-e2e.ps1"]
fn an_injected_absolute_move_is_differenced_into_raw_motion() {
    /// The two client points the moves land on, and so the delta between them.
    const FROM: (i32, i32) = (90, 70);
    const TO: (i32, i32) = (150, 110);
    /// How far the landing may be off, in pixels, from the rounding of a
    /// normalized coordinate each way.
    const SLACK: f64 = 2.0;

    let mut session = Session::open();
    let window = session.window("absolute");
    session.foreground(window);
    session
        .shell
        .warp_pointer(window, PhysicalPoint::new(100.0, 80.0))
        .expect("POINTER_WARP is claimed");
    session.settle();
    session.events.clear();

    let hwnd = session.hwnd(window);
    let (width, height) = desktop::primary_screen();
    let aim = |(x, y): (i32, i32)| {
        let at = desktop::client_to_screen(hwnd, x, y);
        format!(
            "abs {} {}",
            normalized(at.x, width),
            normalized(at.y, height)
        )
    };
    let raw_deltas = |session: &Session| -> Vec<(f64, f64)> {
        session
            .events
            .iter()
            .filter_map(|event| match event {
                ShellEvent::PointerMotion {
                    raw_delta: Some(delta),
                    ..
                } => Some(*delta),
                _ => None,
            })
            .collect()
    };

    let mut sender = Sender::start();
    sender.send(&aim(FROM));
    session.pump_until("the pointer to follow the first absolute move", |session| {
        session
            .events
            .iter()
            .any(|event| matches!(event, ShellEvent::PointerMotion { .. }))
    });
    session.settle();
    let landed = session.events.iter().rev().find_map(|event| match event {
        ShellEvent::PointerMotion { abs: Some(at), .. } => Some(*at),
        _ => None,
    });
    assert!(
        landed.is_some_and(|at| (at.x - f64::from(FROM.0)).abs() <= SLACK
            && (at.y - f64::from(FROM.1)).abs() <= SLACK),
        "the absolute move put the pointer on the client point {FROM:?} it was aimed at, not \
         {landed:?}; the sender said {:?}",
        sender.lines()
    );
    assert_eq!(
        raw_deltas(&session),
        vec![],
        "the first absolute report has nothing to difference against, so it moves the pointer \
         and reports no raw motion; a delta here means the report arrived relative, or was read \
         as a delta. The events were {:?}, the sender said {:?}",
        session.names(),
        sender.lines()
    );

    session.events.clear();
    sender.send(&aim(TO));
    session.pump_until("raw motion from the second absolute move", |session| {
        !raw_deltas(session).is_empty()
    });
    session.settle();
    let deltas = raw_deltas(&session);
    let (dx, dy) = (f64::from(TO.0 - FROM.0), f64::from(TO.1 - FROM.1));
    assert!(
        deltas.len() == 1 && (deltas[0].0 - dx).abs() <= SLACK && (deltas[0].1 - dy).abs() <= SLACK,
        "one report, differenced into the ({dx}, {dy}) pixels between the two points: {deltas:?} \
         on a primary monitor of {width}x{height}; the sender said {:?}",
        sender.lines()
    );
}
