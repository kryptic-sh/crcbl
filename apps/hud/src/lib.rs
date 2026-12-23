//! hud — the UI system's living fixture.
//!
//! A game-style HUD with no game behind it: health and mana bars, a minimap
//! frame, an ability row with cooldown states, a wave banner and a damage
//! ticker, all of it driven by a scripted ticker on the server. The vitals
//! panel, the minimap frame and the wave banner are a `crcbl_ui::tree` styled
//! by `assets/hud.css` ([`styled`]), which `--styles` makes editable while the
//! run is live ([`sheet`]); the ability row and the ticker are still the draw
//! list's primitives ([`page`]).
//!
//! # Why it exists
//!
//! Every other sample proves the engine can host a game. This one proves the
//! engine's **UI** can be dogfooded: it is the fixture the UI system is
//! developed against, and it starts the moment the UI core exists rather than
//! waiting for the styling work that finishes it. See
//! [`docs/plan/sample/04-hud.md`](https://github.com/kryptic-sh/crcbl/blob/main/docs/plan/sample/04-hud.md).
//!
//! What is here is that document's **milestone 1**: "P4 skeleton — HUD page with
//! the slice-1 primitives (blocks, spans, text, bars)" — and the first of P10:
//! a stylesheet, restyled live. What is deliberately not here is the rest the
//! document files under P10 — the two themes and the runtime switcher, the
//! widget gallery, the UI inspector, the ability row's and ticker's port onto
//! the tree, and the per-theme golden frames. `docs/plan/sample/04-hud.md`
//! records each one.
//!
//! # It is a real client/server sample
//!
//! `docs/plan/sample/00-samples-overview.md` rule 2 has no exemption for a UI
//! demo, and this sample takes none: the ticker is a [`crcbl::ecs::GameModule`]
//! the authoritative server owns, stepped on the fixed timestep, with a client
//! on the other end of an `InMemoryTransport`. See [`game`].
//!
//! # And it draws no sprite art
//!
//! **Exempt from sample rule 11**, by name, in both the rules and this sample's
//! own doc: its subject *is* the widget system, and a `.crpix` sheet in front of
//! it would be showing something other than what it exists to show. There is no
//! `build.rs` here and no bake step. Rule 4's debug panel still applies, and
//! here it is the dogfood case — see [`app::Hud`]'s `debug_sections`.
//!
//! # Two front ends, one loop
//!
//! Like every other sample, this is a library because it has to be reachable
//! from two places that share nothing else: `src/main.rs` for the native binary,
//! and `src/web.rs` — compiled only on `wasm32`, which is why it is not linked
//! on a host build — for a browser driven from `requestAnimationFrame`.
//! Everything below them is shared verbatim, which for this sample includes the
//! part that makes it worth publishing: the demo takes **no input at all**, so
//! what the page shows is the ticker and the widget system and nothing a visitor
//! did.

pub mod app;
mod args;
pub mod game;
mod gpu;
pub mod menu;
pub mod page;
pub mod sheet;
pub mod styled;

#[cfg(target_arch = "wasm32")]
pub mod web;

pub use app::{Hud, HudError, Loop, PendingLoop, Summary, run, start, with_shell};
pub use args::{Invocation, Options, USAGE, parse};
pub use game::{
    ABILITIES, ABILITY_COUNT, AbilitySpec, AbilityView, DAMAGE_LANES, DAMAGE_LIFETIME,
    DEFAULT_SEED, DEFAULT_TICK_HZ, Damage, DamageView, Game, GameError, HEALTH_FLOOR, HEALTH_MAX,
    HEARTBEAT_TICKS, HudStats, MANA_MAX, RenderState, WAVE_TICKS,
};
pub use menu::{MenuKind, Menus};
pub use page::PageStats;
