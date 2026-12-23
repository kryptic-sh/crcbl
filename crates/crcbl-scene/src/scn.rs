//! The `.scn/` scene directory: a header, an environment, and one RON file per
//! system.
//!
//! Stage 6's scene rule (`docs/notes/tooling.md`: _A scene is a directory of
//! chunk files_) is the shape, and it is a directory rather than a document for
//! two reasons that fight inside any single file: a save rewrites one system's
//! chunk rather than the whole scene, and two people editing different systems
//! merge with no conflict.
//!
//! ```text
//! scenes/board.scn/
//!   scene.ron        # format version, name, the system manifest
//!   env.ron          # camera defaults and ambience
//!   names.ron        # optional: what a person calls each entity
//!   sys/
//!     bricks.ron     # that system's entity array
//! ```
//!
//! `names.ron` is written only for a scene that names an entity, and read only
//! when the header says it is there — the [`names`] module says why.
//!
//! [`Scene::load`] reads those keys through a [`crcbl_assets::AssetSource`], so
//! the same loader serves a directory ([`crcbl_assets::DirSource`]) and a
//! browser build with no filesystem ([`crcbl_assets::MemorySource`] seeded from
//! `include_str!`). [`Scene::save`] hands back the files it would write; nothing
//! here touches `std::fs`, which is stage 6's "no synchronous IO anywhere in
//! engine crates" exit criterion and is also what makes the writer testable
//! without a directory.
//!
//! # The file's id is not the runtime handle
//!
//! [`crcbl_core::Pool`] has no insert-at-index, so a [`crcbl_ecs::Entity`]'s
//! bits are a function of spawn history and not of the file. Persisting them
//! would either regenerate ids on save — banned by name in the plan's
//! deterministic-writer section — or break on a world that already holds
//! entities. So the file owns a [`SceneEntityId`], and [`IdMap`] is the
//! correspondence between the two for as long as the scene is loaded.
//!
//! # One entity, several systems
//!
//! A [`SceneEntityId`] may appear in more than one chunk, and every row it
//! has, in every chunk, belongs to **one** [`crcbl_ecs::Entity`]: a block's
//! box in one system's chunk and its body in another's are one thing in the
//! world. The first chunk in manifest order that spells an id spawns its
//! entity, and each later chunk attaches its row to that entity. One pass, in
//! manifest order, rather than a first pass collecting every id and a second
//! spawning them: a chunk's rows are typed by its codec, so a second pass would
//! need every chunk's rows held type-erased in between, and the single pass
//! already makes an entity's bits a function of the files — the order the ids
//! first appear in, chunk by chunk.
//!
//! Within one chunk an id still appears at most once
//! ([`ScnError::DuplicateId`]): a system holds one component per entity, so a
//! second row would silently replace the first. For the same reason the
//! manifest may name a system only once ([`ScnError::RepeatedSystem`]). The
//! writer needs nothing new: each chunk writes its own system's rows by id, so
//! an entity in two systems is a row in each of two files. A scene written
//! before this was allowed is one of the new form, which is why
//! [`Scene::FORMAT`] did not move.
//!
//! # Registration, and why `crcbl-ecs` gains nothing
//!
//! A chunk file holds one system's component array, so reading it needs that
//! component's `serde` implementation — and putting that bound on
//! [`crcbl_ecs::SystemTrait`] would reach every system in the workspace and put
//! `serde` in the entity crate, whose dependency list is `crcbl-core` and
//! nothing else. The bound sits on [`chunk_of`] instead: the caller names the
//! systems it wants persisted, passes the resulting [`SystemChunk`] codecs to
//! [`Scene::load`], and a manifest entry with no codec is an error rather than a
//! skip.
//!
//! # A rule over one row
//!
//! A component may refuse values its type can hold — a mass of zero, an asset
//! key that climbs out of its root. [`chunk_ruled`] builds a codec that runs a
//! [`RowRule`] on every row as it is read, from a chunk file and from one
//! row's text alike, so the refusal is ron's own [`ScnError::Parse`] with the
//! file, the line and the column, exactly as a `#[serde(try_from)]` on the
//! component would give it. The rule is a type rather than a function value
//! because a row is read inside `serde`, which carries no state to hand one
//! in through; this crate knows nothing of what the rule checks, and
//! [`chunk_of`] is the codec with none.
//!
//! Reaching a system by *name* rather than by type is deliberate.
//! [`crcbl_ecs::World::system_mut`] finds the first system of a type, so two
//! `System<Prop>`s under different names collide; the manifest names files, so
//! the walk over [`crcbl_ecs::Schedule`] is the query that matches the format.
//!
//! # What is not here
//!
//! Each is owed in the backlog: `docs/backlog/assets-scene-format-leftovers.md`,
//! `assets-hot-reload-gaps.md` and `assets-bake-and-cooked-mesh.md`.
//!
//! - **Dirty-chunk tracking.** It exists to make an editor's save cheap, and
//!   [`Scene::save`] rewrites every chunk the manifest names.
//! - **Hot reload of the assets a scene names** — textures, meshes and
//!   shaders. A chunk file's own reload is [`reload`]'s.
//! - **`crcbl bake` and `PackSource`**, the single-blob shipping form — task 6.
//! - **Sidecar `.meta.ron` GUIDs.** Assets stay referenced by canonical path;
//!   a GUID arrives through `crcbl_assets::AssetId::from_bits`.
//! - **The editor's command journal and sector sharding** — P12, and stage 6's
//!   "Scaling" subsection.

use std::any::type_name;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::marker::PhantomData;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};

use crcbl_assets::{AssetSource, StorageError};
use crcbl_ecs::{ComponentHash, Entity, System, World};

pub mod names;
pub mod reload;

pub use names::{EntityName, MAX_NAME_CHARS, NameError};
pub use reload::{ChunkDiff, RowChange, chunk_text, diff_chunk};

// ---------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------

/// An entity's identity **in the file**, dense and never reused.
///
/// Written as a bare number — the type is `#[serde(transparent)]`, so a chunk
/// row reads `(3, Brick(…))` rather than repeating the type name on every line.
///
/// It is not a [`crcbl_ecs::Entity`] and does not survive outside the scene it
/// was read from: see the [module docs](self).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SceneEntityId(pub u32);

impl fmt::Display for SceneEntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Which live entity each [`SceneEntityId`] became, and back again.
///
/// Produced by [`Scene::load`] and consumed by [`Scene::save`], which is why it
/// holds both directions: the loader spawns in file order and the writer has to
/// put an entity back under the id it arrived with.
#[derive(Debug, Default)]
pub struct IdMap {
    /// Sorted, because it is what the writer iterates: the plan's "entities
    /// sorted by stable ID" is this map's ordering and not a sort at save time.
    to_entity: BTreeMap<SceneEntityId, Entity>,
    to_id: HashMap<Entity, SceneEntityId>,
    /// One past the highest id ever handed out, so [`IdMap::assign`] never
    /// reuses one a chunk file already spells.
    next: u32,
}

impl IdMap {
    /// An empty map, holding no scene.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The entity `id` was spawned as, if this scene named it.
    #[must_use]
    pub fn entity(&self, id: SceneEntityId) -> Option<Entity> {
        self.to_entity.get(&id).copied()
    }

    /// The id `entity` is written back under, if it came from the file or was
    /// [`assign`](Self::assign)ed one.
    #[must_use]
    pub fn id(&self, entity: Entity) -> Option<SceneEntityId> {
        self.to_id.get(&entity).copied()
    }

    /// Gives `entity` an id so a later [`Scene::save`] can write it, and returns
    /// the one it already has if it has one.
    ///
    /// This is how an entity spawned after load enters the scene. Ids are handed
    /// out in call order rather than derived from the entity, so a caller that
    /// wants a stable file assigns them in a deterministic order — which is the
    /// same discipline the file itself encodes.
    ///
    /// # Panics
    ///
    /// If the scene has handed out every one of the 2^32 ids, which no caller
    /// reaches: an id is four bytes and a scene of that many entities does not
    /// fit in memory to be saved.
    pub fn assign(&mut self, entity: Entity) -> SceneEntityId {
        if let Some(id) = self.id(entity) {
            return id;
        }
        let id = SceneEntityId(self.next);
        self.next = self
            .next
            .checked_add(1)
            .expect("a scene holds fewer than 2^32 entities");
        self.to_entity.insert(id, entity);
        self.to_id.insert(entity, id);
        id
    }

    /// The id [`assign`](Self::assign) would hand out next: one past the highest
    /// the map has ever held, so it names no row a chunk file spells and no
    /// entity [`remove`](Self::remove)d from this map.
    ///
    /// What a command that creates an entity carries, so that undoing it and
    /// redoing it brings the entity back under the same id rather than a new
    /// one — a later command in a history still names it.
    #[must_use]
    pub const fn next_id(&self) -> SceneEntityId {
        SceneEntityId(self.next)
    }

    /// Raises the high-water mark so that nothing below `next` is handed out
    /// again; a mark already past it stays where it is.
    ///
    /// What carries a history across a reload. The files spell the ids a scene
    /// holds, not every id it has handed out, so a map read back from them sets
    /// its mark one past the highest **held** id — and an id
    /// [`remove`](Self::remove)d before the save would be handed out again, to
    /// a different entity than the history still naming it means.
    pub fn reserve(&mut self, next: SceneEntityId) {
        self.next = self.next.max(next.0);
    }

    /// Forgets `id`, handing back the entity it named.
    ///
    /// The id is **not** handed out again by [`assign`](Self::assign): the map's
    /// high-water mark stays where it is, so a history that still names the id
    /// cannot come to mean a different entity. [`restore`](Self::restore) is how
    /// it comes back.
    pub fn remove(&mut self, id: SceneEntityId) -> Option<Entity> {
        let entity = self.to_entity.remove(&id)?;
        self.to_id.remove(&entity);
        Some(entity)
    }

    /// Files `entity` under `id`, which a [`remove`](Self::remove) freed or
    /// [`next_id`](Self::next_id) named — the undo of a delete, and the redo of
    /// a spawn.
    ///
    /// Returns `false` and changes nothing if `id` names an entity already or
    /// `entity` already has an id: either would drop one of the two out of the
    /// map, and it would come back as a save that lost a row.
    #[must_use]
    pub fn restore(&mut self, id: SceneEntityId, entity: Entity) -> bool {
        if self.to_id.contains_key(&entity) {
            return false;
        }
        self.bind("", id, entity).is_ok()
    }

    /// Every id the map files, with its entity, in id order.
    ///
    /// What a reload walks to find the rows a chunk no longer spells
    /// ([`reload`]).
    pub fn iter(&self) -> impl Iterator<Item = (SceneEntityId, Entity)> + '_ {
        self.to_entity.iter().map(|(&id, &entity)| (id, entity))
    }

    /// How many entities the scene named.
    #[must_use]
    pub fn len(&self) -> usize {
        self.to_entity.len()
    }

    /// Whether the scene named none.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.to_entity.is_empty()
    }

    /// Records the file's own id for a freshly spawned entity.
    ///
    /// Refuses an id already bound: filing a second entity under it would
    /// silently lose the first out of the map, and it would come back as a save
    /// that dropped a row. A chunk read attaches to an id an earlier chunk
    /// bound rather than binding it again ([`SystemChunk::read`]).
    fn bind(&mut self, key: &str, id: SceneEntityId, entity: Entity) -> Result<(), ScnError> {
        if self.to_entity.contains_key(&id) {
            return Err(ScnError::DuplicateId {
                key: key.to_string(),
                id,
            });
        }
        self.next = self.next.max(id.0.saturating_add(1));
        self.to_entity.insert(id, entity);
        self.to_id.insert(entity, id);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// The files
// ---------------------------------------------------------------------------

/// `scene.ron`: what the loader has to agree with before it reads anything else.
///
/// Private, and separate from [`Scene`], for [`crcbl_inventory`]'s reason: the
/// file shape is one type and the runtime type another. Here the difference is
/// `format`, which is checked and then has nothing left to say, and `env`, which
/// lives in its own file.
///
/// [`crcbl_inventory`]: https://docs.rs/crcbl-inventory
#[derive(Serialize, Deserialize)]
#[serde(rename = "Scene", deny_unknown_fields)]
struct SceneFile {
    format: u32,
    name: String,
    systems: Vec<String>,
    /// Whether `names.ron` is part of the scene. Defaulted and skipped when
    /// false, so a header written before names existed reads, and is written,
    /// exactly as it was.
    #[serde(default, skip_serializing_if = "is_false")]
    names: bool,
}

/// `serde`'s `skip_serializing_if` takes a path, and a `bool` has no method
/// that is this.
const fn is_false(value: &bool) -> bool {
    !*value
}

/// The key `names.ron` is read from and written under, relative to the scene
/// directory.
const NAMES_KEY: &str = "names.ron";

/// `env.ron`: the camera the scene opens on and the light it sits in.
///
/// Deliberately small. Stage 6's scene layout called this file "camera
/// defaults, lighting, ambience", and a field nothing reads is a type nothing
/// fills — the renderer's own descriptions are `crcbl_render::scene`, and a
/// second copy of them here would be a second thing to keep in step.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename = "Env", deny_unknown_fields)]
pub struct Env {
    /// Where the scene is viewed from when it opens.
    pub camera: EnvCamera,
    /// Linear RGB the scene is lit by in the absence of any other light.
    pub ambient: [f32; 3],
}

/// The camera half of [`Env`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename = "Camera", deny_unknown_fields)]
pub struct EnvCamera {
    /// World-space eye position.
    pub position: [f32; 3],
    /// The world-space point the eye is aimed at.
    pub look_at: [f32; 3],
}

/// `sys/<name>.ron`: one system's entity array.
///
/// Generic over the component so that [`chunk_of`] is the only place a `serde`
/// bound appears. `system` is written as well as implied by the file name, and
/// the loader checks the two agree — a chunk moved or copied under another name
/// is a mistake worth a message rather than a silently mis-attached array.
#[derive(Serialize, Deserialize)]
#[serde(rename = "Chunk", deny_unknown_fields)]
struct ChunkFile<T> {
    system: String,
    entities: Vec<(SceneEntityId, T)>,
}

// ---------------------------------------------------------------------------
// Codecs
// ---------------------------------------------------------------------------

/// Reads and writes one system's chunk file.
///
/// Object-safe on purpose: a scene's codecs are a heterogeneous list — one
/// component type per entry — and [`chunk_of`] is how a caller builds one
/// without naming the implementing type.
pub trait SystemChunk: fmt::Debug {
    /// The system's name, which is the manifest entry and the file stem.
    fn name(&self) -> &str;

    /// Attaches `text`'s rows in `world`: each to the entity `ids` already
    /// files its id under — an earlier chunk's — or else to one spawned for it
    /// and recorded in `ids`. See the [module docs](self).
    ///
    /// `key` is the asset key the text came from, so a refusal can say which
    /// file it is about.
    ///
    /// # Errors
    ///
    /// [`ScnError`] if the text is not this system's chunk, if the world holds
    /// no system of the right name and component type, or if the chunk spells
    /// one id twice.
    fn read(
        &self,
        world: &mut World,
        ids: &mut IdMap,
        key: &str,
        text: &str,
    ) -> Result<(), ScnError>;

    /// The text of this system's chunk file, as [`Scene::save`] would write it.
    ///
    /// Takes `&mut World` although it changes nothing, and that is a fact about
    /// `crcbl-ecs` rather than about this trait: [`crcbl_ecs::SystemTrait`]
    /// exposes `as_any_mut` and no shared `as_any`, so the only way to reach a
    /// `System<T>` by name is [`crcbl_ecs::Schedule::iter_mut`].
    ///
    /// # Errors
    ///
    /// [`ScnError`] if the world holds no such system, if an entity in it was
    /// never given a [`SceneEntityId`], or if the component's own `Serialize`
    /// fails.
    fn write(&self, world: &mut World, ids: &IdMap) -> Result<String, ScnError>;

    /// `entity`'s component in this system as one row's text — the component
    /// alone, in RON, without the id or the chunk around it — or [`None`] if
    /// this system does not hold `entity`.
    ///
    /// What an edit that removes or copies an entity carries: a value that can
    /// be recorded, sent or pasted, and given back to
    /// [`attach_row`](Self::attach_row) to rebuild the same component.
    ///
    /// # Errors
    ///
    /// [`ScnError::NoSystem`] if the world holds no such system, or
    /// [`ScnError::Write`] if the component's own `Serialize` fails.
    fn row(&self, world: &mut World, entity: Entity) -> Result<Option<String>, ScnError>;

    /// Attaches the component `text` spells — one [`row`](Self::row)'s text — to
    /// `entity` in this system.
    ///
    /// # Errors
    ///
    /// [`ScnError::Parse`], keyed by the system's name, if the text is not this
    /// system's component, or [`ScnError::NoSystem`] if the world holds no such
    /// system. Nothing is attached when it refuses.
    fn attach_row(&self, world: &mut World, entity: Entity, text: &str) -> Result<(), ScnError>;

    /// Takes `entity`'s component out of this system and hands it back as one
    /// [`row`](Self::row)'s text, or [`None`] — changing nothing — if this
    /// system does not hold `entity`.
    ///
    /// The entity stays alive and keeps every other system's component: what
    /// an edit that detaches one system's data does, and what
    /// [`attach_row`](Self::attach_row) puts back.
    ///
    /// # Errors
    ///
    /// [`ScnError::NoSystem`] if the world holds no such system, or
    /// [`ScnError::Write`] if the component's own `Serialize` fails — in which
    /// case the component is left attached.
    fn detach_row(&self, world: &mut World, entity: Entity) -> Result<Option<String>, ScnError>;

    /// Every row of `text`, this system's chunk file, as one
    /// [`row`](Self::row)'s text each, in the order the file spells them —
    /// read into no world.
    ///
    /// What a reload compares against the rows a world holds ([`reload`]):
    /// both sides are spelled by [`row_text`], so equal components are equal
    /// text however the file was laid out.
    ///
    /// # Errors
    ///
    /// As [`read`](Self::read) for the text itself: [`ScnError::Parse`] keyed
    /// by `key` (a refused row included), [`ScnError::Chunk`] for another
    /// system's chunk, [`ScnError::DuplicateId`] for an id spelled twice, and
    /// [`ScnError::Write`] if the component's own `Serialize` fails.
    fn rows(&self, key: &str, text: &str) -> Result<Vec<(SceneEntityId, String)>, ScnError>;
}

/// `value` as one chunk row's text — the component alone, in compact RON —
/// which is what [`SystemChunk::row`] hands out and
/// [`SystemChunk::attach_row`] reads back.
///
/// Public so that a component made somewhere other than a world — a tool
/// starting a new row from the type's `Default` — is spelled exactly as a row
/// read out of one is.
///
/// # Errors
///
/// [`ScnError::Write`], naming `system`, if the component's own `Serialize`
/// fails.
pub fn row_text<T: Serialize>(system: &str, value: &T) -> Result<String, ScnError> {
    ron::to_string(value).map_err(|error| ScnError::Write {
        system: system.to_owned(),
        message: error.to_string(),
    })
}

/// The codec for a `System<T>` registered under `name`.
///
/// `T` is the component the chunk file holds rows of; the three bounds are what
/// each half needs — `Serialize`/`DeserializeOwned` for the file,
/// [`ComponentHash`] and `'static` because `impl SystemTrait for System<T>`
/// requires both, so every system the schedule holds has them. That impl also
/// requires `Send`, which is not asked for here: the codec reaches a system by
/// downcast, and the schedule already holds no system without it.
///
/// ```
/// use crcbl_ecs::{ComponentHash, System, World};
/// use crcbl_scene::scn::chunk_of;
/// use serde::{Deserialize, Serialize};
/// use std::hash::Hasher;
///
/// #[derive(Serialize, Deserialize)]
/// struct Prop {
///     position: [f32; 3],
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
/// let mut world = World::new();
/// world.register_system(Box::new(System::<Prop>::new("props")));
/// let chunks = vec![chunk_of::<Prop>("props")];
/// assert_eq!(chunks[0].name(), "props");
/// ```
#[must_use]
pub fn chunk_of<T>(name: impl Into<String>) -> Box<dyn SystemChunk>
where
    T: Serialize + DeserializeOwned + ComponentHash + 'static,
{
    chunk_ruled::<T, AnyRow>(name)
}

/// A rule over one row of a chunk, run as the row is read: `Ok` for a value a
/// file may hold, or the reason it may not, which a load reports as
/// [`ScnError::Parse`] at the row's place in the file — see the
/// [module docs](self).
///
/// Implemented on a marker type rather than on the component, so one rule can
/// serve every component a caller registers, and so this crate need not know
/// what the rule checks.
pub trait RowRule<T> {
    /// `Ok` for a row a file may hold, or why not, in words that name the
    /// field.
    ///
    /// # Errors
    ///
    /// The reason, which becomes the [`ScnError::Parse`] message.
    fn check(row: &T) -> Result<(), String>;
}

/// The rule [`chunk_of`] reads with: every row a component's `serde` reads is
/// one a file may hold.
struct AnyRow;

impl<T> RowRule<T> for AnyRow {
    fn check(_: &T) -> Result<(), String> {
        Ok(())
    }
}

/// The codec for a `System<T>` registered under `name`, refusing every row
/// `R` refuses as it is read — by [`SystemChunk::read`] from a chunk file and
/// by [`SystemChunk::attach_row`] from one row's text.
///
/// [`chunk_of`] with a rule; writing is the same, since a rule is about what
/// may be read back.
#[must_use]
pub fn chunk_ruled<T, R>(name: impl Into<String>) -> Box<dyn SystemChunk>
where
    T: Serialize + DeserializeOwned + ComponentHash + 'static,
    R: RowRule<T> + 'static,
{
    Box::new(ChunkOf::<T, R> {
        name: name.into(),
        component: PhantomData,
    })
}

/// One row read through the rule `R`: what a chunk file's rows and one row's
/// text are deserialised as, so a refused row fails inside `serde`, where ron
/// knows its line and column.
struct Ruled<T, R> {
    row: T,
    rule: PhantomData<fn() -> R>,
}

impl<'de, T, R> Deserialize<'de> for Ruled<T, R>
where
    T: Deserialize<'de>,
    R: RowRule<T>,
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let row = T::deserialize(deserializer)?;
        R::check(&row).map_err(serde::de::Error::custom)?;
        Ok(Self {
            row,
            rule: PhantomData,
        })
    }
}

struct ChunkOf<T, R> {
    name: String,
    component: PhantomData<fn() -> (T, R)>,
}

impl<T, R> fmt::Debug for ChunkOf<T, R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SystemChunk")
            .field("name", &self.name)
            .field("component", &type_name::<T>())
            .finish()
    }
}

impl<T, R> SystemChunk for ChunkOf<T, R>
where
    T: Serialize + DeserializeOwned + ComponentHash + 'static,
    R: RowRule<T> + 'static,
{
    fn name(&self) -> &str {
        &self.name
    }

    fn read(
        &self,
        world: &mut World,
        ids: &mut IdMap,
        key: &str,
        text: &str,
    ) -> Result<(), ScnError> {
        let file = self.parse(key, text)?;

        // Every row resolved to its entity first, attached second:
        // `World::spawn` and the borrow of the system out of the schedule are
        // both `&mut world`, so they cannot be held at once.
        let mut rows = Vec::with_capacity(file.entities.len());
        for (id, Ruled { row: data, .. }) in file.entities {
            let entity = match ids.entity(id) {
                Some(entity) => entity,
                None => {
                    let entity = world.spawn();
                    ids.bind(key, id, entity)?;
                    entity
                }
            };
            rows.push((entity, data));
        }
        let system = system_named::<T>(world, &self.name)?;
        for (entity, data) in rows {
            system.attach(entity, data);
        }
        Ok(())
    }

    fn write(&self, world: &mut World, ids: &IdMap) -> Result<String, ScnError> {
        let name = self.name.clone();
        let system = system_named::<T>(world, &name)?;

        // A `BTreeMap` and not a sort: the file's order is the id order, and
        // `System::iter_entities` yields storage order, which swap-remove makes
        // a function of attach/detach history.
        let mut rows: BTreeMap<SceneEntityId, &T> = BTreeMap::new();
        for (entity, data) in system.iter_entities() {
            let id = ids.id(entity).ok_or_else(|| ScnError::NoSceneId {
                system: name.clone(),
                entity: format!("{entity:?}"),
            })?;
            rows.insert(id, data);
        }

        let file = ChunkFile {
            system: name.clone(),
            entities: rows.into_iter().collect(),
        };
        ron::ser::to_string_pretty(&file, pretty()).map_err(|error| ScnError::Write {
            system: name,
            message: error.to_string(),
        })
    }

    fn row(&self, world: &mut World, entity: Entity) -> Result<Option<String>, ScnError> {
        let system = system_named::<T>(world, &self.name)?;
        let Some(data) = system.get(entity) else {
            return Ok(None);
        };
        row_text(&self.name, data).map(Some)
    }

    fn attach_row(&self, world: &mut World, entity: Entity, text: &str) -> Result<(), ScnError> {
        let data: Ruled<T, R> =
            ron::from_str(text).map_err(|error| ScnError::parse(&self.name, &error))?;
        system_named::<T>(world, &self.name)?.attach(entity, data.row);
        Ok(())
    }

    fn detach_row(&self, world: &mut World, entity: Entity) -> Result<Option<String>, ScnError> {
        // Written before it is taken out, so a component whose `Serialize`
        // refuses stays where it was rather than going with no row to show.
        let Some(row) = self.row(world, entity)? else {
            return Ok(None);
        };
        system_named::<T>(world, &self.name)?.detach(entity);
        Ok(Some(row))
    }

    fn rows(&self, key: &str, text: &str) -> Result<Vec<(SceneEntityId, String)>, ScnError> {
        let file = self.parse(key, text)?;
        file.entities
            .into_iter()
            .map(|(id, Ruled { row, .. })| Ok((id, row_text(&self.name, &row)?)))
            .collect()
    }
}

impl<T, R> ChunkOf<T, R>
where
    T: DeserializeOwned,
    R: RowRule<T>,
{
    /// `text` as this system's chunk: ron's refusal keyed by `key`, another
    /// system's chunk, or an id spelled twice are refused — what
    /// [`SystemChunk::read`] and [`SystemChunk::rows`] both read through.
    fn parse(&self, key: &str, text: &str) -> Result<ChunkFile<Ruled<T, R>>, ScnError> {
        let file: ChunkFile<Ruled<T, R>> =
            ron::from_str(text).map_err(|error| ScnError::parse(key, &error))?;
        if file.system != self.name {
            return Err(ScnError::Chunk {
                key: key.to_string(),
                declared: file.system,
                expected: self.name.clone(),
            });
        }
        let mut seen = BTreeSet::new();
        for (id, _) in &file.entities {
            // Checked here and not by the map: an id an earlier chunk bound is
            // this chunk's to attach to, and only a repeat within one chunk
            // would replace a row.
            if !seen.insert(*id) {
                return Err(ScnError::DuplicateId {
                    key: key.to_string(),
                    id: *id,
                });
            }
        }
        Ok(file)
    }
}

/// The `System<T>` in `world`'s schedule that is called `name`.
///
/// The name is the query, not the type: [`crcbl_ecs::World::system_mut`] finds
/// the first system of a type, and a scene whose manifest holds two systems of
/// one component would get the same array twice.
fn system_named<'w, T>(world: &'w mut World, name: &str) -> Result<&'w mut System<T>, ScnError>
where
    T: ComponentHash + 'static,
{
    world
        .schedule_mut()
        .iter_mut()
        .find(|system| system.name() == name)
        .and_then(|system| system.as_any_mut().downcast_mut::<System<T>>())
        .ok_or_else(|| ScnError::NoSystem {
            system: name.to_string(),
            component: type_name::<T>(),
        })
}

// ---------------------------------------------------------------------------
// The scene
// ---------------------------------------------------------------------------

/// A loaded scene: its name, the systems its directory holds, and its [`Env`].
///
/// The entities are not in here — they are in the [`World`] the loader spawned
/// them into, which is the whole point of a scene file. [`IdMap`] is what joins
/// the two.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    name: String,
    systems: Vec<String>,
    env: Env,
    /// What a person calls each named entity: `names.ron`, keyed by the id
    /// the chunks file the entity under.
    entity_names: BTreeMap<SceneEntityId, EntityName>,
}

impl Scene {
    /// The only format version this build reads or writes.
    ///
    /// **0, and it stays 0 until 1.0** — the rule
    /// `docs/notes/tooling.md` records for every format the engine owns.
    /// The header exists so a stale file fails loudly, not so it can be carried
    /// forward: a `.scn/` that no longer loads is re-authored, and there is no
    /// migration machinery before 1.0.
    pub const FORMAT: u32 = 0;

    /// A scene with nothing loaded into a world yet, for a caller that is
    /// building one to [`save`](Self::save) rather than reading one.
    #[must_use]
    pub fn new(name: impl Into<String>, systems: Vec<String>, env: Env) -> Self {
        Self {
            name: name.into(),
            systems,
            env,
            entity_names: BTreeMap::new(),
        }
    }

    /// Reads `dir` through `source` and spawns its entities into `world`.
    ///
    /// Reads exactly `dir/scene.ron`, `dir/env.ron`, and `dir/sys/<name>.ron`
    /// for each name the header's manifest lists, **in manifest order** — so
    /// the entity ids a `World` hands out are a function of the file rather
    /// than of the order `chunks` happens to be in — and then `dir/names.ron`
    /// if the header declares it, and not otherwise.
    ///
    /// `dir` may be `.` (or empty), which is what a [`crcbl_assets::DirSource`]
    /// rooted at the scene directory itself wants.
    ///
    /// # Errors
    ///
    /// [`ScnError`], every variant of which names the key it is about:
    /// a key that will not read, text that is not RON or is RON that is not
    /// this format (an unknown field included — every file type sets
    /// `deny_unknown_fields`), a `format` this build does not know, a manifest
    /// naming a system twice or naming one with no codec in `chunks`, a chunk
    /// whose declared system is not the one its file is named for, a chunk
    /// spelling one id twice, or a names file naming an id no chunk
    /// holds, an id twice, nothing at all, or text that is not an
    /// [`EntityName`].
    pub fn load(
        source: &dyn AssetSource,
        dir: &Path,
        chunks: &[Box<dyn SystemChunk>],
        world: &mut World,
    ) -> Result<(Self, IdMap), ScnError> {
        let prefix = dir.to_str().ok_or_else(|| ScnError::Read {
            key: dir.display().to_string(),
            source: StorageError::InvalidPath(dir.to_path_buf()),
        })?;

        let header_key = join_key(prefix, "scene.ron");
        let text = read_text(source, &header_key)?;
        let header: SceneFile =
            ron::from_str(&text).map_err(|error| ScnError::parse(&header_key, &error))?;
        if header.format != Self::FORMAT {
            return Err(ScnError::Format {
                key: header_key,
                found: header.format,
                expected: Self::FORMAT,
            });
        }

        let env_key = join_key(prefix, "env.ron");
        let text = read_text(source, &env_key)?;
        let env: Env = ron::from_str(&text).map_err(|error| ScnError::parse(&env_key, &error))?;

        // Before any chunk is read: a system read twice would attach its rows
        // over themselves, which an entity spanning two systems makes
        // indistinguishable from a scene that means it.
        let mut listed = BTreeSet::new();
        for name in &header.systems {
            if !listed.insert(name.as_str()) {
                return Err(ScnError::RepeatedSystem {
                    key: header_key,
                    system: name.clone(),
                });
            }
        }

        let mut ids = IdMap::new();
        for name in &header.systems {
            let codec = codec_named(chunks, name)?;
            let key = join_key(prefix, &format!("sys/{name}.ron"));
            let text = read_text(source, &key)?;
            codec.read(world, &mut ids, &key, &text)?;
        }

        // After the chunks, so a name is checked against the ids they hold.
        let entity_names = if header.names {
            let key = join_key(prefix, NAMES_KEY);
            let text = read_text(source, &key)?;
            names::read(&key, &text, &ids)?
        } else {
            BTreeMap::new()
        };

        Ok((
            Self {
                name: header.name,
                systems: header.systems,
                env,
                entity_names,
            },
            ids,
        ))
    }

    /// The files this scene is, keyed **relative to the scene directory** —
    /// `scene.ron`, `env.ron`, `sys/<name>.ron`, and `names.ron` when an entity
    /// is named.
    ///
    /// Returns the text rather than writing it: no engine crate performs
    /// synchronous IO, and a caller that wants a directory joins each key onto
    /// its root. Keys are asset keys and so are always `/`-separated, for the
    /// reason [`crcbl_store::web::canonical_key`] gives at length — `Path`'s
    /// separator is the host's, and a key written on Windows would not be one
    /// anywhere else.
    ///
    /// **Byte-identical for equal scenes, on every platform.** Fields print in
    /// struct order because that is the order serde's derive visits them,
    /// entities print in [`SceneEntityId`] order because [`IdMap`] is sorted,
    /// floats print through Rust's own shortest-round-trip `Display` (which is
    /// `core`'s `flt2dec` and not a libm that varies by platform), and the
    /// newline is pinned to `\n` rather than left to
    /// [`ron::ser::PrettyConfig`]'s default of `\r\n` on Windows. Nothing here
    /// carries a timestamp or any editor-session state.
    ///
    /// [`crcbl_store::web::canonical_key`]: https://docs.rs/crcbl-store
    ///
    /// # Errors
    ///
    /// [`ScnError`] if the manifest names a system with no codec in `chunks` or
    /// none in `world`, or if an entity attached to one of them was never given
    /// a [`SceneEntityId`] — a save that silently dropped such a row is the
    /// failure this refusal exists to prevent — or [`ScnError::NameOfNoEntity`]
    /// if a name is held for an id `ids` does not, which would be a file the
    /// loader refuses.
    pub fn save(
        &self,
        world: &mut World,
        ids: &IdMap,
        chunks: &[Box<dyn SystemChunk>],
    ) -> Result<BTreeMap<String, String>, ScnError> {
        let names = names::write(NAMES_KEY, &self.entity_names, ids)?;
        let header = SceneFile {
            format: Self::FORMAT,
            name: self.name.clone(),
            systems: self.systems.clone(),
            names: names.is_some(),
        };
        let mut files = BTreeMap::new();
        files.insert("scene.ron".to_string(), to_ron(&header));
        files.insert("env.ron".to_string(), to_ron(&self.env));
        if let Some(text) = names {
            files.insert(NAMES_KEY.to_string(), text);
        }
        for name in &self.systems {
            let codec = codec_named(chunks, name)?;
            files.insert(format!("sys/{name}.ron"), codec.write(world, ids)?);
        }
        Ok(files)
    }

    /// The scene's name, as its header spells it.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Names the scene `name`, which the next [`save`](Self::save) writes
    /// into the header, and hands back the name it had.
    ///
    /// What a tool giving a new scene the name of the directory it is first
    /// saved into calls. Like [`Scene::new`]'s, the name is not checked: the
    /// header carries any string.
    pub fn set_name(&mut self, name: impl Into<String>) -> String {
        std::mem::replace(&mut self.name, name.into())
    }

    /// The manifest: the systems whose chunk files this scene is made of, in
    /// the order they are read and written.
    #[must_use]
    pub fn systems(&self) -> &[String] {
        &self.systems
    }

    /// Adds `name` at the end of the manifest, so the next
    /// [`save`](Self::save) writes its chunk file; `false`, changing nothing,
    /// for a system the manifest already lists — a manifest naming one twice
    /// is one [`load`](Self::load) refuses.
    ///
    /// What a tool putting a component in a system the scene did not have
    /// calls first. Not checked against a codec: a save refuses a system with
    /// none, as a load does.
    pub fn list_system(&mut self, name: impl Into<String>) -> bool {
        self.list_system_at(self.systems.len(), name)
    }

    /// [`list_system`](Self::list_system), at position `index` of the
    /// manifest rather than its end — what undoing an
    /// [`unlist_system`](Self::unlist_system) needs, since the manifest's
    /// order is the order its chunks are read and written in, and a system
    /// put back at the end would save a different `scene.ron`.
    ///
    /// # Panics
    ///
    /// If `index` is past the manifest's end, as [`Vec::insert`] does: a
    /// position is the caller's to read off [`systems`](Self::systems).
    pub fn list_system_at(&mut self, index: usize, name: impl Into<String>) -> bool {
        let name = name.into();
        if self.systems.contains(&name) {
            return false;
        }
        self.systems.insert(index, name);
        true
    }

    /// Takes `name` out of the manifest, and says whether it was listed.
    ///
    /// The world is not consulted: rows still in that system are left out of
    /// the next save, so a caller takes them out first — the inverse of
    /// [`list_system`](Self::list_system) for a system that never gained a
    /// row is the case it is for, and of
    /// [`list_system_at`](Self::list_system_at) at the position it held for
    /// one that held a place inside the manifest.
    pub fn unlist_system(&mut self, name: &str) -> bool {
        let before = self.systems.len();
        self.systems.retain(|listed| listed != name);
        self.systems.len() != before
    }

    /// The camera and ambience `env.ron` carries.
    #[must_use]
    pub fn env(&self) -> &Env {
        &self.env
    }

    /// The [`Env`], to change before a [`save`](Self::save).
    pub fn env_mut(&mut self) -> &mut Env {
        &mut self.env
    }

    /// What `id` is called, if it is named.
    #[must_use]
    pub fn entity_name(&self, id: SceneEntityId) -> Option<&EntityName> {
        self.entity_names.get(&id)
    }

    /// Every named entity's name, in id order.
    #[must_use]
    pub const fn entity_names(&self) -> &BTreeMap<SceneEntityId, EntityName> {
        &self.entity_names
    }

    /// Names `id` `name`, or takes its name away with [`None`], and hands back
    /// the name it had.
    ///
    /// Not checked against a world: the scene does not hold the entities, so
    /// [`save`](Self::save) is where a name for an id nothing holds is refused.
    pub fn set_entity_name(
        &mut self,
        id: SceneEntityId,
        name: Option<EntityName>,
    ) -> Option<EntityName> {
        match name {
            Some(name) => self.entity_names.insert(id, name),
            None => self.entity_names.remove(&id),
        }
    }
}

/// The codec registered for `name`, or the refusal that names it.
fn codec_named<'c>(
    chunks: &'c [Box<dyn SystemChunk>],
    name: &str,
) -> Result<&'c dyn SystemChunk, ScnError> {
    chunks
        .iter()
        .find(|codec| codec.name() == name)
        .map(AsRef::as_ref)
        .ok_or_else(|| ScnError::NoCodec {
            system: name.to_string(),
        })
}

/// `prefix/name`, or `name` when the prefix is the scene directory itself.
///
/// String-joined rather than [`Path::join`]ed because the result is an asset
/// key, which is a URL path on every host — `Path`'s separator is the host's,
/// and a key joined on Windows would not be a key anywhere else.
///
/// An empty prefix needs the first arm: `/scene.ron` has an empty leading
/// component and every source refuses it. A prefix of `.` does not, and
/// deliberately has no arm of its own — `crcbl_store::web::canonical_key` drops
/// a `.` component, so `./scene.ron` and `scene.ron` are one key at both ends.
fn join_key(prefix: &str, name: &str) -> String {
    let prefix = prefix.trim_end_matches('/');
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    }
}

/// The bytes at `key`, as text.
fn read_text(source: &dyn AssetSource, key: &str) -> Result<String, ScnError> {
    let bytes = source
        .read(Path::new(key))
        .map_err(|source| ScnError::Read {
            key: key.to_string(),
            source,
        })?;
    String::from_utf8(bytes).map_err(|error| ScnError::Read {
        key: key.to_string(),
        source: StorageError::Other(format!("not UTF-8: {error}")),
    })
}

/// Writes one of this module's own types.
///
/// `expect` for the reason `crcbl_render::stack::CameraStack::to_ron` gives:
/// [`SceneFile`], [`Env`] and the names file are strings, integers, floats,
/// booleans and sequences, and
/// ron's serializer has no failing path over those. A *component* is a caller's
/// type and can fail, which is why [`SystemChunk::write`] returns a `Result`
/// and this does not.
fn to_ron<T: Serialize>(value: &T) -> String {
    ron::ser::to_string_pretty(value, pretty())
        .expect("a scene header, its env and its names have no serializer path that can fail")
}

/// The one writer configuration, so nothing that later writes a chunk can
/// disagree with [`Scene::save`] about what a file looks like.
///
/// A third copy of the three lines `crcbl_render::stack::CameraStack::pretty`
/// and `crcbl_inventory::catalog::Catalog::pretty` already are, rather than a
/// shared helper: the three crates share no dependency that could hold one, and
/// what they actually share is the reason — [`ron::ser::PrettyConfig`]'s default
/// newline is `\r\n` on Windows.
fn pretty() -> ron::ser::PrettyConfig {
    ron::ser::PrettyConfig::new()
        .new_line("\n")
        .indentor("    ")
        .struct_names(true)
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Why a directory is not a scene, or a world is not one that can be written.
///
/// Every variant names the key or the system it is about, because the caller
/// showing this to a person is showing them which file to open.
#[derive(Debug, crcbl_error::Error)]
pub enum ScnError {
    /// A key would not read, or its bytes are not text.
    #[error("reading `{key}`: {source}")]
    Read {
        /// The asset key that failed.
        key: String,
        /// What the source said.
        source: StorageError,
    },

    /// The text is not RON, or is RON that is not this file's type — an unknown
    /// field included, since every file type sets `deny_unknown_fields`.
    ///
    /// The position is ron's own, and the message is ron's verbatim, which is
    /// what carries the offending field's name.
    #[error("`{key}` line {line}, column {column}: {message}")]
    Parse {
        /// The asset key the text came from.
        key: String,
        /// The line ron stopped at, 1-based.
        line: usize,
        /// The column of that line, 1-based as ron counts it.
        column: usize,
        /// What ron said, without the position it said it at.
        message: String,
    },

    /// The header declares a format this build does not read.
    ///
    /// See [`Scene::FORMAT`] for why there is no migration path behind this.
    #[error("`{key}` is scene format {found}; this build reads format {expected}")]
    Format {
        /// The header's key.
        key: String,
        /// The version the file declares.
        found: u32,
        /// [`Scene::FORMAT`].
        expected: u32,
    },

    /// The manifest names a system the caller registered no [`SystemChunk`]
    /// for.
    ///
    /// An error rather than a skip: a scene that loaded with a third of its
    /// entities missing is worse than one that did not load.
    #[error("the scene's manifest names the system `{system}`, which has no registered codec")]
    NoCodec {
        /// The manifest entry.
        system: String,
    },

    /// A chunk reload named a system the scene's manifest does not list, so
    /// the scene holds no chunk of it to read again ([`Scene::reload_chunk`]).
    #[error(
        "the scene's manifest does not list the system `{system}`, so it has no chunk to reload"
    )]
    Unlisted {
        /// The system named.
        system: String,
    },

    /// A chunk file declares a system that is not the one it was read as.
    #[error("`{key}` is the chunk of system `{declared}`, read as `{expected}`")]
    Chunk {
        /// The chunk's key.
        key: String,
        /// What its `system` field says.
        declared: String,
        /// The manifest entry it was read for.
        expected: String,
    },

    /// The world's schedule holds no `System<T>` under that name.
    #[error("no system named `{system}` holding `{component}` is registered in the world")]
    NoSystem {
        /// The manifest entry.
        system: String,
        /// The component type the codec was built for.
        component: &'static str,
    },

    /// Two rows of one file claim one [`SceneEntityId`]: two rows of a chunk,
    /// which would be two components of one system for one entity, or two
    /// names in a names file.
    ///
    /// The same id in **two** chunks is not this: it is one entity in two
    /// systems — see the [module docs](self).
    #[error("`{key}` reuses the scene entity id {id}")]
    DuplicateId {
        /// The chunk's key.
        key: String,
        /// The id claimed twice.
        id: SceneEntityId,
    },

    /// The header's manifest names one system twice, so its chunk would be
    /// read over itself.
    #[error("`{key}` lists the system `{system}` twice")]
    RepeatedSystem {
        /// The header's key.
        key: String,
        /// The system named twice.
        system: String,
    },

    /// An entity attached to a manifest system was never given an id, so the
    /// writer has nothing to file it under.
    ///
    /// [`IdMap::assign`] is what an entity spawned after load needs.
    #[error("system `{system}` holds {entity}, which has no scene entity id")]
    NoSceneId {
        /// The system being written.
        system: String,
        /// The entity's `Debug` form, which carries its index and generation.
        entity: String,
    },

    /// A component's own `Serialize` refused.
    #[error("writing system `{system}`: {message}")]
    Write {
        /// The system being written.
        system: String,
        /// What ron said.
        message: String,
    },

    /// A name is held for an id no chunk holds: in a names file being read,
    /// or in a scene being written after its entity went.
    #[error("`{key}` names the scene entity id {id}, which the scene does not hold")]
    NameOfNoEntity {
        /// The names file's key.
        key: String,
        /// The id named.
        id: SceneEntityId,
    },

    /// A names file holds text that is not an [`EntityName`].
    #[error("`{key}` names the scene entity id {id} with text that is not a name: {error}")]
    Name {
        /// The names file's key.
        key: String,
        /// The id the text was for.
        id: SceneEntityId,
        /// Which rule the text breaks.
        error: NameError,
    },

    /// The header declares a names file and the file names nothing — which
    /// the writer never writes, so the header and the file disagree.
    #[error("`{key}` names no entity, though the scene's header declares it")]
    NoNames {
        /// The names file's key.
        key: String,
    },
}

impl ScnError {
    /// Reduce ron's [`SpannedError`](ron::error::SpannedError) to the key, the
    /// position and the message, so a caller reporting it need not depend on
    /// ron's types. The same shape `crcbl_render::stack::StackError` has.
    fn parse(key: &str, error: &ron::error::SpannedError) -> Self {
        Self::Parse {
            key: key.to_string(),
            line: error.span.start.line,
            column: error.span.start.col,
            message: error.code.to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
