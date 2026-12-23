# `AudioEvent` carries no bus

2026-08-28

The six buses are built; `AudioEvent`'s 28-byte wire form (`WIRE_SIZE`) does not
name one. Deriving it from the sound id is wrong, since one sound belongs to
different buses in different places, so it is a versioned wire change with both
round-trip tests moving. Nothing sends an `AudioEvent` yet.

The missing master limiter, which buses make easier to need, is under _The mixer
limiter_ in `docs/backlog.md`.
