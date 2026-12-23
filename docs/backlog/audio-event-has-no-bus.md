# `AudioEvent` is sent by nobody and carries no bus

2026-08-28

**No sound travels as a server event.** `crcbl_audio::event::AudioEvent`, the
wire form, is round-trip tested and no app or engine crate sends or receives
one: every sounding sample raises its cues client-side. The design places
replicated sounds against the client's listener, and the competitive mode
(quantised ear parameters, not positions) depends on this path.

The six buses are built; `AudioEvent`'s 28-byte wire form (`WIRE_SIZE`) does not
name one. Deriving it from the sound id is wrong, since one sound belongs to
different buses in different places, so it is a versioned wire change with both
round-trip tests moving.

The missing master limiter is in [mixer gaps](audio-mixer-gaps.md).
