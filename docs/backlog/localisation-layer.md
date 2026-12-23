# No localisation layer

2026-10-30

No string tables, OS locale query, or plural or number formatting; engine
strings are hard-coded English (`crcbl::engine::menu::pause_items`). No
platform's locale is read; only compose tables look at it. P1 for any game sold
outside one language market.

Builds on `crcbl_input::hint::HintLabels` (a per-string override seam),
crcbl-ui's shaping, bidi and fallback, and a `language` setting in
`crcbl-store`. The string-table choice is in
[dependency calls](dependency-calls.md).
