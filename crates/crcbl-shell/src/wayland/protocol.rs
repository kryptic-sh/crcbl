//! The generated protocol layer.
//!
//! Produced by `crcbl-wl-scanner` from the XML in
//! `crates/crcbl-shell/wayland-protocols/`; see `build.rs`. The file is
//! `include!`d rather than checked in so that a protocol update is a one-file
//! change with no chance of the committed Rust drifting from the XML it claims
//! to come from.
//!
//! Layout of what lands here:
//!
//! ```text
//! protocol::wayland::wl_surface::{INTERFACE, REQ_COMMIT, commit, Event, decode_event}
//! protocol::xdg_shell::xdg_toplevel::{INTERFACE, set_title, state::FULLSCREEN, …}
//! ```
//!
//! Every request wrapper is `unsafe` and marshals through
//! [`ffi::marshal`](super::ffi::marshal); every event decoder is `unsafe` and
//! borrows from libwayland's closure storage for the duration of the dispatch
//! call. See `crcbl-wl-scanner`'s docs for the shape and the tests that pin the
//! signature strings and type tables.

#![expect(
    dead_code,
    reason = "the generator emits every interface in every vendored XML, and \
              the backend uses only part of them"
)]
// Event variants are upstream's names, which the generator does not rename:
// `zwp_tablet_seat_v2`'s are `tablet_added`, `tool_added` and `pad_added`.
// `expect` rather than `allow`, so dropping the tablet XML says so here.
#![expect(
    clippy::enum_variant_names,
    reason = "generated from upstream protocol XML"
)]

include!(concat!(env!("OUT_DIR"), "/wayland_protocol.rs"));
