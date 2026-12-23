# `crcbl-error`: compile gaps against `thiserror`

2026-11-28

No error type here hits these; each is a compile error or a missing warning,
never different output.

- `x=-1` or a turbofish `name = value` argument beside `{0}` is refused as
  ambiguous (`fmt.rs`'s `scan`).
- A `Box<Path>` or `Cow<Path>` field in a bare `{0}`, and a
  `Box<dyn Error + Send + Sync>` source or transparent field, fail to compile.
- `#[error("{self}")]` gets no recursion warning and overflows at run time.
- A refused attribute brings extra "doesn't implement Display" errors, since no
  fallback impl is written.
