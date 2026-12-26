//! The thing being edited: a scene, the world it was loaded into, what is
//! selected, and the history of what has been done to it — and the server
//! that lets several clients edit one ([`EditServer`]), and a client's copy
//! of what it serves ([`SceneFollower`]).
//!
//! Everything in this module runs **without a device and without a window**,
//! which is `docs/editor.md`'s "nothing editor-side may be GUI-only"
//! applied: the pick, the command, its inverse and the save are all methods
//! here, and the editor's app (`apps/editor`) is a loop that calls them. The
//! gates hold this half; the windowed harness holds the other.
//!
//! # Why it lives in the umbrella (decided 2026-10-04)
//!
//! It was `apps/editor`'s `document` module, and moved here so that the
//! editor, the `crcbl` CLI and the edit server share one implementation: a
//! crate under `crates/` cannot depend on an app, and a second document
//! written for the CLI would be a second set of rules. The editor re-exports
//! it from its old paths. **It names no component type**: the vocabulary a
//! document opens with is a [`Registry`] its caller builds, so the editor's
//! own greybox block and the games' components stay with the caller.
//!
//! # The five verbs
//!
//! * [`Document::open`] — a `.scn/` directory through any [`AssetSource`],
//!   into a [`World`] of this document's own.
//! * [`Document::pick`] — a ray, through [`PhysicsSystem::cast_ray`], to the
//!   [`SceneEntityId`] under it.
//! * [`Document::apply`] — one [`EditCommand`], recorded with the inverse it
//!   produced.
//! * [`Document::undo`] / [`Document::redo`] — the log, walked.
//! * [`Document::files`] — the scene as text, byte-stably, and
//!   [`Document::save_to`] the same text written to a directory;
//!   [`Document::save_as`] makes that directory the document's own, and
//!   [`Document::new_scene`] starts from nothing (`scene_edit::origin`).
//!
//! A chunk file changed on disk is read again with
//! [`Document::reload_chunk`], as one entry of the history, and the whole
//! scene with [`Document::revert`] — see `reload`'s module docs for what
//! each changes and when a reload asks first.
//!
//! And a sixth that is not an edit: [`Document::play`] runs the scene with its
//! games' modules until [`Document::stop`] puts it back exactly as it was —
//! see `play`'s own module docs, and why every edit is refused in between.
//! A client's copy of a served scene routes its edits rather than applying
//! them ([`Document::route_edits`]): they go to the server, and come back as
//! the notices the copy follows — see `route`'s module docs.
//!
//! # What "dirty" means here
//!
//! The position the log stands at, against the position it stood at when the
//! document was last saved — not a flag. Undoing back to a saved state is
//! **clean**, which a flag could not say and which this module's
//! `the_dirty_marker_follows_the_logs_position` holds.

use std::collections::{BTreeMap, BTreeSet, HashSet, btree_map};
use std::fmt;
use std::path::{Path, PathBuf};

use crate::assets::{AssetSource, MemorySource};
use crate::ecs::{Entity, World};
use crate::math::{DVec3, Vec3};
use crate::phys::{ColliderComponent, PhysicsSystem, Ray, RigidBody, Transform};
use crate::reflect::{PathError, Reflect, Value, get_path, restore_path, set_path};
use crate::registry::{FieldError, OrientedBox, Registry};
use crate::render::ViewRay;
use crate::scene::scn::{EntityName, IdMap, NameError, Scene, SceneEntityId, ScnError};
use crate::scene_mesh::{MeshLibrary, MeshProblem};
use crate::store::{NativeStorage, StorageError, StorageSource};
use crate::ui::tree::{FieldEdit, VariantEdit};

use crate::scene::edit::{
    EditCommand, EditOp, Gesture, SystemRow, UndoLog, offset_value, set_property, set_variant,
};

use loading::{load, memory_source, narrow, sync_colliders, sync_scene_colliders, widen};
use perform::Performed;

pub mod clipboard;
mod editing;
mod environment;
mod error;
mod field;
pub mod follow;
mod history;
mod loading;
mod lock;
mod meshes;
mod naming;
mod origin;
mod ownership;
mod perform;
mod picking;
mod play;
mod recovery;
mod reload;
mod route;
mod selection;
pub mod serve;
mod systems;
mod validation;
#[cfg(not(target_arch = "wasm32"))]
mod watch;

pub use environment::Environment;
pub use error::EditError;
pub use field::text_of;
pub use follow::SceneFollower;
pub use history::{HISTORY, HistoryError, MAX_HISTORY_BYTES, MAX_HISTORY_ENTRIES};
pub use loading::asset_root;
pub use lock::{SCENE_LOCK, SceneLock, lock_scene};
pub use origin::{NEW_SCENE_ENV_RON, UNTITLED, empty_source, open_target, save_target};
pub use play::{Hit, PlayState};
pub use recovery::{
    IN_USE_SUFFIX, InUse, KEEP_NEWEST, MAX_AGE, Pruned, RECOVERY_DIR, RecoveryCopy, SIDECAR,
    list_copies, mark_in_use, prune_copies, remove_copy,
};
pub use reload::{OverEdits, Reloaded};
pub use route::RoutedEdit;
pub use serve::{EditServer, SERVER_AUTHOR, refusal_of};
pub use systems::{IN_SCENE, SystemGroup, UNGROUPED};
#[cfg(not(target_arch = "wasm32"))]
pub use watch::ChunkWatch;

/// A loaded scene and everything the editor knows about it.
#[derive(Debug)]
pub struct Document {
    world: World,
    scene: Scene,
    ids: IdMap,
    /// The vocabulary this document was opened with: the codec, the system, the
    /// `&mut dyn Reflect` and the placement, per chunk name.
    ///
    /// Held rather than borrowed, so a `Document` has no lifetime and two of them
    /// can be open on different vocabularies. It is a handful of function
    /// pointers per component — see [`crate::registry::Registry`].
    registry: Registry,
    /// Which [`SceneEntityId`]s are selected, in the order they joined, the
    /// primary last — see `scene_edit::selection`. Ids rather than
    /// [`Entity`]s for [`EditCommand`]'s reason: they are what survives a
    /// reload.
    selection: Vec<SceneEntityId>,
    /// The history, which also remembers the entry the document was last
    /// written at ([`UndoLog::mark_saved`]): its empty state for one loaded
    /// and not saved, so a document nobody has edited opens clean, and nothing
    /// for a recovery copy read back, whose edits are saved nowhere until it
    /// is written somewhere ([`Document::open_recovery`]).
    log: UndoLog,
    /// The recovery copy this document was read back from, until the caller
    /// takes it to remove once a save-as has put the scene somewhere of its
    /// own — see [`Document::take_recovered`]. [`None`] for anything else.
    recovered: Option<PathBuf>,
    /// Where the recovery copy this document was read from said its scene
    /// lived — see [`Document::recorded_origin`]. [`None`] for anything else.
    recorded_origin: Option<PathBuf>,
    /// What [`Document::open_recovery`] passed over in the copy's record,
    /// until the caller takes it — see [`Document::take_recovery_notes`].
    recovery_notes: Vec<String>,
    /// Why [`Document::open_with_history_or_fresh`] read no history from
    /// beside the scene, until the caller takes it — see
    /// [`Document::take_history_refusal`]. [`None`] for anything else.
    history_refusal: Option<HistoryError>,
    /// How many times an entity has entered or left this document — see
    /// [`Document::membership`].
    membership: u64,
    /// How many times an entity's name has changed — see
    /// [`Document::naming`].
    naming: u64,
    /// The last [`Gesture`] [`Document::begin_gesture`] handed out.
    gestures: u64,
    /// Where [`Document::save_to`] writes when it is not told otherwise: the
    /// directory this document was opened from, or [`None`] for one opened out
    /// of a compiled-in source.
    origin: Option<PathBuf>,
    /// The files of [`origin`](Self::origin) this document stands behind: the
    /// ones its manifest named when it was opened, and every one a save has
    /// written there since and not removed — so the only files a save there
    /// may remove. Empty for a document with no origin. See
    /// `scene_edit::ownership`.
    owned: BTreeSet<String>,
    /// The lock this document holds on [`origin`](Self::origin), while a
    /// program editing it took one — see `scene_edit::lock`. Only ever on
    /// the document's own directory: whatever moves the origin lets it go.
    lock: Option<SceneLock>,
    /// What each file of [`owned`](Self::owned) held in
    /// [`origin`](Self::origin) when the document last read or wrote it, as
    /// its digest — what a save there checks the directory against, and what
    /// a chunk reload tells the document's own writing by. [`None`] for a
    /// document with no origin. See `scene_edit::lock`.
    on_disk: Option<lock::DiskDigests>,
    /// The scene as it stood when play began, and what is running it — or
    /// [`None`] while editing. See [`Document::play`].
    play: Option<play::Session>,
    /// Where a mesh's asset key is read from — see [`Document::set_assets`].
    assets: Box<dyn AssetSource>,
    /// Where [`assets`](Self::assets) came from, which says whether a save-as
    /// moves it — see `scene_edit::origin`.
    asset_root: origin::AssetRoot,
    /// Every asset a mesh has been measured from, each imported once.
    meshes: MeshLibrary,
    /// What the last resolve could not measure — see
    /// [`Document::mesh_problems`].
    mesh_problems: Vec<MeshProblem>,
    /// How many resolves have moved a mesh's box — see
    /// [`Document::measures`].
    measures: u64,
    /// The edits held for a server instead of applied, while this document
    /// is a client's copy of a served scene — or [`None`] while edits apply
    /// here. See `scene_edit::route`.
    routed: Option<Vec<RoutedEdit>>,
}

impl Document {
    /// Opens the `.scn/` directory at `dir`, read through `source`, with the
    /// components `registry` knows.
    ///
    /// The world is this document's: the systems are registered here, the
    /// entities are spawned here, and nothing else holds a handle into it. That
    /// is what makes opening again the whole of "revert" and the whole of
    /// [`Document::stop`] — play's restore is this load, run over the text the
    /// scene was saved as when play began, rather than a snapshot of the world.
    ///
    /// **The registry is the vocabulary and there is no other.** The systems a
    /// scene loads into, the codecs its chunks are read with, the component an
    /// edit is applied to and the box a selection is drawn as all come out of the
    /// same entries, so a component registered for one of them cannot be missing
    /// from another.
    ///
    /// # Errors
    ///
    /// [`EditError::Scene`], which names the key or the system it is about: a
    /// file that is not there, text that is not this format, a header this build
    /// does not read, or a manifest naming a system `registry` has no entry for
    /// — which is [`ScnError::NoCodec`], and is a refusal naming that system
    /// rather than a scene opened with a third of its entities missing.
    pub fn open(
        source: &dyn AssetSource,
        dir: &Path,
        registry: Registry,
    ) -> Result<Self, EditError> {
        let (world, scene, ids) = load(source, dir, &registry)?;
        let mut document = Self {
            world,
            scene,
            ids,
            registry,
            selection: Vec::new(),
            log: UndoLog::new(),
            recovered: None,
            recorded_origin: None,
            recovery_notes: Vec::new(),
            history_refusal: None,
            membership: 0,
            naming: 0,
            gestures: 0,
            origin: None,
            owned: BTreeSet::new(),
            lock: None,
            on_disk: None,
            play: None,
            assets: Box::new(MemorySource::new()),
            asset_root: origin::AssetRoot::Unset,
            meshes: MeshLibrary::new(),
            mesh_problems: Vec::new(),
            measures: 0,
            routed: None,
        };
        document.log.mark_saved();
        document.resolve_meshes();
        Ok(document)
    }

    /// Opens the scene directory at `path` on this machine's filesystem.
    ///
    /// The document remembers where it came from, so [`Document::save`] writes
    /// back over it, and reads its meshes' assets from [`asset_root`] of it
    /// until [`Document::set_assets`] says otherwise. It owns the files the
    /// manifest there names, so a save that stops writing one of them removes
    /// it — and owns nothing else in the directory.
    ///
    /// # Errors
    ///
    /// As [`Document::open`].
    pub fn open_dir(path: impl Into<PathBuf>, registry: Registry) -> Result<Self, EditError> {
        let path = path.into();
        // Rooted at the scene directory itself and read with an empty prefix,
        // which is what `apps/breakout`'s `Board::read_dir` does and for the
        // same reason: `DirSource` refuses an absolute key and a `..`, so the
        // root is how a caller says where the scene is.
        let source = crate::assets::DirSource::at(path.clone());
        let mut document = Self::open(&source, Path::new(""), registry)?;
        document.follow_asset_root(&path);
        // The files the scene as loaded would write are exactly the files its
        // manifest names, spelled the way the writer spells them.
        document.owned = document.files()?.into_keys().collect();
        document.origin = Some(path);
        document.record_disk();
        Ok(document)
    }

    /// The vocabulary this document was opened with.
    #[must_use]
    pub const fn registry(&self) -> &Registry {
        &self.registry
    }

    /// The systems the scene's manifest lists, in the order their chunks are
    /// saved in — the [`outline`](Self::outline)'s groups, empty ones too.
    #[must_use]
    pub fn manifest(&self) -> &[String] {
        self.scene.systems()
    }

    /// The map between the scene's ids and this document's entities.
    #[must_use]
    pub const fn ids(&self) -> &IdMap {
        &self.ids
    }

    /// The world the scene is loaded into: the registry's systems, this
    /// tool's picking physics, and while playing whatever the games' modules
    /// spawned.
    #[must_use]
    pub const fn world(&self) -> &World {
        &self.world
    }

    /// [`world`](Self::world), to write. **A write through it bypasses the
    /// history**, as a write through [`component`](Self::component) does: it
    /// is for reading what a [`Registry`] answers only through a `&mut World`,
    /// and for a caller that adds a system of its own, as a test does.
    pub const fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// The scene's name, as its header spells it.
    #[must_use]
    pub fn name(&self) -> &str {
        self.scene.name()
    }

    /// Where this document was opened from, if it was opened from a directory.
    #[must_use]
    pub fn origin(&self) -> Option<&Path> {
        self.origin.as_deref()
    }

    /// The entities this document holds, grouped by the system whose chunk file
    /// they came out of and in the order that file spells them — **each entity
    /// once**, under the first system in manifest order that holds it.
    ///
    /// The outliner's rows, grouped by system, the natural shape of scene
    /// files. Once rather than under every system holding it, because a row is
    /// the entity: selecting it selects the entity, and the inspector shows
    /// each of its systems ([`systems_of`](Self::systems_of)).
    #[must_use]
    pub fn outline(&mut self) -> Vec<(String, Vec<SceneEntityId>)> {
        let systems = self.scene.systems().to_vec();
        // Disjoint field borrows, spelled as two bindings so the closure below
        // does not capture the whole of `self`.
        let ids = &self.ids;
        let world = &mut self.world;
        let registry = &self.registry;
        let mut listed = HashSet::new();
        systems
            .into_iter()
            .map(|system| {
                let entities = registry
                    .entities(world, ids, &system)
                    .into_iter()
                    .filter_map(|entity| ids.id(entity))
                    .filter(|id| listed.insert(*id))
                    .collect();
                (system, entities)
            })
            .collect()
    }

    /// Every entity `system` holds, in the order its chunk file spells them —
    /// those the [`outline`](Self::outline) files under another system too.
    /// Empty for a system the scene does not list.
    #[must_use]
    pub fn entities_in(&mut self, system: &str) -> Vec<SceneEntityId> {
        self.registry
            .entities(&mut self.world, &self.ids, system)
            .into_iter()
            .filter_map(|entity| self.ids.id(entity))
            .collect()
    }

    /// How many entities the document holds.
    #[must_use]
    pub fn entity_count(&self) -> usize {
        self.ids.len()
    }

    /// A number that moves every time an entity enters or leaves the document,
    /// or enters or leaves one of its systems — a spawn, a delete, an attach, a
    /// detach, and any of them undone or redone.
    ///
    /// What a view of the entity list re-reads on. Not
    /// [`entity_count`](Self::entity_count): a delete followed by a duplicate
    /// leaves the count where it was and the list different, and an attach or a
    /// detach can move an entity to another system's group in the
    /// [`outline`](Self::outline) or take away what places it.
    #[must_use]
    pub const fn membership(&self) -> u64 {
        self.membership
    }

    /// What the leaf `path` names inside `id`'s component in `system` currently
    /// holds.
    ///
    /// The read half of an [`EditCommand`], through the same
    /// [`crate::reflect`] path resolution the write goes through: a caller
    /// building a *relative* edit — a nudge — reads the value here and sends an
    /// absolute command, so the command stays exact and its inverse stays
    /// exact with it.
    ///
    /// # Errors
    ///
    /// [`EditError::NoEntity`] for an id this document does not hold,
    /// [`EditError::NotAttached`] for a system that does not hold it, or
    /// [`EditError::Path`] if the path names nothing or stops short of a leaf.
    pub fn read(
        &mut self,
        id: SceneEntityId,
        system: &str,
        path: &str,
    ) -> Result<Value, EditError> {
        Ok(get_path(self.component_of(id, system)?, path)?)
    }

    /// The component the entity `id` names has in `system`, as the editable
    /// value a panel draws: [`crate::registry`]'s `&mut dyn Reflect`, which is
    /// the same one an [`EditCommand`] is applied to.
    ///
    /// [`None`] for an id this document does not hold, and for a system that
    /// does not hold it.
    pub fn component(&mut self, id: SceneEntityId, system: &str) -> Option<&mut dyn Reflect> {
        self.component_of(id, system).ok()
    }

    /// [`component`](Self::component), saying why there is none.
    fn component_of(
        &mut self,
        id: SceneEntityId,
        system: &str,
    ) -> Result<&mut dyn Reflect, EditError> {
        let entity = self.ids.entity(id).ok_or(EditError::NoEntity(id))?;
        self.registry
            .component(&mut self.world, system, entity)
            .ok_or_else(|| EditError::NotAttached {
                entity: id,
                system: system.to_owned(),
            })
    }

    /// The history.
    #[must_use]
    pub const fn log(&self) -> &UndoLog {
        &self.log
    }

    /// Whether there are edits the document has not been saved at.
    ///
    /// Whether the log stands off the entry the last save was taken at
    /// ([`UndoLog::is_saved`]) — so undoing back to a saved state is clean,
    /// redoing away from it is dirty again, and an edit that drops the saved
    /// entry is dirty until the next save, wherever the log then stands.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        !self.log.is_saved()
    }

    /// The title bar text: the scene's name with a marker while
    /// [`is_dirty`](Self::is_dirty).
    ///
    /// A leading `*`, which is what every editor that has ever had a title bar
    /// uses and what a person already reads without being told.
    #[must_use]
    pub fn title(&self) -> String {
        let marker = if self.is_dirty() { "*" } else { "" };
        format!("{marker}{} — crcbl editor", self.scene.name())
    }

    /// The files this scene is, keyed relative to the scene directory.
    ///
    /// [`crate::scene::scn::Scene::save`]'s text: byte-identical for equal
    /// scenes on every platform, carrying no timestamp and no editor-session
    /// state. Taking it as text rather than writing it is what lets a test
    /// compare a round trip without a directory.
    ///
    /// # Errors
    ///
    /// [`EditError::Scene`] if an entity attached to a system was never given a
    /// [`SceneEntityId`] — a save that silently dropped such a row is the
    /// failure that refusal exists to prevent.
    pub fn files(&mut self) -> Result<BTreeMap<String, String>, EditError> {
        Ok(self
            .scene
            .save(&mut self.world, &self.ids, &self.registry.codecs())?)
    }

    /// Writes [`files`](Self::files) into the directory at `dir`, and marks the
    /// document saved.
    ///
    /// Through [`crate::store::NativeStorage`] rather than `std::fs` directly:
    /// it refuses a key that would escape the root, creates the `sys/`
    /// subdirectory, and writes through
    /// [`crate::store::write_atomic`] — so an interrupted save leaves the
    /// previous chunk rather than half of a new one.
    ///
    /// **Into the document's own directory** ([`origin`](Self::origin)), a save
    /// then removes every chunk the document owned there and no longer writes
    /// — a system unlisted, the last name cleared — and nothing else: not a file
    /// a person put beside the scene, not a chunk the manifest never named.
    /// The removal comes only after every file landed, so a save that fails
    /// part way loses no chunk the old manifest still names.
    ///
    /// **Into any other directory** it is a copy: it writes nothing if a file it
    /// would write is already there, and it removes nothing. See
    /// `scene_edit::ownership` for both rules.
    ///
    /// # Errors
    ///
    /// [`EditError::Scene`] as [`files`](Self::files), [`EditError::Occupied`]
    /// for a copy that would overwrite, [`EditError::Write`] naming the key that
    /// would not write, or [`EditError::Remove`] naming the one that would not
    /// go. **The document is marked saved only when every file landed and every
    /// file it stopped writing is gone**, so a partial save leaves the dirty
    /// marker up. [`EditError::Playing`] in play mode, writing nothing: a played
    /// state is not the scene that was authored.
    pub fn save_to(&mut self, dir: impl AsRef<Path>) -> Result<(), EditError> {
        self.write(dir.as_ref()).map(|_| ())
    }

    /// [`save_to`](Self::save_to)'s body, handing back the keys it wrote — what
    /// a save-as adopts as the files it owns in its new directory.
    fn write(&mut self, dir: &Path) -> Result<BTreeSet<String>, EditError> {
        self.refuse_in_play()?;
        let files = self.files()?;
        let storage = NativeStorage::at(dir.to_path_buf());
        let own = self
            .origin
            .as_deref()
            .is_some_and(|origin| ownership::same_dir(origin, dir));
        if own {
            self.refuse_changed_on_disk(dir)?;
        } else {
            ownership::refuse_occupied(&storage, &files)?;
        }
        let written = self.write_files(&storage, &files, own);
        if own {
            // Whether or not every file landed: what is there now is this
            // document's writing, and the next save must not take it for
            // another program's.
            self.record_disk();
        }
        written?;
        self.log.mark_saved();
        Ok(files.into_keys().collect())
    }

    /// Writes `files` through `storage`, and into the document's own
    /// directory (`own`) takes each as owned and removes the owned files it
    /// no longer writes — [`write`](Self::write)'s writing half.
    fn write_files(
        &mut self,
        storage: &NativeStorage,
        files: &BTreeMap<String, String>,
        own: bool,
    ) -> Result<(), EditError> {
        for (key, text) in files {
            storage
                .write(Path::new(key), text.as_bytes())
                .map_err(|source| EditError::Write {
                    key: key.clone(),
                    source,
                })?;
            if own {
                // As each lands rather than after the loop: a save that fails
                // on a later file has still put this one there, and the
                // manifest naming it may be the one on disk now.
                self.owned.insert(key.clone());
            }
        }
        if own {
            ownership::remove_unwritten(storage, &mut self.owned, files)?;
        }
        Ok(())
    }

    /// What the scene as it stands would be refused for, read from its own
    /// saved text by [`Registry::problems`]: every row a component's rule
    /// refuses — a value written past [`apply`](Self::apply)'s check, by file,
    /// line and column — and what each registered
    /// [`crate::registry::SceneCheck`] of a game whose systems the scene holds
    /// refuses; or nothing for a scene that reloads and that they would all
    /// play. After them, every mesh whose asset could not be measured
    /// ([`mesh_problems`](Self::mesh_problems)).
    ///
    /// Not a gate on [`save`](Self::save): authoring passes through layouts
    /// no game would load, a corner added before the leg it breaks is
    /// straightened, and a save that refused them would lose the work in
    /// between. A caller reports these instead.
    ///
    /// # Errors
    ///
    /// As [`files`](Self::files).
    pub fn problems(&mut self) -> Result<Vec<String>, EditError> {
        let source = memory_source(self.files()?)?;
        let mut problems = self
            .registry
            .problems(self.scene.systems(), &source, Path::new(""));
        problems.extend(self.mesh_problems());
        Ok(problems)
    }

    /// [`save_to`](Self::save_to) the directory this document was opened from.
    ///
    /// # Errors
    ///
    /// [`EditError::Playing`] in play mode, whatever the document was opened
    /// from; [`EditError::NoOrigin`] for a document that was not opened from a
    /// directory — the compiled-in scene is the case — and otherwise as
    /// [`save_to`](Self::save_to).
    pub fn save(&mut self) -> Result<(), EditError> {
        // Before the origin, so a save in play mode says why whatever the
        // document was opened from.
        self.refuse_in_play()?;
        let dir = self.origin.clone().ok_or(EditError::NoOrigin)?;
        self.save_to(dir)
    }
}

/// The marker of a game's root: the manifest `crcbl new` writes and every
/// sample has.
const PROJECT_MARKER: &str = "Cargo.toml";

#[cfg(test)]
mod tests;

#[cfg(test)]
mod history_tests;

#[cfg(test)]
mod lock_tests;

#[cfg(test)]
mod reload_tests;

#[cfg(test)]
mod revert_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod watch_tests;
