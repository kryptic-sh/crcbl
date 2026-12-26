//! Why a document would not open, edit or save.

use super::*;

/// Why a document would not open, edit or save.
///
/// [`fmt::Display`] hand-written rather than derived, which is every app in
/// this workspace's shape: `apps/viewer`'s `LoadError` is the nearest one, and
/// a sample's dependency list is the engine and the standard library.
#[derive(Debug)]
pub enum EditError {
    /// The scene would not load, or would not be written back.
    Scene(ScnError),

    /// A command named an entity this document does not hold.
    ///
    /// Not a panic: a command is a value that can be recorded now and applied
    /// later, so an id that has gone away is a condition rather than a bug —
    /// and it is the reason a stale operation fails with
    /// (`docs/editor.md`).
    NoEntity(SceneEntityId),

    /// A command named a field the entity's component does not have, or handed
    /// a leaf a value it refused.
    Path(PathError),

    /// A spawn named an id an entity already holds.
    ///
    /// Filing a second entity under it would drop one of the two out of the
    /// scene's id map, and it would come back as a save that lost a row.
    IdInUse(SceneEntityId),

    /// A command asking for fresh ids ([`Document::fresh_spawns`]) found
    /// every id from the scene's high-water mark up held, so a spawn had
    /// none to take.
    NoFreshId,

    /// An [`EditCommand::OffsetProperty`] named a leaf holding no number it
    /// can be added to: a flag, a text, a number of another kind than the
    /// offset, or one the sum would carry past what its kind holds.
    Offset {
        /// Whose.
        entity: SceneEntityId,
        /// The system holding the component.
        system: String,
        /// The leaf's dotted path.
        path: String,
        /// What the leaf holds.
        value: Value,
        /// What was to be added to it.
        by: Value,
    },

    /// A spawn or a row-level attach named a system this scene's manifest does
    /// not list, or an edit named one the document's vocabulary cannot read a
    /// row of.
    ///
    /// Refused rather than attached: a save writes the manifest's chunks and no
    /// others, so the row would be dropped by the next one.
    /// [`Document::attach`] lists the system first instead.
    NoSystem(String),

    /// A listing named a system the manifest already lists.
    Listed(String),

    /// A listing named a place past the manifest's end.
    PastManifest {
        /// The system it would have listed.
        system: String,
        /// The place it named.
        at: usize,
        /// How many systems the manifest lists.
        len: usize,
    },

    /// An unlisting named a system still holding entities, whose rows the
    /// next save would drop.
    Populated(String),

    /// A mesh was asked for of a key no mesh may name.
    Asset(crate::scene_mesh::MeshPathError),

    /// A property write would leave `entity`'s component in `system` holding
    /// a value its rule refuses — a body's mass of zero, one of a rotation's
    /// four leaves written alone — which the next load would refuse.
    ///
    /// Refused, and the command put back, rather than repaired: see the
    /// module docs of `scene_edit::validation`.
    Invalid {
        /// Whose.
        entity: SceneEntityId,
        /// The system holding the component.
        system: String,
        /// The field, and why — [`FieldError::field`] is its dotted path.
        error: FieldError,
    },

    /// A drop's ray met neither the scene nor the ground plane in front of
    /// the camera, so there is nowhere to put what was dropped.
    NoGround,

    /// A command named a component of `entity` in a system that does not hold
    /// it — an edit, a read or a detach.
    NotAttached {
        /// Whose.
        entity: SceneEntityId,
        /// The system named.
        system: String,
    },

    /// An attach, or a spawn's second row, named a system that already holds
    /// `entity`: a system holds one component per entity, so the row would
    /// replace the one there and its undo would lose it.
    Attached {
        /// Whose.
        entity: SceneEntityId,
        /// The system named.
        system: String,
    },

    /// An edit would leave `entity` in no system: a spawn of no rows, or a
    /// detach of its last component. An entity in no system is in no chunk
    /// file, so a save would lose it; [`Document::delete`] is how an entity
    /// goes.
    NoComponent(SceneEntityId),

    /// A paste's text is not a clipping of entities — the ordinary case of
    /// pasting something copied from anywhere else.
    Paste(crate::ron::error::SpannedError),

    /// A rename, or a clipping's name, is not a name: empty where one was
    /// wanted, too long, or holding a control character.
    Name(NameError),

    /// A field paste's text — from the clipboard, or typed on the `crcbl`
    /// CLI's command line — is not a value of the field's kind, read the way
    /// the scene's loader reads that kind.
    FieldPaste {
        /// The field pasted into.
        path: String,
        /// What ron said about the text.
        message: String,
    },

    /// A file would not be written.
    Write {
        /// The scene-relative key that failed.
        key: String,
        /// What the storage said.
        source: StorageError,
    },

    /// A save to a directory other than the document's own found a file it
    /// would write already there, and wrote nothing.
    ///
    /// Refused rather than overwritten: the file is some other scene's, or
    /// something a person put there, and a save that replaced another scene's
    /// `scene.ron` would orphan that scene's chunks beside it.
    Occupied {
        /// The directory the save was asked to write into.
        dir: PathBuf,
        /// The scene-relative key already there.
        key: String,
    },

    /// A save-as was handed text that names no directory it could write
    /// into — see [`save_target`].
    Target {
        /// What was typed.
        text: String,
        /// Why it is not a directory to save into.
        reason: String,
    },

    /// An open was handed text that names no scene directory — see
    /// [`open_target`].
    OpenTarget {
        /// What was typed.
        text: String,
        /// Why it is not a scene to open.
        reason: String,
    },

    /// A recovery copy's directory would not be made, or the recovery
    /// directory would not be read — see [`Document::write_recovery`] and
    /// [`list_copies`].
    Recovery {
        /// The directory that was being made or read.
        dir: PathBuf,
        /// What the filesystem said.
        source: std::io::Error,
    },

    /// A removal was asked for of a path that is not a recovery copy directly
    /// under the recovery directory — see [`remove_copy`]. Nothing was
    /// removed.
    NotACopy(PathBuf),

    /// A removal was asked for of another editor's live autosave — see
    /// [`mark_in_use`]. Nothing was removed.
    CopyInUse(PathBuf),

    /// A recovery copy would not be removed.
    RemoveCopy {
        /// The copy's directory.
        dir: PathBuf,
        /// What the filesystem said.
        source: std::io::Error,
    },

    /// A save wrote every file, then could not remove one its scene no longer
    /// names.
    ///
    /// The document stays dirty and still owns the file, so the next save
    /// tries again; until then the file is inert, because the loader reads only
    /// what the manifest names.
    Remove {
        /// The scene-relative key that would not go.
        key: String,
        /// What the storage said.
        source: StorageError,
    },

    /// [`Document::save`] was asked to write a document that was never opened
    /// from a directory.
    NoOrigin,

    /// An edit, an undo or a save was asked for while the scene is in play
    /// mode.
    ///
    /// Refused rather than applied: what play changes is thrown away when it
    /// stops, so an edit made into it would be lost with it, and a save would
    /// write a played state over the authored one. See [`Document::play`].
    Playing,

    /// Play was asked to step a world whose tick period, in seconds, is not
    /// one a fixed step can be taken at — zero, negative or not a number,
    /// which a module's [`register`](crate::ecs::GameModule::register) set.
    TickRate(f64),

    /// A game whose system the scene lists refused to play it, saying why —
    /// towers' path with a diagonal leg is the case. Play does not start.
    Unplayable(String),

    /// A play action was asked for while the scene is being edited: there is
    /// no game running to send it to.
    NotPlaying,

    /// A play action that could not be sent, saying why: no running module
    /// under that system, or an action or arguments its game's controls
    /// would not encode. Nothing was sent.
    PlayCommand(String),

    /// The edit history beside the scene was refused, or would not be
    /// written — see [`Document::open_with_history`] and
    /// [`Document::save_with_history`]. Nothing was replayed from it.
    History(HistoryError),

    /// The scene's directory is locked by another program editing it — see
    /// [`lock_scene`]. Nothing was read or written.
    Locked {
        /// The scene directory.
        dir: PathBuf,
        /// The holder's line in the lock file — its program and process id —
        /// where the platform lets a locked file be read.
        holder: Option<String>,
    },

    /// The scene's lock would not be taken: the directory is no scene, or
    /// its lock file would not be made, locked or written — see
    /// [`lock_scene`].
    Lock {
        /// The scene directory.
        dir: PathBuf,
        /// What the filesystem said.
        source: std::io::Error,
    },

    /// A save into the document's own directory found the files it owns
    /// there changed since it last read or wrote them — by a program that
    /// took no lock, or a checkout — and wrote nothing. See
    /// [`Document::accept_changes_on_disk`].
    ChangedOnDisk(PathBuf),

    /// A chunk reload was asked of a document with edits it has not saved,
    /// under [`OverEdits::Refuse`], naming the system — the caller asks
    /// whether to take the disk's chunk. See [`Document::reload_chunk`].
    Unsaved(String),

    /// A chunk reload or a revert was asked of a routed copy, whose server's
    /// document is the one to reload — see [`Document::reload_chunk`].
    Routed,

    /// A revert found the scene's header in its directory — the systems its
    /// manifest lists, or its name — changed on disk, which a revert does not
    /// take in, and changed nothing; the scene is to be read again whole. See
    /// [`Document::revert`].
    HeaderChanged(PathBuf),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scene(error) => write!(f, "{error}"),
            Self::NoEntity(id) => write!(f, "the scene holds no entity {id}"),
            Self::Path(error) => write!(f, "{error}"),
            Self::IdInUse(id) => write!(f, "the scene already holds an entity {id}"),
            Self::NoFreshId => f.write_str("the scene has no id left to give a new entity"),
            Self::Offset {
                entity,
                system,
                path,
                value,
                by,
            } => write!(
                f,
                "entity {entity}'s `{path}` in `{system}` holds {value}, which {by} cannot be \
                 added to"
            ),
            Self::NoSystem(system) => {
                write!(f, "the scene has no system `{system}` to put an entity in")
            }
            Self::Listed(system) => write!(f, "the scene already lists `{system}`"),
            Self::PastManifest { system, at, len } => write!(
                f,
                "the scene lists {len} systems, so `{system}` cannot be listed at place {at}"
            ),
            Self::Populated(system) => write!(
                f,
                "`{system}` still holds entities, which a save without it would drop"
            ),
            Self::Asset(error) => write!(f, "{error}"),
            Self::Invalid {
                entity,
                system,
                error,
            } => write!(
                f,
                "entity {entity}'s `{}` in `{system}` is refused: {error}",
                error.field
            ),
            Self::NoGround => f.write_str(
                "the drop meets nothing in the scene and the ground is not in front of the \
                 camera, so there is nowhere to put it",
            ),
            Self::NotAttached { entity, system } => {
                write!(f, "entity {entity} has no component in `{system}`")
            }
            Self::Attached { entity, system } => {
                write!(f, "entity {entity} already has a component in `{system}`")
            }
            Self::NoComponent(entity) => write!(
                f,
                "entity {entity} would be left with no component; delete it instead"
            ),
            Self::Paste(error) => write!(f, "the clipboard holds no entities: {error}"),
            Self::Name(error) => write!(f, "{error}"),
            Self::FieldPaste { path, message } => {
                write!(f, "the text pasted is no value for `{path}`: {message}")
            }
            Self::Write { key, source } => write!(f, "writing `{key}`: {source}"),
            Self::Occupied { dir, key } => write!(
                f,
                "`{}` already holds `{key}`, and a save into a directory other than the \
                 document's own does not overwrite; name an empty directory",
                dir.display()
            ),
            Self::Target { text, reason } => {
                write!(f, "the scene cannot be saved into `{text}`: {reason}")
            }
            Self::OpenTarget { text, reason } => {
                write!(f, "`{text}` cannot be opened: {reason}")
            }
            Self::Recovery { dir, source } => write!(
                f,
                "making or reading the recovery directory `{}`: {source}",
                dir.display()
            ),
            Self::NotACopy(dir) => write!(
                f,
                "`{}` is not a recovery copy in the recovery directory, so it was not removed",
                dir.display()
            ),
            Self::CopyInUse(dir) => write!(
                f,
                "`{}` is the autosave of an editor still running, so it was not removed",
                dir.display()
            ),
            Self::RemoveCopy { dir, source } => write!(
                f,
                "removing the recovery copy `{}`: {source}",
                dir.display()
            ),
            Self::Remove { key, source } => write!(
                f,
                "removing `{key}`, which the scene no longer names: {source}"
            ),
            Self::NoOrigin => f.write_str(
                "this document was not opened from a directory, so there is nowhere to save \
                 it back to; name a directory",
            ),
            Self::Playing => f.write_str(
                "the scene is in play mode, which refuses edits and saves; stop play mode \
                 first",
            ),
            Self::TickRate(dt) => write!(
                f,
                "the scene's world ticks every {dt} s, which is not a period play mode can \
                 step at"
            ),
            Self::Unplayable(reason) => write!(f, "the scene's game will not play it: {reason}"),
            Self::NotPlaying => {
                f.write_str("the scene is not playing, so there is no game to send that to")
            }
            Self::PlayCommand(reason) => write!(f, "the command was not sent: {reason}"),
            Self::History(error) => write!(
                f,
                "the edit history `{HISTORY}` beside the scene is refused: {error}; remove it to \
                 start a new one"
            ),
            Self::Locked { dir, holder } => write!(
                f,
                "`{}` is being edited by {}, which holds its lock `{SCENE_LOCK}`; close the \
                 scene there and try again",
                dir.display(),
                holder.as_deref().unwrap_or("another program")
            ),
            Self::Lock { dir, source } => {
                write!(
                    f,
                    "locking `{}` with `{SCENE_LOCK}`: {source}",
                    dir.display()
                )
            }
            Self::ChangedOnDisk(dir) => write!(
                f,
                "the scene's files in `{}` changed since they were opened or last saved — \
                 another program or a checkout wrote them — so the save did not overwrite them",
                dir.display()
            ),
            Self::Unsaved(system) => write!(
                f,
                "`sys/{system}.ron` changed on disk while the scene has unsaved edits; reload it \
                 over them, or keep editing and save over it"
            ),
            Self::Routed => f.write_str(
                "this copy follows a served scene, so a chunk is reloaded by its server and not \
                 here",
            ),
            Self::HeaderChanged(dir) => write!(
                f,
                "the header `scene.ron` in `{}` changed on disk — the systems it lists or the \
                 scene's name — so the scene is to be read again whole rather than reverted",
                dir.display()
            ),
        }
    }
}

impl std::error::Error for EditError {}

impl From<ScnError> for EditError {
    fn from(error: ScnError) -> Self {
        Self::Scene(error)
    }
}

impl From<PathError> for EditError {
    fn from(error: PathError) -> Self {
        Self::Path(error)
    }
}
