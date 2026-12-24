//! The component registry: what a tool needs to know to open a scene it did not
//! write.
//!
//! A `.scn/` chunk file holds one system's component array, and reading it
//! needs the **type** its rows are of —
//! [`chunk_of::<T>`](crcbl_scene::scn::chunk_of) is bounded on it. So a tool
//! that opens a scene has to be told, per manifest entry, what that entry is
//! made of. The editor's first slice (`docs/notes/editor.md`) told
//! `apps/editor` by hand, in a module with one entry and a dependency on the
//! game that owned it; this is that module generalised, and the arrow it
//! replaces is gone.
//!
//! ```text
//!     a game ──▶ Registry::register::<Brick>("bricks")
//!                     │
//!                     ├── codecs()          the chunk file, read and written,
//!                     │                     every row held to Brick's Validate
//!                     ├── validate()        the same rule, for an edit
//!                     ├── register_systems  the System<Brick> a load spawns into
//!                     ├── component()       &mut dyn Reflect, for an edit
//!                     ├── placement()       a turned box, for a collider, an
//!                     │                     instance and a bounds box
//!                     └── default_row()     a new Brick's row, for a tool
//!                                           attaching one to an entity
//!
//!     a game ──▶ Registry::group("breakout", |registry| …)
//!                     │
//!                     └── group_of()        which game registered a system, for
//!                                           a tool listing them
//!
//!     a game ──▶ Registry::module("bricks", start)
//!                     │
//!                     └── modules()         a fresh GameModule per play, built
//!                                           from the scene's files, for a tool
//!                                           that runs the scene
//!
//!     a game ──▶ Registry::register_runtime::<Ball>("balls")
//!                     │
//!                     ├── placement()       where a thing its module spawned
//!                     └── runtime_entities()  stands, for a tool to draw it
//!
//!     a game ──▶ Registry::play_controls("bricks", CONTROLS)
//!                     │
//!                     └── encode_play()     a person's action as the game's
//!                                           command bytes, and the run's
//!                                           numbers — see `PlayControls`
//! ```
//!
//! # One call registers every half, which is why they cannot drift
//!
//! [`Registry::register`] takes **one** type parameter and produces every half
//! at once. There is no way to register a codec and forget the system, or to
//! register a system the editor cannot reach a component of: the halves are
//! monomorphised from one `T` at one call site, and a type that cannot answer
//! all of them does not compile. That is the failure this module exists to remove —
//! "not registered" arriving as "nothing to edit" — closed at compile time
//! rather than detected at run time.
//!
//! The same holds for a component's rule over its values ([`Validate`]): the
//! codec that reads a row, the check an edit runs and the report a save makes
//! are monomorphised from one `T` through one function, so a load cannot
//! refuse what an edit lets through.
//!
//! What is left for run time is the other direction: a scene whose manifest
//! names a system **nobody registered**. [`Scene::load`](crcbl_scene::scn::Scene::load)
//! already refuses that by name
//! ([`ScnError::NoCodec`]), and because
//! [`Registry::codecs`] is the whole registry there is no way to hand it a
//! shorter list than the one the systems were registered from.
//!
//! # Where this lives, and why it is here rather than lower down
//!
//! It needs three crates at once: [`crcbl_ecs`] for the `World` and the
//! `System<T>`, [`crcbl_scene::scn`] for the codec, and [`crcbl_reflect`] for
//! the accessor. Every candidate below the umbrella would have to gain an arrow
//! it should not have:
//!
//! * **`crcbl-scene`** would gain `crcbl-reflect`. Both crates' docs say that
//!   arrow is deliberately absent — `crates/crcbl-reflect/src/lib.rs`'s "the
//!   arrow between them is deliberately absent: nothing here depends on
//!   `crcbl-scene`, and `crcbl-scene` does not depend on this" — and it would
//!   put a panel's display names and slider ranges in the crate a shipped game
//!   links to read its level.
//! * **`crcbl-ecs`** would gain `crcbl-scene`, which is a cycle: that crate
//!   already depends on this one. `crates/crcbl-scene/src/scn.rs` makes the
//!   same argument from the other side about `serde` — "the entity crate, whose
//!   dependency list is `crcbl-core` and nothing else".
//! * **A new crate** would be correct and would cost the workspace members, the
//!   dependency and licence gates, the docs jobs and the wasm legs — for a type
//!   whose every consumer already takes this umbrella.
//!
//! So it is a module of the facade, behind the same feature that re-exports the
//! scene format — `scn` or `scene`, either of which brings [`crcbl_scene`] in,
//! and without which there is no [`chunk_ruled`] to build an entry from. A game
//! registers its components with the crate it already depends on, and so does
//! the tool.
//!
//! # What this is not
//!
//! * **Not a type registry.** Nothing here constructs a component, names one by
//!   string, or reflects over a type that was never registered.
//!   `crates/crcbl-reflect/src/lib.rs` says why that is a different job.
//! * **Not a transform.** An entity's placement comes from the [`Placement`]
//!   impl of a component it already has. The general answer is a
//!   `crcbl::phys::Transform` of the entity's own, which a scene can now hold as
//!   one more system beside the rest (_One entity, several systems_, below) and
//!   which no vocabulary registers yet.
//! * **Not a schedule.** [`Registry::register_systems`] adds the systems a
//!   scene's chunks load into and nothing else; a tool that also wants physics,
//!   or a game that wants its own, registers it beside them — or plays a
//!   scene's bodies through [`crate::scene_physics`]'s module.
//! * **Not a loop.** [`Registry::module`] records how to build a game's
//!   [`GameModule`] and [`Registry::modules`] builds them; registering their
//!   systems and ticking them is the caller's — the editor's play mode is one,
//!   and it decides the rate and the inputs.
//!
//! # One entity, several systems
//!
//! A scene may hold one entity in several systems (`crcbl_scene::scn`'s
//! _One entity, several systems_), so a question about a **component** names
//! the system it means — [`Registry::component`] takes one — and a question
//! about the **entity** answers with all of them: [`Registry::systems_of`].
//!
//! [`Registry::placement`] is the one question about the entity that wants a
//! single answer, and it takes **the first system in name order whose
//! component answers one** ([`Registry::placing_system`]). Name order because
//! it is the registry's own order, a function of the names alone: the same
//! pair of components places an entity the same way in every scene and every
//! tool built from one vocabulary, where a scene's manifest order would let two
//! scenes place one pair differently, and registration order would make it a
//! fact about whichever game's line ran first. A component that answers
//! [`None`] — a row that is not a thing in space — passes the question on, so a
//! block that also carries a sun is still placed by the block. The rule is a
//! stand-in for one placement per entity: the day a scene carries a
//! `crcbl::phys::Transform` of its own, that is the one component that answers.
//!
//! # A runtime component is placed and never saved
//!
//! What a module spawns while a scene plays — a creep walking the lane — is
//! not part of the scene, and a tool still wants to draw it.
//! [`Registry::register_runtime`] records **only** the placement: no codec, so
//! a manifest naming the system is refused by
//! [`Scene::load`](crcbl_scene::scn::Scene::load) and
//! [`Scene::save`](crcbl_scene::scn::Scene::save) has nothing to write it
//! with; no `&mut dyn Reflect`, so nothing edits it; and no system
//! registration, because the module that spawns into it registers its own.
//! The guarantee is the missing codec rather than a flag a save has to
//! remember to read, so a runtime system cannot leak into a scene's files.

use std::any::type_name;
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use glam::{DQuat, DVec3};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crcbl_assets::AssetSource;
use crcbl_ecs::{ComponentHash, Entity, GameModule, System, World};
use crcbl_reflect::Reflect;
use crcbl_scene::scn::{IdMap, ScnError, SystemChunk, chunk_ruled, row_text};

mod play;
mod rotation;
mod validate;

pub use play::{
    ParamKind, PlayAction, PlayArg, PlayControls, PlayEncoder, PlayRefusals, PlayStatus,
};
pub use rotation::{ROTATION_TOLERANCE, Rotation, RotationError};
pub use validate::{FieldError, Validate};

use validate::{Validated, check_row};

// ---------------------------------------------------------------------------
// Placement
// ---------------------------------------------------------------------------

/// The field a tool moves an entity by: its placing component's centre, as the
/// three leaves `position.0`, `position.1` and `position.2`.
///
/// Found by name through [`crcbl_reflect`]'s paths, never by naming a component
/// type — the editor's translate handle and arrow keys write it, and
/// [`crate::scene_physics`] writes a simulated body's pose into it. A
/// [`Placement`] is what a tool reads; this is the leaf it writes, and one
/// spelling of it is what keeps the two writers moving the same field.
pub const POSITION: &str = "position";

/// The field a tool turns an entity by: its placing component's [`Rotation`],
/// as the four leaves `rotation.x` to `rotation.w` ([`Rotation::LEAVES`]).
///
/// Found by name, as [`POSITION`] is — the editor's rotate handle writes it,
/// and [`crate::scene_physics`] writes a simulated body's orientation into it.
/// A placing component without it cannot be turned, and its body's rotation
/// stays locked.
pub const ROTATION: &str = "rotation";

/// The [`Registry::group`] the engine's own scene components are registered
/// in — [`crate::scene_physics`]'s body and [`crate::scene_mesh`]'s mesh —
/// beside every game's.
pub const ENGINE_GROUP: &str = "engine";

/// Where a component's entity stands in the world, and how far it reaches.
///
/// **The smallest honest answer to "which of a component's fields is a
/// placement".** `#[derive(Reflect)]` says which fields a panel may edit and
/// deliberately says nothing about which of them is a position; a collider and a
/// selection box both need one, and until a scene carries a
/// `crcbl::phys::Transform` of its own — a system no vocabulary registers yet,
/// though a scene could now hold it beside the rest — the component is the only
/// thing that knows. Which component answers for an entity in several systems
/// is [`Registry::placing_system`]'s rule.
///
/// A trait rather than a derive attribute or an accessor stored in the registry,
/// for two reasons:
///
/// * it is a **bound on [`Registry::register`]**, so a component registered for
///   a tool that cannot say where it is fails to compile rather than loading as
///   a row nothing can pick;
/// * it lives beside the fields it reads, so renaming one breaks the impl in the
///   same file rather than in a tool's hand-written vocabulary.
///
/// # A row that is not a thing in space
///
/// [`None`], and that is a real answer rather than a missing one: `apps/puppet`'s
/// `Sun` is a direction and an intensity, and a scene made of it has a row an
/// outliner lists and a ray cannot hit.
///
/// # A turned box, with the turn always spelled
///
/// The answer carries an orientation as well as a centre and half extents
/// ([`OrientedBox`]), and every impl states it — a component with no rotation
/// field answers [`OrientedBox::axis_aligned`]. Not a provided method that
/// defaults to "unturned": a component that grew a [`Rotation`] and forgot to
/// override it would be drawn and picked unturned while its file said
/// otherwise, and nothing would say so.
pub trait Placement {
    /// This component's box in simulation space — its centre, its **half**
    /// extents along its own axes, and how those axes are turned — or
    /// [`None`] for a row that is not a thing in space.
    fn placement(&self) -> Option<OrientedBox>;
}

/// A box in simulation space that may be turned: what [`Placement`] answers,
/// and what a collider, an instance transform and a selection outline are
/// built from.
///
/// `half_extents` are along the box's **own** axes, which are the world's
/// axes turned by `rotation` — the frame a component's `half_extents` field is
/// written in, and the one a box collider on a turned
/// `crcbl::phys::Transform` takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrientedBox {
    /// The box's centre.
    pub centre: DVec3,
    /// Half its extent along each of its own axes.
    pub half_extents: DVec3,
    /// How its axes are turned from the world's: a unit quaternion.
    pub rotation: DQuat,
}

impl OrientedBox {
    /// An unturned box: its axes are the world's.
    #[must_use]
    pub const fn axis_aligned(centre: DVec3, half_extents: DVec3) -> Self {
        Self {
            centre,
            half_extents,
            rotation: DQuat::IDENTITY,
        }
    }

    /// A box at `centre` reaching `half_extents` along its own axes, turned by
    /// `rotation` from the world's.
    #[must_use]
    pub const fn new(centre: DVec3, half_extents: DVec3, rotation: DQuat) -> Self {
        Self {
            centre,
            half_extents,
            rotation,
        }
    }

    /// Its eight corners, corner `i` taking the far side of the box's own `x`
    /// where bit 0 of `i` is set, `y` for bit 1 and `z` for bit 2 — the order
    /// [`DebugDraw::box_edges`](crate::render::debug_draw::DebugDraw::box_edges)
    /// joins.
    #[must_use]
    pub fn corners(&self) -> [DVec3; 8] {
        std::array::from_fn(|corner| {
            let sign = |bit: usize| if corner & bit == 0 { -1.0 } else { 1.0 };
            let local = self.half_extents * DVec3::new(sign(1), sign(2), sign(4));
            self.centre + self.rotation * local
        })
    }

    /// The smallest box with the world's axes that holds this one, as its
    /// `(min, max)` corners: what a camera frames and a bounds query answers.
    #[must_use]
    pub fn bounds(&self) -> (DVec3, DVec3) {
        let reach = self.reach();
        (self.centre - reach, self.centre + reach)
    }

    /// How far this box reaches from its centre along each world axis: the
    /// half extents of [`bounds`](Self::bounds), and exactly `half_extents`
    /// for an unturned box.
    #[must_use]
    pub fn reach(&self) -> DVec3 {
        // Each world axis reaches as far as the box's turned half extents
        // project onto it: the absolute rotation matrix times the extents.
        let turned = glam::DMat3::from_quat(self.rotation);
        DVec3::new(
            turned.row(0).abs().dot(self.half_extents),
            turned.row(1).abs().dot(self.half_extents),
            turned.row(2).abs().dot(self.half_extents),
        )
    }
}

// ---------------------------------------------------------------------------
// The registry
// ---------------------------------------------------------------------------

/// What a tool needs, per scene system name: the codec, the system, the
/// `&mut dyn Reflect`, the [`Placement`], a new component's row, the
/// [`Validate`] rule and the game that registered it.
///
/// Built once at start-up, from one `register` call per component. A tool holds
/// one and asks it; a game hands one out, and uses the same one to load its own
/// scene, so the vocabulary a game ships and the vocabulary a tool sees are the
/// same list rather than two that agree today.
///
/// `Clone`, and cheap to clone — a table of names and function pointers — so a
/// module that reads and writes components through the vocabulary while it
/// plays ([`crate::scene_physics`]'s is the one) can keep its own copy: a
/// [`GameModule`] is `'static` and cannot borrow the tool's.
///
/// ```
/// use crcbl::ecs::{ComponentHash, World};
/// use crcbl::math::DVec3;
/// use crcbl::reflect::Reflect;
/// use crcbl::registry::{OrientedBox, Placement, Registry, Validate};
/// use crcbl::serde::{Deserialize, Serialize};
/// use std::hash::Hasher;
///
/// #[derive(Reflect, Serialize, Deserialize)]
/// #[reflect(crate = "crcbl::reflect")]
/// #[serde(crate = "crcbl::serde")]
/// struct Prop {
///     position: [f64; 3],
/// }
///
/// impl ComponentHash for Prop {
///     fn hash_component(&self, hasher: &mut dyn Hasher) {
///         for value in self.position {
///             hasher.write(&value.to_bits().to_le_bytes());
///         }
///     }
/// }
///
/// impl Placement for Prop {
///     fn placement(&self) -> Option<OrientedBox> {
///         Some(OrientedBox::axis_aligned(
///             DVec3::from_array(self.position),
///             DVec3::splat(0.5),
///         ))
///     }
/// }
///
/// impl Default for Prop {
///     fn default() -> Self {
///         Self { position: [0.0; 3] }
///     }
/// }
///
/// // Any value a prop's type can hold is one a scene may: no rule of its own.
/// impl Validate for Prop {}
///
/// let mut registry = Registry::new();
/// registry.register::<Prop>("props");
///
/// assert_eq!(registry.systems().collect::<Vec<_>>(), ["props"]);
/// assert_eq!(registry.codecs().len(), 1);
///
/// // The codec and the system are one registration, so a world built from the
/// // registry is one every codec can read into.
/// let mut world = World::new();
/// registry.register_systems(&mut world);
/// assert_eq!(world.schedule().len(), 1);
///
/// // A tool attaching a prop to an entity starts it from the type's own
/// // `Default`, spelled as a chunk row.
/// assert_eq!(
///     registry.default_row("props").expect("props is registered"),
///     "(position:(0.0,0.0,0.0))",
/// );
/// ```
#[derive(Clone, Default)]
pub struct Registry {
    /// Keyed by system name, which is what a manifest entry, a chunk file's stem
    /// and [`Scene::load`](crcbl_scene::scn::Scene::load) all join on. Sorted, so
    /// [`Registry::systems`] has an order that is a function of the names rather
    /// than of the order a game happened to register them in.
    entries: BTreeMap<String, Entry>,
    /// The games' rules over whole scenes, each with the system whose presence
    /// in a manifest says the rule applies — see [`Registry::check`].
    checks: Vec<(String, SceneCheck)>,
    /// The label [`Registry::group`] is registering under, or [`None`]
    /// outside one.
    group: Option<&'static str>,
    /// The games' behaviour, each with the system whose presence in a manifest
    /// says the scene is that game's — see [`Registry::module`].
    modules: Vec<(String, ModuleFactory)>,
    /// The components a game's module spawns while a scene plays, keyed and
    /// sorted by system name as `entries` is — see
    /// [`Registry::register_runtime`].
    runtime: BTreeMap<String, RuntimeEntry>,
    /// What each game offers a tool playing its scene, keyed by the system
    /// its module is registered under — see [`Registry::play_controls`].
    controls: BTreeMap<String, PlayControls>,
}

/// A game's rule over a whole scene: the scene's files, read through `source`
/// under the directory `dir`, and the reason the game would refuse them — or
/// `Ok` for a scene it would play.
///
/// What the format cannot say and a game can: a path whose legs must be
/// axis-aligned, a plot that must stand clear of the lane. A tool that saves a
/// scene runs these so that a layout the game will refuse is reported where it
/// was made rather than where it is next loaded.
pub type SceneCheck = fn(&dyn AssetSource, &Path) -> Result<(), String>;

/// Builds a fresh instance of a game's [`GameModule`] for the scene whose files
/// `source` holds under `dir` — or the reason the game refuses to play that
/// scene. What a tool that plays a scene calls each time it starts playing.
///
/// A constructor rather than an instance, because a module carries state from
/// tick to tick — a score, a wave counter — and a second play has to start from
/// none of it. A function pointer for [`SceneCheck`]'s reason: a capture-free
/// closure coerces to one, and the registry stays a table of plain pointers.
///
/// **Handed the scene's files, and allowed to refuse them**, because a game
/// reads its rules off the scene before the first tick — a path whose legs must
/// be axis-aligned is a path a module cannot walk otherwise — and a refusal
/// there is a reason a person can act on, where a module built regardless would
/// have to panic or sit inert. The files rather than the world, for
/// [`SceneCheck`]'s reason: they are what the game's own loader reads, so the
/// module plays the scene the way the game would load it.
///
/// **Handed the vocabulary too**, which is the registry building the module: a
/// module that works on components it does not name — a body that moves
/// whichever component places its entity — reads and writes them through the
/// registry's accessors, and loads the files the way [`Registry::codecs`]
/// reads them.
pub type ModuleFactory =
    fn(&Registry, &dyn AssetSource, &Path) -> Result<Box<dyn GameModule>, String>;

/// A game's module and the system it was registered under — what
/// [`Registry::keyed_modules`] hands back, so a tool can key a game's
/// commands by the name its [`PlayControls`] are registered under.
pub type KeyedModule = (String, Box<dyn GameModule>);

/// One registered component, reduced to the calls a tool makes.
///
/// Function pointers rather than boxed closures: each is a generic function
/// monomorphised for the registered `T`, so an entry is `Copy`-sized and there is
/// no second place a type parameter could be spelled differently from the first.
#[derive(Clone, Copy)]
struct Entry {
    /// The component's Rust path, for a message and for a test that wants to say
    /// *which* type a name resolved to.
    component: &'static str,
    codec: fn(&str) -> Box<dyn SystemChunk>,
    register: fn(&mut World, &str),
    component_mut: for<'w> fn(&'w mut World, &str, Entity) -> Option<&'w mut dyn Reflect>,
    placement: fn(&mut World, &str, Entity) -> Option<OrientedBox>,
    entities: fn(&mut World, &str) -> Vec<Entity>,
    default_row: fn(&str) -> Result<String, ScnError>,
    validate: fn(&mut World, &str, Entity) -> Result<(), FieldError>,
    /// The game that registered it — see [`Registry::group`].
    group: Option<&'static str>,
}

/// One runtime component, reduced to the two calls a tool drawing it makes —
/// see [`Registry::register_runtime`].
#[derive(Clone, Copy)]
struct RuntimeEntry {
    /// The component's Rust path, for a message.
    component: &'static str,
    placement: fn(&mut World, &str, Entity) -> Option<OrientedBox>,
    entities: fn(&mut World, &str) -> Vec<Entity>,
}

impl Registry {
    /// A registry holding nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `T` as the component of the scene system called `system`.
    ///
    /// The one call that produces the codec, the system registration, the
    /// `&mut dyn Reflect` accessor, the [`Placement`], the row a new
    /// component starts as and the [`Validate`] rule every door holds a row
    /// to — see the [module docs](self) for why they are one call and not
    /// several. Inside [`group`](Self::group), the system is that group's.
    ///
    /// **`Default` is a bound for [`Placement`]'s reason**: a tool attaching
    /// this component to an entity needs a value to start it at, and a
    /// component it could not make would fail at run time as "nothing to
    /// attach" where the bound fails to compile. The game chooses the value,
    /// beside the fields it fills, rather than a tool inventing one — and
    /// rather than a tool copying another entity's row, which would tie a new
    /// component to whichever entity happened to come first and leave a scene
    /// holding none of a system with nothing to copy.
    ///
    /// `Send` because the system holding the rows is a
    /// [`SystemTrait`](crcbl_ecs::SystemTrait), which a schedule may tick on
    /// another thread.
    ///
    /// # Panics
    ///
    /// If `system` is already registered, naming it and both component types. A
    /// registry is built once from a literal list, so two entries under one name
    /// is a mistake in that list: the manifest joins on the name, and whichever
    /// of the two lost would be a component silently never reached.
    pub fn register<T>(&mut self, system: impl Into<String>)
    where
        T: Serialize
            + DeserializeOwned
            + ComponentHash
            + Reflect
            + Placement
            + Validate
            + Default
            + Send
            + 'static,
    {
        let system = system.into();
        let entry = Entry {
            component: type_name::<T>(),
            codec: codec_of::<T>,
            register: register_of::<T>,
            component_mut: component_of::<T>,
            placement: placement_of::<T>,
            entities: entities_of::<T>,
            default_row: default_row_of::<T>,
            validate: validate_of::<T>,
            group: self.group,
        };
        self.refuse_taken(&system, entry.component);
        self.entries.insert(system, entry);
    }

    /// Registers `T` as a **runtime** component: one a game's module spawns
    /// into the system called `system` while a scene plays, which a tool draws
    /// from its [`Placement`] and never lists, edits or saves.
    ///
    /// Only the placement and the entity list are recorded — see the
    /// [module docs](self) for why the missing codec is the guarantee. So the
    /// name is not one of [`systems`](Self::systems),
    /// [`contains`](Self::contains) says a scene naming it cannot be opened,
    /// and [`register_systems`](Self::register_systems) leaves it out: the
    /// module registers the system in its own
    /// [`register`](crcbl_ecs::GameModule::register), so it exists only in a
    /// world that is playing.
    ///
    /// # Panics
    ///
    /// If `system` is already registered, as a scene system or a runtime one,
    /// for [`register`](Self::register)'s reason: [`placement`](Self::placement)
    /// finds a system by name, and two under one name would answer for each
    /// other.
    pub fn register_runtime<T>(&mut self, system: impl Into<String>)
    where
        T: ComponentHash + Placement + 'static,
    {
        let system = system.into();
        let entry = RuntimeEntry {
            component: type_name::<T>(),
            placement: placement_of::<T>,
            entities: entities_of::<T>,
        };
        self.refuse_taken(&system, entry.component);
        self.runtime.insert(system, entry);
    }

    /// Panics, naming both types, if `system` is already registered — the one
    /// refusal [`register`](Self::register) and
    /// [`register_runtime`](Self::register_runtime) share.
    fn refuse_taken(&self, system: &str, component: &str) {
        let held = self
            .entries
            .get(system)
            .map(|entry| entry.component)
            .or_else(|| self.runtime.get(system).map(|entry| entry.component));
        if let Some(held) = held {
            panic!(
                "the scene system `{system}` is already registered, holding `{held}`; \
                 registering `{component}` under it would hide one of them",
            );
        }
    }

    /// Registers, through `register`, the systems of the game called `label`:
    /// each one [`register`](Self::register) adds in it answers `label` to
    /// [`group_of`](Self::group_of).
    ///
    /// What a tool listing systems groups them by, so one game's components
    /// are not offered unremarked on another game's scene — a registry holds
    /// several games' vocabularies at once. A label rather than an owner
    /// registered elsewhere, so a game says it in the call that registers its
    /// components, and an inner group names its own systems and hands the
    /// outer one back.
    ///
    /// ```
    /// # use crcbl::ecs::ComponentHash;
    /// # use crcbl::reflect::Reflect;
    /// # use crcbl::registry::{OrientedBox, Placement, Registry, Validate};
    /// # use crcbl::serde::{Deserialize, Serialize};
    /// # #[derive(Default, Reflect, Serialize, Deserialize)]
    /// # #[reflect(crate = "crcbl::reflect")]
    /// # #[serde(crate = "crcbl::serde")]
    /// # struct Brick {
    /// #     position: [f64; 3],
    /// # }
    /// # impl ComponentHash for Brick {
    /// #     fn hash_component(&self, _: &mut dyn std::hash::Hasher) {}
    /// # }
    /// # impl Placement for Brick {
    /// #     fn placement(&self) -> Option<OrientedBox> {
    /// #         None
    /// #     }
    /// # }
    /// # impl Validate for Brick {}
    /// let mut registry = Registry::new();
    /// registry.group("breakout", |registry| registry.register::<Brick>("bricks"));
    /// registry.register::<Brick>("loose");
    ///
    /// assert_eq!(registry.group_of("bricks"), Some("breakout"));
    /// assert_eq!(registry.group_of("loose"), None);
    /// ```
    pub fn group(&mut self, label: &'static str, register: impl FnOnce(&mut Self)) {
        let outer = self.group.replace(label);
        register(self);
        self.group = outer;
    }

    /// The label of the [`group`](Self::group) `system` was registered in, or
    /// [`None`] for one registered outside any — or a name this registry does
    /// not know.
    #[must_use]
    pub fn group_of(&self, system: &str) -> Option<&'static str> {
        self.entries.get(system).and_then(|entry| entry.group)
    }

    /// Adds `check`, run on every scene whose manifest lists `system` — the
    /// game that owns that system holding the scene to its own rules.
    ///
    /// Keyed by a system rather than run on every scene, because a registry
    /// holds several games' vocabularies at once and one game's rules are
    /// nothing to another's scene.
    pub fn check(&mut self, system: impl Into<String>, check: SceneCheck) {
        self.checks.push((system.into(), check));
    }

    /// What the scene `source` holds under `dir`, listing `systems`, would be
    /// refused for: first each listed registered system's chunk that would not
    /// load — a row its [`Validate`] refuses, by file, line and column — in
    /// `systems`' order, then what every check whose system `systems` lists
    /// refuses, in the order the checks were added. Empty for a scene that
    /// loads and that every applicable game would play.
    ///
    /// The chunks are read back through the codecs a load reads them with, so
    /// a row reported here is exactly a row the next load refuses — what a
    /// tool saving a value written past [`validate`](Self::validate) is told.
    #[must_use]
    pub fn problems(
        &self,
        systems: &[String],
        source: &dyn AssetSource,
        dir: &Path,
    ) -> Vec<String> {
        let rows = systems
            .iter()
            .filter_map(|system| self.chunk_problem(system, source, dir));
        let checks = self
            .checks
            .iter()
            .filter(|(system, _)| systems.contains(system))
            .filter_map(|(_, check)| check(source, dir).err());
        rows.chain(checks).collect()
    }

    /// Why the chunk file of `system` under `dir` would not load: the file
    /// alone, read through its own codec into a world of its own — [`None`]
    /// for one that loads, and for a name this registry does not know, whose
    /// scene a load refuses before any chunk.
    fn chunk_problem(&self, system: &str, source: &dyn AssetSource, dir: &Path) -> Option<String> {
        let entry = self.entries.get(system)?;
        let read = || -> Result<(), String> {
            let prefix = dir.to_str().ok_or_else(|| {
                format!(
                    "the scene directory `{}` is not a valid asset key",
                    dir.display()
                )
            })?;
            let prefix = prefix.trim_end_matches('/');
            let name = format!("sys/{system}.ron");
            let key = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let bytes = source
                .read(Path::new(&key))
                .map_err(|error| format!("reading `{key}`: {error}"))?;
            let text = String::from_utf8(bytes).map_err(|error| format!("`{key}`: {error}"))?;
            let mut world = World::new();
            (entry.register)(&mut world, system);
            (entry.codec)(system)
                .read(&mut world, &mut IdMap::new(), &key, &text)
                .map_err(|error| error.to_string())
        };
        read().err()
    }

    /// Adds `factory`, whose module plays any scene whose manifest lists
    /// `system` — the game that owns that system bringing its behaviour beside
    /// its components. The factory is handed the scene's files, and may refuse
    /// them — see [`ModuleFactory`].
    ///
    /// Keyed by a system for [`check`](Self::check)'s reason: a registry holds
    /// several games' vocabularies at once, and one game's rules ticking on
    /// another's scene would move things that game never meant to move. So a
    /// game registers its module **once**, under the system whose presence says
    /// the scene is that game's; registered under two of its systems, it would
    /// be built and ticked twice.
    ///
    /// ```
    /// use std::path::Path;
    ///
    /// use crcbl::assets::{AssetSource, MemorySource};
    /// use crcbl::ecs::{ClientInputs, GameModule, World};
    /// use crcbl::registry::Registry;
    ///
    /// struct Rules;
    ///
    /// impl GameModule for Rules {
    ///     fn name(&self) -> &str {
    ///         "rules"
    ///     }
    ///     fn register(&self, _world: &mut World) {}
    ///     fn tick(&mut self, _world: &mut World, _inputs: ClientInputs<'_>) {}
    /// }
    ///
    /// fn start(
    ///     _: &Registry,
    ///     _: &dyn AssetSource,
    ///     _: &Path,
    /// ) -> Result<Box<dyn GameModule>, String> {
    ///     Ok(Box::new(Rules))
    /// }
    ///
    /// let mut registry = Registry::new();
    /// registry.module("bricks", start);
    ///
    /// let scene = MemorySource::new();
    /// let built = registry
    ///     .modules(&["bricks".to_owned()], &scene, Path::new(""))
    ///     .expect("the rules play any scene");
    /// assert_eq!(built.len(), 1);
    /// assert_eq!(built[0].name(), "rules");
    /// let none = registry
    ///     .modules(&["props".to_owned()], &scene, Path::new(""))
    ///     .expect("no game to refuse it");
    /// assert!(none.is_empty());
    /// ```
    pub fn module(&mut self, system: impl Into<String>, factory: ModuleFactory) {
        self.modules.push((system.into(), factory));
    }

    /// A fresh instance of every module whose system `systems` lists, built
    /// for the scene `source` holds under `dir`, in the order the modules were
    /// added — empty for a scene no registered game plays.
    ///
    /// Registration order rather than name order, because it is the order the
    /// modules tick in, and a game that registers two wants them to run in the
    /// order it wrote.
    ///
    /// # Errors
    ///
    /// The first refusal a factory gave, in that order: a game that will not
    /// play the scene, saying why. No module is handed back then, so a caller
    /// has registered nothing it would have to take out of its world again.
    pub fn modules(
        &self,
        systems: &[String],
        source: &dyn AssetSource,
        dir: &Path,
    ) -> Result<Vec<Box<dyn GameModule>>, String> {
        Ok(self
            .keyed_modules(systems, source, dir)?
            .into_iter()
            .map(|(_, module)| module)
            .collect())
    }

    /// [`modules`](Self::modules), each with the system it was registered
    /// under: what a tool that hands a module commands keys them by, so one
    /// game's commands reach that game's module and no other
    /// ([`play_controls`](Self::play_controls) are keyed by the same name).
    ///
    /// # Errors
    ///
    /// As [`modules`](Self::modules).
    pub fn keyed_modules(
        &self,
        systems: &[String],
        source: &dyn AssetSource,
        dir: &Path,
    ) -> Result<Vec<KeyedModule>, String> {
        self.modules
            .iter()
            .filter(|(system, _)| systems.contains(system))
            .map(|(system, factory)| Ok((system.clone(), factory(self, source, dir)?)))
            .collect()
    }

    /// The system names this registry knows, in name order.
    pub fn systems(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// Whether `system` is registered — which is whether a scene naming it can
    /// be opened at all.
    #[must_use]
    pub fn contains(&self, system: &str) -> bool {
        self.entries.contains_key(system)
    }

    /// The Rust path of the component `system`'s rows are of, or [`None`] for a
    /// name this registry does not know.
    ///
    /// What makes "the registry resolved this chunk to a type" a claim a test can
    /// read rather than an inference from a load that happened to work.
    #[must_use]
    pub fn component_type(&self, system: &str) -> Option<&'static str> {
        self.entries.get(system).map(|entry| entry.component)
    }

    /// How many components are registered.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The codecs [`Scene::load`](crcbl_scene::scn::Scene::load) and
    /// [`Scene::save`](crcbl_scene::scn::Scene::save) read and write this
    /// vocabulary's chunk files with.
    ///
    /// Freshly built rather than held: [`SystemChunk`] is a trait object and a
    /// scene wants a slice of them, so the registry stores the constructor and
    /// the list is the caller's to own. A load or a save is one call and the
    /// allocation is a handful of pointers.
    #[must_use]
    pub fn codecs(&self) -> Vec<Box<dyn SystemChunk>> {
        self.entries
            .iter()
            .map(|(system, entry)| (entry.codec)(system))
            .collect()
    }

    /// The codec of the one system called `system`, or [`None`] for a name this
    /// registry does not know.
    ///
    /// What an edit that removes, copies or rebuilds one entity reads and writes
    /// its row through — [`SystemChunk::row`] and [`SystemChunk::attach_row`].
    #[must_use]
    pub fn codec(&self, system: &str) -> Option<Box<dyn SystemChunk>> {
        self.entries.get(system).map(|entry| (entry.codec)(system))
    }

    /// The row a new component of the system called `system` starts as: its
    /// type's `Default`, spelled as [`SystemChunk::attach_row`] reads it.
    ///
    /// # Errors
    ///
    /// [`ScnError::NoCodec`] for a name this registry does not know, or
    /// [`ScnError::Write`] if the component's own `Serialize` refuses its
    /// default.
    pub fn default_row(&self, system: &str) -> Result<String, ScnError> {
        let entry = self.entries.get(system).ok_or_else(|| ScnError::NoCodec {
            system: system.to_owned(),
        })?;
        (entry.default_row)(system)
    }

    /// Every registered scene system holding `entity`, in name order — empty
    /// for an entity none of them holds.
    ///
    /// The question about an **entity**: one scene may hold it in several
    /// systems. See the [module docs](self).
    #[must_use]
    pub fn systems_of(&self, world: &mut World, entity: Entity) -> Vec<String> {
        self.entries
            .iter()
            .filter(|&(system, entry)| (entry.component_mut)(world, system, entity).is_some())
            .map(|(system, _)| system.clone())
            .collect()
    }

    /// Whether `entity`'s component in the system called `system` is one a
    /// scene may hold: its [`Validate`] rule, with every rotation it carries —
    /// the same rule a load holds a row to.
    ///
    /// What a tool runs after it writes a property, to refuse and put back a
    /// value the next load would refuse, rather than saving it. `Ok` for a
    /// name this registry does not know and an entity that system does not
    /// hold: there is no row to refuse.
    ///
    /// # Errors
    ///
    /// [`FieldError`] naming the first field the component may not hold.
    pub fn validate(
        &self,
        world: &mut World,
        system: &str,
        entity: Entity,
    ) -> Result<(), FieldError> {
        match self.entries.get(system) {
            Some(entry) => (entry.validate)(world, system, entity),
            None => Ok(()),
        }
    }

    /// Registers one [`System<T>`](crcbl_ecs::System) per registered component,
    /// under the name its chunk file is spelled with.
    ///
    /// The other half of [`codecs`](Self::codecs), and from the same entries — a
    /// world built here is one every one of those codecs can read into.
    pub fn register_systems(&self, world: &mut World) {
        for (system, entry) in &self.entries {
            (entry.register)(world, system);
        }
    }

    /// `entity`'s component in the system called `system`, as the rows an
    /// inspector draws and an edit is applied to.
    ///
    /// [`None`] for a name this registry does not know and for an entity that
    /// system does not hold — an id from another scene, or an entity whose
    /// other systems hold it and this one does not.
    ///
    /// `&mut World` although a read would do:
    /// [`crcbl_ecs::SystemTrait`] exposes `as_any_mut` and no shared `as_any`,
    /// so the only way to reach a `System<T>` by name is through a unique borrow.
    /// [`SystemChunk::write`] carries the same note for the same reason.
    pub fn component<'w>(
        &self,
        world: &'w mut World,
        system: &str,
        entity: Entity,
    ) -> Option<&'w mut dyn Reflect> {
        let entry = self.entries.get(system)?;
        (entry.component_mut)(world, system, entity)
    }

    /// The scene system whose component places `entity`: the first in name
    /// order whose [`Placement`] answers — see the [module docs](self) for why
    /// that rule. [`None`] for an entity none of whose scene components is a
    /// thing in space.
    ///
    /// What a tool moving the entity writes to, so that what it moves is what
    /// [`placement`](Self::placement) reads.
    #[must_use]
    pub fn placing_system(&self, world: &mut World, entity: Entity) -> Option<String> {
        self.entries
            .iter()
            .find(|&(system, entry)| (entry.placement)(world, system, entity).is_some())
            .map(|(system, _)| system.clone())
    }

    /// Where `entity` stands and how far it reaches: the [`Placement`] of its
    /// [`placing_system`](Self::placing_system)'s component, or else of a
    /// [runtime](Self::register_runtime) component it has.
    ///
    /// [`None`] both for an entity no registered system holds and for one none
    /// of whose components is a thing in space — see [`Placement`].
    #[must_use]
    pub fn placement(&self, world: &mut World, entity: Entity) -> Option<OrientedBox> {
        if let Some(system) = self.placing_system(world, entity) {
            let entry = &self.entries[&system];
            return (entry.placement)(world, &system, entity);
        }
        self.runtime
            .iter()
            .find_map(|(system, entry)| (entry.placement)(world, system, entity))
    }

    /// Every entity a [runtime](Self::register_runtime) system holds in
    /// `world` — what a module spawned while the scene plays — by system name
    /// and then in storage order.
    ///
    /// Empty in a world no module has registered a runtime system in, which is
    /// every world that is not playing. Storage order rather than an id's,
    /// because these entities have none: nothing saves them, and the order is
    /// only the order a tool draws them in.
    #[must_use]
    pub fn runtime_entities(&self, world: &mut World) -> Vec<Entity> {
        self.runtime
            .iter()
            .flat_map(|(system, entry)| (entry.entities)(world, system))
            .collect()
    }

    /// The entities the [runtime](Self::register_runtime) system called
    /// `system` holds in `world`, in storage order — what a play action
    /// picking from that system ([`ParamKind::PickedRuntime`]) may be handed.
    ///
    /// Empty for a name no runtime component is registered under, and in a
    /// world that is not playing.
    #[must_use]
    pub fn runtime_entities_in(&self, world: &mut World, system: &str) -> Vec<Entity> {
        self.runtime
            .get(system)
            .map(|entry| (entry.entities)(world, system))
            .unwrap_or_default()
    }

    /// The entities the system called `system` holds, in the order the chunk file
    /// spells them.
    ///
    /// Empty for a name this registry does not know — which a loaded scene cannot
    /// contain, because [`Scene::load`](crcbl_scene::scn::Scene::load) refuses a
    /// manifest entry with no codec, and which is still the honest answer rather
    /// than a panic.
    ///
    /// The sort is what makes the order file order:
    /// [`IdMap`] is keyed by
    /// [`SceneEntityId`](crcbl_scene::scn::SceneEntityId), while
    /// `System::iter_entities` yields storage order, which swap-remove makes a
    /// function of attach history.
    #[must_use]
    pub fn entities(&self, world: &mut World, ids: &IdMap, system: &str) -> Vec<Entity> {
        let Some(entry) = self.entries.get(system) else {
            return Vec::new();
        };
        let mut rows: Vec<_> = (entry.entities)(world, system)
            .into_iter()
            .filter_map(|entity| ids.id(entity).map(|id| (id, entity)))
            .collect();
        rows.sort_by_key(|(id, _)| *id);
        rows.into_iter().map(|(_, entity)| entity).collect()
    }
}

impl fmt::Debug for Registry {
    /// The vocabulary, as a name-to-type map — which is the whole of what a
    /// registry is, and what a log line reporting "this tool can open these"
    /// wants to print.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map()
            .entries(
                self.entries
                    .iter()
                    .map(|(system, entry)| (system, entry.component)),
            )
            .finish()
    }
}

// ---------------------------------------------------------------------------
// The monomorphised halves
// ---------------------------------------------------------------------------

/// The `System<T>` in `world`'s schedule that is called `name`.
///
/// The name is the query and not the type, for
/// [`crcbl_scene::scn`]'s reason: [`World::system_mut`](crcbl_ecs::World::system_mut)
/// finds the first system of a type, so two systems of one component would
/// answer with the same array twice.
fn system_named<'w, T>(world: &'w mut World, name: &str) -> Option<&'w mut System<T>>
where
    T: ComponentHash + 'static,
{
    world
        .schedule_mut()
        .iter_mut()
        .find(|system| system.name() == name)
        .and_then(|system| system.as_any_mut().downcast_mut::<System<T>>())
}

/// [`Entry::codec`] for `T`: every row it reads held to [`check_row`].
fn codec_of<T>(name: &str) -> Box<dyn SystemChunk>
where
    T: Serialize + DeserializeOwned + ComponentHash + Reflect + Validate + 'static,
{
    chunk_ruled::<T, Validated>(name)
}

/// [`Entry::validate`] for `T`: [`check_row`], the rule [`codec_of`] reads
/// with.
fn validate_of<T>(world: &mut World, name: &str, entity: Entity) -> Result<(), FieldError>
where
    T: ComponentHash + Reflect + Validate + 'static,
{
    match system_named::<T>(world, name).and_then(|system| system.get(entity)) {
        Some(row) => check_row(row),
        None => Ok(()),
    }
}

/// [`Entry::register`] for `T`: reflected, so a debug overlay that selects an
/// entity reads its scene components through
/// [`SystemTrait::debug_fields`](crcbl_ecs::SystemTrait::debug_fields).
fn register_of<T>(world: &mut World, name: &str)
where
    T: ComponentHash + Reflect + Send + 'static,
{
    world.register_system(Box::new(System::<T>::reflected(name)));
}

/// [`Entry::component_mut`] for `T`.
fn component_of<'w, T>(
    world: &'w mut World,
    name: &str,
    entity: Entity,
) -> Option<&'w mut dyn Reflect>
where
    T: ComponentHash + Reflect + 'static,
{
    let component = system_named::<T>(world, name)?.get_mut(entity)?;
    Some(component)
}

/// [`Entry::placement`] for `T`.
fn placement_of<T>(world: &mut World, name: &str, entity: Entity) -> Option<OrientedBox>
where
    T: ComponentHash + Placement + 'static,
{
    system_named::<T>(world, name)?.get(entity)?.placement()
}

/// [`Entry::default_row`] for `T`.
fn default_row_of<T>(name: &str) -> Result<String, ScnError>
where
    T: Serialize + Default,
{
    row_text(name, &T::default())
}

/// [`Entry::entities`] for `T`, in storage order — [`Registry::entities`] is what
/// puts them in file order.
fn entities_of<T>(world: &mut World, name: &str) -> Vec<Entity>
where
    T: ComponentHash + 'static,
{
    system_named::<T>(world, name)
        .map(|system| system.iter_entities().map(|(entity, _)| entity).collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
