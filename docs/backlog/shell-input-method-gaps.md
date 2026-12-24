# Input methods: bugs, X11 client and unverified paths

2026-10-16

- **AppKit reports a key the input method consumes** as `ShellEvent::Key`,
  against its contract (Win32 drops them). Hold the key edge until
  `interpretKeyEvents:` returns, drop it where `marked()` was or becomes
  non-zero, and drop the matching release. Only CI's `macos` job runs AppKit.
- **X11 has no input-method client** (XIM, or IBus and Fcitx over D-Bus), so
  `TEXT_IME` is clear there. Large.
- A game's own text entry (`HostedGame::text_event`) cannot ask for the input
  method through the engine.
- No pre-edit during a compose sequence; no surrounding text, so
  `delete_surrounding_text` is ignored; content types are only normal, password
  and PIN.
- Untested: losing the keyboard mid-sequence, the cursor rectangle reaching a
  Wayland input method, and Win32's `RawEvent::Commit` arm on a push (only the
  weekly IME job).
- **AppKit against a real input method is unverified** (restriction handling,
  pre-edit, candidate window). Several `appkit_session` mutants were never run
  (`allow_input_methods`, `composing.report`, `first_rect`,
  `refresh_secure_input`, `set_marked_text`).
- **The Win32 input method is run against the Japanese IME only** (the weekly
  `win32-ime` job): no Chinese or Korean one, no check of the candidate list's
  placement or of a partial commit that keeps composing. Whether
  `desktop::ThreadLocalInput` is still needed, and why the test never passed on
  the RX 7900 XTX desktop, are unexplained.
