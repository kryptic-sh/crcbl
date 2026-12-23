# A browser cannot copy or paste

2026-09-24

The web shell answers `Unsupported` to `clipboard_offer` and `clipboard_request`
(`crates/crcbl-shell/src/web/mod.rs`), so the console's Ctrl+V prints a refusal
(the gate asserts it) and a UI text field shows `:refused`.

Options: the browser's clipboard (`navigator.clipboard`, permission-gated, in a
secure context, called from the keydown's gesture and resolved into
`ShellEvent::ClipboardData`; first find out whether a headless CI browser can be
granted it); or an in-process clipboard, which copies and pastes within one page
only.
