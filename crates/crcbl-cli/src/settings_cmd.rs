//! `crcbl settings` — a game's `settings.toml`, from a terminal.
//!
//! The persistence plan (`docs/simulation.md`) scheduled
//! `crcbl settings get|set|list` so that settings are scriptable, and the CLI
//! plan (`docs/tooling.md`) is the reason it has to exist at all: a capability
//! the settings *screen* has and a script does not is a capability implemented
//! GUI-side. The mechanism is [`crcbl_store::settings`] and was already built —
//! layered TOML, dotted keys, typed reads — so this module is the wiring, and
//! everything interesting about it is a decision about what the wiring must not
//! get wrong.
//!
//! # The type a value lands as is the whole design
//!
//! [`crcbl::settings::video_effects`] reads `engine.video.shadows` with
//! `stack.get::<bool>`, and [`SettingsStack::get`] skips a value it cannot
//! deserialize. So a `set` that wrote the *string* `"false"` there would leave
//! a line in the file that reads back as nothing: the player sees their setting
//! saved, the engine never sees it, and no test in either half would notice.
//! [`Value::parse`] is the answer, and `crate::args::SETTINGS_USAGE` states the
//! rule where a user reads it.
//!
//! # One layer, and it is the player's file
//!
//! A game's defaults are compiled into the game's own binary, and this CLI is
//! not that binary; a `--set` belongs to one run of it. So the stack this
//! assembles has exactly one layer — [`SETTINGS_FILE`] — and `list` names the
//! layer of every line: `user` for what the file holds, and `engine` for an
//! engine key it does not, at the value the engine's own reader gives it. That
//! reader is linked here, so that half is seen rather than guessed. A key the
//! *game* defaults and the player never changed is absent here and still has a
//! value at run time, and reporting a merged view this process cannot actually
//! see would be inventing the half it is missing — the game's own console
//! `dump` is where that layer is listed.
//!
//! # A quality tier is a branch and not a key
//!
//! `crcbl::settings::presets` is explicit that a preset is a writer rather than
//! a reader: selecting one writes every `[engine.video]` key it covers and
//! nothing stores the word. So there is no `settings set quality medium` to
//! wire — `quality` is not a catalogue key and `set` walks the catalogue — and
//! `preset` is its own branch for the same reason the engine makes it a console
//! command instead of a key.
//!
//! It follows that the tier this prints is derived on the way out, from the
//! keys, by [`presets::label`]. A file hand-edited off a tier between two runs
//! of this command reads as `custom` on the second, with nothing here to keep
//! in step.
//!
//! # A terminal is a process with no renderer
//!
//! [`presets::select`] applies each key through a [`Stage`], and this process
//! has none of the seams a [`Stage`] names: no renderer, no mixer, no loop. So
//! [`NoEngine`] leaves every method at its [`crcbl::settings::Unsupported`]
//! default and the
//! answer is [`Applied::NextStart`] — written, and shown by the game's next
//! start-up rather than by anything here. That is reported rather than dropped:
//! it is the one thing a person cannot tell from the file.
//!
//! # A file that will not parse fails the command
//!
//! [`SettingsStack::platform`] turns an unreadable settings file into an empty
//! layer and a log line, because a start-up must not die over one. That is the
//! wrong answer here: `set` would then write a fresh file over whatever the
//! player had, so the file is loaded through [`StorageSettingsFile::load`]
//! directly and a parse error is [`Failure`].

use std::path::{Path, PathBuf};

use crcbl::console::Value as ConsoleValue;
use crcbl::render::RenderEffects;
use crcbl::settings::presets::{self, QualityPreset, QualityValues};
use crcbl::settings::{
    ANTIALIASING_KEY, Applied, RENDER_SCALE_KEY, Stage, VIDEO_KEYS, VIDEO_NAMESPACE,
};
use crcbl_store::settings::{
    LayerKind, SETTINGS_FILE, SettingsLayer, SettingsStack, StorageSettingsFile,
};
use crcbl_store::{MemoryStorage, NativeStorage, StorageError, StorageSource};

use crate::args::{SettingsAction, SettingsArgs};
use crate::json::Json;
use crate::report::{Failure, Outcome};

/// Runs `crcbl settings`.
///
/// # Errors
///
/// [`Failure`] if the game cannot be named, if the platform names no config
/// directory, if `settings.toml` is not readable TOML, if a `set` or a
/// `preset` cannot be written, if `get` finds a value it does not render, or if
/// `preset` is given a word that is not a quality tier.
pub fn run(args: &SettingsArgs) -> Result<Outcome, Failure> {
    let app = app_name(args.app.as_deref(), "settings")?;
    let root = config_root(args, &app)?;
    let path = root.join(SETTINGS_FILE);
    let storage = NativeStorage::at(root);

    let file_exists = storage.exists(Path::new(SETTINGS_FILE));
    let file = StorageSettingsFile::load(&storage, Path::new(SETTINGS_FILE)).map_err(|error| {
        Failure::new(format!("cannot read {}: {error}", path.display()))
            .with("path", Json::string(path.display().to_string()))
    })?;

    match args.action {
        SettingsAction::List => list(file, &app, &path, file_exists),
        SettingsAction::Set => set(args, file, &storage, &app, &path),
        SettingsAction::Get => {
            let mut stack = SettingsStack::new();
            stack.add(SettingsLayer::UserFile(file));
            get(args, &stack, &app, &path)
        }
        SettingsAction::Preset => {
            let mut stack = SettingsStack::new();
            stack.add(SettingsLayer::UserFile(file));
            preset(args, stack, &storage, &app, &path)
        }
    }
}

// ── The four branches ──────────────────────────────────────────────────────

/// `crcbl settings list`.
fn list(
    file: StorageSettingsFile,
    app: &str,
    path: &Path,
    file_exists: bool,
) -> Result<Outcome, Failure> {
    let mut stack = SettingsStack::new();
    stack.add(SettingsLayer::UserFile(file));
    let rows = rows(&stack);
    let in_file = rows
        .iter()
        .filter(|row| row.layer == LayerKind::User.name())
        .count();
    let stray: Vec<&str> = rows
        .iter()
        .filter(|row| row.status == "unknown")
        .map(|row| row.key.as_str())
        .collect();

    let header = format!("settings for `{app}` — {}", path.display());
    let state = if !file_exists {
        " (no file yet)"
    } else if in_file == 0 {
        " (empty)"
    } else {
        ""
    };
    // Named after the lines rather than beside each one: a stray is worth
    // saying out loud because it is the one thing in the file that will never
    // do anything — see [`status_of`] — and a verdict buried in a column is
    // one a person skims past.
    let warning = if stray.is_empty() {
        String::new()
    } else {
        format!(
            "\n\n{} key(s) under `{ENGINE_PREFIX}` that the engine does not \
             define, so nothing reads them: {}",
            stray.len(),
            stray.join(", ")
        )
    };
    let lines = rows.iter().map(Row::line).collect::<Vec<_>>().join("\n");
    let human = format!("{header}{state}\n\n{lines}{warning}");

    Ok(Outcome {
        human,
        json: vec![
            ("action", Json::string(SettingsAction::List.name())),
            ("app", Json::string(app)),
            ("path", Json::string(path.display().to_string())),
            ("file_exists", Json::Bool(file_exists)),
            // The keys the player's file holds, as it always was: `settings`
            // now also carries the engine's defaults, under their own layer.
            ("count", Json::Number(in_file as i64)),
            (
                "unknown",
                Json::Array(stray.into_iter().map(Json::string).collect()),
            ),
            (
                "settings",
                Json::Array(rows.iter().map(Row::record).collect()),
            ),
        ],
    })
}

/// `crcbl settings get <KEY>`.
fn get(
    args: &SettingsArgs,
    stack: &SettingsStack,
    app: &str,
    path: &Path,
) -> Result<Outcome, Failure> {
    let key = args.key.as_deref().expect("`get` parses with a key");
    let common = vec![
        ("action", Json::string(SettingsAction::Get.name())),
        ("app", Json::string(app)),
        ("path", Json::string(path.display().to_string())),
        ("key", Json::string(key)),
    ];

    if let Some(value) = Value::read(stack, key) {
        let mut json = common;
        json.push(("present", Json::Bool(true)));
        json.push(("type", Json::string(value.type_name())));
        json.push(("value", value.json()));
        // The bare value and nothing else, so `v=$(crcbl settings get k)` is
        // the value. Everything a person would want alongside it — the file,
        // the type — is in `--json`, where it cannot corrupt that.
        return Ok(Outcome {
            human: value.bare(),
            json,
        });
    }

    // `SettingsStack::get` answers `None` both for a key no layer defines and
    // for one holding something it could not deserialize, and those are
    // different answers to a person asking what their setting is.
    // `SettingsStack::contains` is the half that tells them apart.
    if stack.contains(key) {
        let mut failure = Failure::new(format!(
            "`{key}` is set to a list or a table, which `get` does not render; \
             `crcbl settings list` shows the whole file"
        ));
        failure.json = common;
        failure.json.push(("present", Json::Bool(true)));
        return Err(failure);
    }

    // Not a failure: the command answered, and the answer is that nothing is
    // set. So stdout carries nothing for a script to mistake for a value, and
    // the sentence a person needs goes to stderr.
    if !args.json {
        eprintln!("crcbl: `{key}` is not set in {}", path.display());
    }
    let mut json = common;
    // No `value` and no `type` field at all rather than a placeholder, which is
    // `lod`'s rule for a number that does not exist: a consumer branches on
    // `present` and never has to decide whether some sentinel meant "unset".
    json.push(("present", Json::Bool(false)));
    Ok(Outcome {
        human: String::new(),
        json,
    })
}

/// `crcbl settings set <KEY> <VALUE>`.
fn set(
    args: &SettingsArgs,
    file: StorageSettingsFile,
    storage: &NativeStorage,
    app: &str,
    path: &Path,
) -> Result<Outcome, Failure> {
    let key = args.key.as_deref().expect("`set` parses with a key");
    let raw = args.value.as_deref().expect("`set` parses with a value");
    let value = Value::parse(raw);

    let mut stack = SettingsStack::new();
    stack.add(SettingsLayer::UserFile(file));
    value.write(&mut stack, key).map_err(|error| {
        Failure::new(format!("cannot set `{key}`: {error}"))
            .with("path", Json::string(path.display().to_string()))
    })?;
    // The one write in this verb, and the one place the config directory is
    // created: `NativeStorage::write` makes the parent of what it writes, and
    // this is a directory the user asked for by asking for the write. A read
    // never reaches here, which is why `list` and `get` leave a machine that
    // has never had one exactly as they found it.
    stack
        .save(storage, Path::new(SETTINGS_FILE))
        .map_err(|error| {
            Failure::new(format!("cannot write {}: {error}", path.display()))
                .with("path", Json::string(path.display().to_string()))
        })?;

    Ok(Outcome {
        // The type is named because it is the thing a person cannot see and
        // would have to guess: `set game.name 42` and `set game.name '"42"'`
        // differ only here.
        human: format!(
            "{key} = {} ({}) in {}",
            value.bare(),
            value.type_name(),
            path.display()
        ),
        json: vec![
            ("action", Json::string(SettingsAction::Set.name())),
            ("app", Json::string(app)),
            ("path", Json::string(path.display().to_string())),
            ("key", Json::string(key)),
            ("type", Json::string(value.type_name())),
            ("value", value.json()),
        ],
    })
}

/// `crcbl settings preset [<TIER>]`.
///
/// The stack arrives by value because this branch is the only one that both
/// reads and writes it: a tier is written into it and then the answer is read
/// back *out* of it, so the line a person sees is what the file now holds
/// rather than what the write was handed.
fn preset(
    args: &SettingsArgs,
    mut stack: SettingsStack,
    storage: &NativeStorage,
    app: &str,
    path: &Path,
) -> Result<Outcome, Failure> {
    let written = match args.tier.as_deref() {
        // The bare form reads and nothing else, so it leaves a machine that has
        // never had a config directory exactly as `list` and `get` do.
        None => None,
        Some(typed) => {
            let tier = QualityPreset::from_name(typed).ok_or_else(|| {
                Failure::new(format!(
                    "`{typed}` is not a quality tier — try {}",
                    tier_names()
                ))
                .with("tier", Json::string(typed))
            })?;
            let applied = presets::select(&mut stack, tier, &mut NoEngine).map_err(|fault| {
                Failure::new(format!("cannot select `{typed}`: {fault}"))
                    .with("path", Json::string(path.display().to_string()))
            })?;
            stack
                .save(storage, Path::new(SETTINGS_FILE))
                .map_err(|error| {
                    Failure::new(format!("cannot write {}: {error}", path.display()))
                        .with("path", Json::string(path.display().to_string()))
                })?;
            Some((tier, applied))
        }
    };

    // Both forms answer from the stack, so a write and the read that follows it
    // cannot disagree about what the file says.
    let label = presets::label(&stack);
    let rows = tier_keys(presets::current_values(&stack));
    let listing = rows
        .iter()
        .map(|(key, value)| format!("{key} = {}", value.bare()))
        .collect::<Vec<_>>()
        .join(", ");

    // The tier that was written, and not the label, on a write: two columns of
    // the table can hold one set of values, and telling a person who selected
    // `high` that they are on `medium` reads as a write that went somewhere
    // else. `presets::label` says why the bare form names every match instead.
    let (name, note) = match written {
        Some((tier, applied)) => (
            tier.name().to_owned(),
            format!(", {}", applied_names(applied).1),
        ),
        None => (label.clone(), String::new()),
    };
    let mut human = format!("quality = {name} in {}{note}\n{listing}", path.display());
    if written.is_none() && label == presets::CUSTOM {
        human.push_str(&format!(
            "\n`{}` is no tier: try {}",
            presets::CUSTOM,
            tier_names()
        ));
    }

    let mut json = vec![
        ("action", Json::string(SettingsAction::Preset.name())),
        ("app", Json::string(app)),
        ("path", Json::string(path.display().to_string())),
        ("label", Json::string(&label)),
    ];
    if let Some((tier, applied)) = written {
        // Absent rather than null on the bare form, which is `get`'s rule for a
        // value that does not exist: a consumer branches on the field being
        // there and never has to decide what a placeholder meant.
        json.push(("tier", Json::string(tier.name())));
        json.push(("applied", Json::string(applied_names(applied).0)));
    }
    json.push((
        "values",
        Json::Array(
            rows.iter()
                .map(|(key, value)| {
                    Json::Object(vec![
                        ("key", Json::string(key)),
                        ("type", Json::string(value.type_name())),
                        ("value", value.json()),
                    ])
                })
                .collect(),
        ),
    ));

    Ok(Outcome { human, json })
}

// ── What a tier is, from here ───────────────────────────────────────────────

/// The [`Stage`] this process is: a settings file and no engine.
///
/// Every method left at its default, which is [`Unsupported`], and that is the
/// truth here rather than a stub — `crcbl settings` opens no device, builds no
/// mixer and runs no loop, so there is nothing in *this* process a written key
/// could reach. [`presets::select`] therefore answers [`Applied::NextStart`]
/// for every key, every time.
///
/// It is the reason this branch reports the answer at all. The engine's own
/// `quality` console command drops it, because a `ConsoleHost` stages into a
/// `Deferred` that records every seam and refuses none, so from there the
/// answer is always [`Applied::Live`]; a terminal is the caller that has the
/// other one to report.
///
/// [`Unsupported`]: crcbl::settings::Unsupported
#[derive(Debug)]
struct NoEngine;

impl Stage for NoEngine {}

/// The two names an [`Applied`] is reported under: the word `--json` carries,
/// and the clause a person reads after the path.
///
/// Both arms rather than the one this process can produce, because the
/// distinction is [`presets::select`]'s answer and not this file's guess — a
/// branch that assumed the next start-up would print it over a caller that had
/// already shown it.
const fn applied_names(applied: Applied) -> (&'static str, &'static str) {
    match applied {
        Applied::Live => ("live", "and the running engine has it already"),
        Applied::NextStart => ("next_start", "and the game reads it at its next start-up"),
    }
}

/// The tiers a person can type, as the message that offers them.
///
/// From [`QualityPreset::ALL`] rather than written out: a column added to the
/// engine's tier table is one this CLI offers the same day, and a list here
/// would be a second copy that silently omits it.
fn tier_names() -> String {
    QualityPreset::ALL.map(QualityPreset::name).join(", ")
}

/// The `[engine.video]` keys a quality tier covers, each holding what `values`
/// puts in it.
///
/// Rendered here rather than reused: `crcbl::settings::presets` renders the
/// same three for the console, and that renderer is private, prose, and one
/// shape — this branch needs two, a sentence and a `--json` record per key.
/// What is *not* re-spelled is the keys: each name comes from the constant
/// `crcbl::settings` spells it with, and the fog switch is looked up by the
/// effect it clears because [`VIDEO_KEYS`] is the one table that names it. A
/// table reordered under this file is then a lookup that fails loudly rather
/// than a CLI quietly reporting the wrong switch.
///
/// The values land in this module's own [`Value`], so a tier's numbers print
/// and serialise through exactly the code `get` and `set` print theirs with.
fn tier_keys(values: QualityValues) -> [(String, Value); 3] {
    let fog = VIDEO_KEYS
        .into_iter()
        .find(|(_, effect)| *effect == RenderEffects::VOLUMETRIC_FOG)
        .expect("`VIDEO_KEYS` is the table that names the volumetric fog switch")
        .0;
    [
        (
            format!("{VIDEO_NAMESPACE}.{RENDER_SCALE_KEY}"),
            Value::Float(f64::from(values.render_scale)),
        ),
        (
            format!("{VIDEO_NAMESPACE}.{ANTIALIASING_KEY}"),
            Value::Text(values.antialiasing.name().to_owned()),
        ),
        (
            format!("{VIDEO_NAMESPACE}.{fog}"),
            Value::Bool(values.volumetric_fog),
        ),
    ]
}

// ── The value, and the type it lands as ─────────────────────────────────────

/// The one key the probe document in [`Value::parse`] defines.
const PROBE_KEY: &str = "value";

/// A settings value in one of the four kinds this verb reads and writes.
///
/// Deliberately not every kind TOML has: a list and a table are things a
/// settings file may hold and `list` reports, and neither is something to write
/// from a command line one word at a time.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    /// `true` / `false` — the kind `engine.video.*` is read as.
    Bool(bool),
    /// A TOML integer, which is 64-bit and signed.
    Integer(i64),
    /// A TOML float, which is an `f64` by definition.
    Float(f64),
    /// A TOML string.
    Text(String),
}

impl Value {
    /// The name this kind is reported under, in `--json` and to a person.
    fn type_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => "boolean",
            Self::Integer(_) => "integer",
            Self::Float(_) => "float",
            Self::Text(_) => "string",
        }
    }

    /// The value with no quoting and no decoration, for stdout.
    fn bare(&self) -> String {
        match self {
            Self::Bool(value) => value.to_string(),
            Self::Integer(value) => value.to_string(),
            // `{:?}`, not `{}`: the shortest decimal that reads back as the
            // same bits, and it keeps `1.0` a float rather than printing `1`.
            Self::Float(value) => format!("{value:?}"),
            Self::Text(value) => value.clone(),
        }
    }

    /// The value as its natural JSON type.
    fn json(&self) -> Json {
        match self {
            Self::Bool(value) => Json::Bool(*value),
            Self::Integer(value) => Json::Number(*value),
            Self::Float(value) => Json::Double(*value),
            Self::Text(value) => Json::string(value),
        }
    }

    /// The kind `raw` names, decided by TOML's own value grammar.
    ///
    /// The grammar rather than a rule of this CLI's own, because the file the
    /// value lands in is TOML and a person editing it by hand already writes
    /// `true`, `0x2a`, `1_000` and `"quoted"` with those meanings. It also
    /// gives the escape hatch for free: quoting is how a value that looks like
    /// a boolean or a number is stored as text.
    ///
    /// `crcbl-store` exposes a TOML *reader* and not the parser behind it, so
    /// reaching the grammar means loading a one-line document out of memory.
    /// That document is why a `raw` spanning lines is text without being
    /// offered to the parser at all: `"true\n[other]\nx = 1"` parses, and the
    /// value would then be typed by a line that was never about the value.
    fn parse(raw: &str) -> Self {
        if !raw.contains(['\n', '\r']) {
            let probe = MemoryStorage::new();
            let document = format!("{PROBE_KEY} = {raw}");
            let path = Path::new("probe.toml");
            if probe.write(path, document.as_bytes()).is_ok()
                && let Ok(file) = StorageSettingsFile::load(&probe, path)
            {
                let mut stack = SettingsStack::new();
                stack.add(SettingsLayer::UserFile(file));
                if let Some(value) = Self::read(&stack, PROBE_KEY) {
                    return value;
                }
            }
        }
        Self::Text(raw.to_string())
    }

    /// What `key` holds, or `None` for a key that is absent or holds a kind
    /// this verb does not render.
    ///
    /// **The order is the rule.** `SettingsStack::get` asks serde to
    /// deserialize, and a TOML integer deserializes into an `f64` perfectly
    /// happily — so asking for a float first would report every integer in a
    /// settings file as a float and write `1.0` back where the file said `1`.
    /// Each kind is asked for before any kind that would accept it.
    fn read(stack: &SettingsStack, key: &str) -> Option<Self> {
        if let Some(value) = stack.get::<bool>(key) {
            return Some(Self::Bool(value));
        }
        if let Some(value) = stack.get::<i64>(key) {
            return Some(Self::Integer(value));
        }
        if let Some(value) = stack.get::<f64>(key) {
            return Some(Self::Float(value));
        }
        stack.get::<String>(key).map(Self::Text)
    }

    /// Writes this value into the stack's user layer.
    fn write(&self, stack: &mut SettingsStack, key: &str) -> Result<(), StorageError> {
        match self {
            Self::Bool(value) => stack.set(key, value),
            Self::Integer(value) => stack.set(key, value),
            Self::Float(value) => stack.set(key, value),
            Self::Text(value) => stack.set(key, value),
        }
    }
}

// ── Where the file is ───────────────────────────────────────────────────────

/// The game whose `kind` — its settings, its saves — these are.
///
/// `app` (the `--app` flag) when it was given, and otherwise the package name
/// of the project `crcbl run` and `crcbl build` would act on —
/// [`crate::cargo::locate_manifest`] is that search, and it is called rather
/// than repeated. `crcbl save list` names its game the same way.
pub(crate) fn app_name(app: Option<&str>, kind: &str) -> Result<String, Failure> {
    if let Some(app) = app {
        return Ok(app.to_owned());
    }

    let manifest = crate::cargo::locate_manifest().map_err(|failure| {
        Failure::new(format!(
            "{}\nhint: {kind} belong to a game, and this one takes its name from the \
             project here. `--app <NAME>` names it directly.",
            failure.message
        ))
    })?;
    let directory = manifest
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let Some(file_name) = manifest.file_name() else {
        return Err(Failure::new(format!(
            "{} does not name a manifest to read",
            manifest.display()
        )));
    };

    // A manifest is TOML and `StorageSettingsFile` is the TOML reader this
    // workspace exposes; this binary has no TOML dependency of its own and is
    // not the place to acquire one to read a single key. `NativeStorage` is a
    // sandbox rooted at a directory, so the manifest's directory is the root
    // and its name is the key — `replay`'s own rule for a path typed on a
    // command line.
    let storage = NativeStorage::at(directory);
    let file = StorageSettingsFile::load(&storage, Path::new(file_name))
        .map_err(|error| Failure::new(format!("cannot read {}: {error}", manifest.display())))?;
    let mut stack = SettingsStack::new();
    stack.add(SettingsLayer::UserFile(file));

    let Some(name) = stack.get::<String>("package.name") else {
        return Err(Failure::new(format!(
            "{} declares no [package] name, so there is no game to read {kind} for\n\
             hint: a virtual workspace root is one of these. `--app <NAME>` names the \
             game directly.",
            manifest.display()
        )));
    };
    crate::args::check_app_name(&name).map_err(|why| {
        Failure::new(format!(
            "the package name `{name}` in {} cannot name a directory: {why}\n\
             hint: `--app <NAME>` names the game directly.",
            manifest.display()
        ))
    })?;
    Ok(name)
}

/// The directory `settings.toml` lives in.
fn config_root(args: &SettingsArgs, app: &str) -> Result<PathBuf, Failure> {
    if let Some(base) = &args.config_dir {
        return Ok(base.join(app));
    }
    NativeStorage::config_root(app).ok_or_else(|| {
        Failure::new(format!(
            "this platform names no config directory, so there is nowhere for `{app}`'s \
             {SETTINGS_FILE} to be\nhint: `--config-dir <DIR>` says where to put it."
        ))
    })
}

// ── Rendering the stack ─────────────────────────────────────────────────────

/// The engine namespace, whose keys the engine's own catalogue is the authority
/// on.
///
/// Anything outside it belongs to whichever game wrote it, so an unrecognised
/// `[game]` key is not a mistake this command can see.
const ENGINE_PREFIX: &str = "engine.";

/// What [`crcbl::settings::catalogue`] says about a key in a player's file.
///
/// The four answers, and the one that matters is the third: **a key under
/// `engine.` that the catalogue does not name is a typo**, and until this
/// existed it was invisible. The readers warn about a key they know holding the
/// wrong type; nothing warned about `engine.video.shadow`, which parses, saves,
/// lists and is read by nothing for ever.
fn status_of(key: &str) -> &'static str {
    match crcbl::settings::catalogued(key) {
        Some(entry) => match entry.status {
            crcbl::settings::KeyStatus::Read => "read",
            // Named by the catalogue and read by nothing yet — a control a
            // settings screen must label rather than offer silently.
            crcbl::settings::KeyStatus::Named => "named",
        },
        None if key.starts_with(ENGINE_PREFIX) => "unknown",
        None => "game",
    }
}

/// One key of `list`: its effective value and the layer that value came
/// from, in both renderings.
#[derive(Debug)]
struct Row {
    /// The dotted key.
    key: String,
    /// [`LayerKind::name`] of the layer the value came from.
    layer: &'static str,
    /// [`status_of`] the key.
    status: &'static str,
    /// The value's kind, as `--json` reports it.
    kind: &'static str,
    /// The value as JSON.
    json: Json,
    /// The value as `settings.toml` would spell it.
    human: String,
}

impl Row {
    /// The `--json` record.
    ///
    /// # User keys are values here, never JSON keys
    ///
    /// The CLI plan (`docs/tooling.md`) asks for stable JSON schemas, and a
    /// settings file's keys are whatever the player and the game put there.
    /// Rendering them as the object's own keys would make the schema a function
    /// of the file, so the record shape is fixed and the key travels inside it.
    fn record(&self) -> Json {
        Json::Object(vec![
            ("status", Json::string(self.status)),
            ("key", Json::string(&self.key)),
            ("type", Json::string(self.kind)),
            ("value", self.json.clone()),
            ("layer", Json::string(self.layer)),
        ])
    }

    /// The human line: `key = value  (layer)`, the line the console's `dump`
    /// prints for the same key.
    fn line(&self) -> String {
        format!("{} = {}  ({})", self.key, self.human, self.layer)
    }
}

/// Every key `stack` holds, and every catalogue key it does not, in key order —
/// each with the value that wins and the layer it came from.
///
/// A key no layer holds is reported at the engine's own reading of it, through
/// [`crcbl::settings::catalogue_value`] — the reader the game runs, so the
/// value printed is the one the game would use — and under
/// [`LayerKind::Engine`]. A key a layer does hold is reported as that layer
/// spells it, so a line a reader cannot use is shown as what the file says,
/// with its status beside it.
///
/// What this process cannot see is a game's own defaults: they are compiled
/// into the game, and this is not that binary — the module docs say why.
fn rows(stack: &SettingsStack) -> Vec<Row> {
    let mut rows: Vec<Row> = stack
        .entries()
        .into_iter()
        .map(|entry| {
            let value = &entry.value;
            let (kind, json) = if let Some(value) = value.as_bool() {
                ("boolean", Json::Bool(value))
            } else if let Some(value) = value.as_integer() {
                ("integer", Json::Number(value))
            } else if let Some(value) = value.as_float() {
                ("float", Json::Double(value))
            } else if let Some(value) = value.as_str() {
                ("string", Json::string(value))
            } else {
                // A list or a date. `set` writes neither and `get` renders
                // neither, so it is reported as the text TOML spells it with —
                // which is what the human line shows too.
                ("other", Json::string(value.to_string()))
            };
            Row {
                layer: entry.layer.name(),
                status: status_of(&entry.key),
                kind,
                json,
                human: value.to_string(),
                key: entry.key,
            }
        })
        .collect();

    for entry in crcbl::settings::catalogue() {
        if stack.contains(&entry.key) {
            continue;
        }
        let (kind, json, human) = match crcbl::settings::catalogue_value(stack, &entry) {
            ConsoleValue::Bool(value) => ("boolean", Json::Bool(value), value.to_string()),
            ConsoleValue::Int(value) => ("integer", Json::Number(value), value.to_string()),
            ConsoleValue::Float(value) => {
                let value = f64::from(value);
                // `{:?}` for [`Value::bare`]'s reason: it keeps `1.0` a float.
                ("float", Json::Double(value), format!("{value:?}"))
            }
            ConsoleValue::Enum(name) => ("string", Json::string(name), format!("{name:?}")),
            ConsoleValue::Text(text) => ("string", Json::string(&text), format!("{text:?}")),
        };
        rows.push(Row {
            layer: LayerKind::Engine.name(),
            status: status_of(&entry.key),
            kind,
            json,
            human,
            key: entry.key,
        });
    }

    rows.sort_by(|a, b| a.key.cmp(&b.key));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **The typing rule, spelled out.**
    ///
    /// The pairs are written here rather than derived from anything
    /// [`Value::parse`] consults, because a table used as its own oracle cannot
    /// fail. Each row is also a promise to whoever has already typed it: the
    /// day `false` starts landing as the string `"false"` is the day every
    /// `[engine.video]` row a player wrote stops doing anything, and nothing
    /// else in either crate would notice.
    #[test]
    fn a_value_is_typed_by_the_toml_spelling_it_was_written_in() {
        for (raw, expected) in [
            ("true", Value::Bool(true)),
            ("false", Value::Bool(false)),
            ("0", Value::Integer(0)),
            ("42", Value::Integer(42)),
            ("-7", Value::Integer(-7)),
            ("+7", Value::Integer(7)),
            ("1_000", Value::Integer(1000)),
            ("0x2a", Value::Integer(42)),
            ("0o17", Value::Integer(15)),
            ("0b101", Value::Integer(5)),
            ("1.5", Value::Float(1.5)),
            ("-0.25", Value::Float(-0.25)),
            ("2e3", Value::Float(2000.0)),
            ("1.0", Value::Float(1.0)),
            ("\"true\"", Value::Text("true".into())),
            ("\"42\"", Value::Text("42".into())),
            ("\"\"", Value::Text(String::new())),
            ("", Value::Text(String::new())),
            ("hello", Value::Text("hello".into())),
            ("hello world", Value::Text("hello world".into())),
            ("Ada", Value::Text("Ada".into())),
            ("2026-08-23", Value::Text("2026-08-23".into())),
            ("[1, 2]", Value::Text("[1, 2]".into())),
            ("{ a = 1 }", Value::Text("{ a = 1 }".into())),
            ("True", Value::Text("True".into())),
            ("TRUE", Value::Text("TRUE".into())),
        ] {
            assert_eq!(Value::parse(raw), expected, "`{raw}`");
        }

        // `inf` and `nan` are TOML floats and one of them is not equal to
        // itself, so they are asserted on their kind rather than their value.
        for raw in ["inf", "-inf", "nan"] {
            assert_eq!(Value::parse(raw).type_name(), "float", "`{raw}`");
        }
    }

    /// **Quoting is the escape hatch**, and it is the only one: a value that
    /// would otherwise be a boolean or a number is text when it is quoted, and
    /// the quotes are not part of it.
    #[test]
    fn a_quoted_value_is_text_and_keeps_none_of_its_quotes() {
        for (raw, text) in [
            ("\"true\"", "true"),
            ("\"false\"", "false"),
            ("\"1.5\"", "1.5"),
            ("'42'", "42"),
            ("\"a b\"", "a b"),
        ] {
            let value = Value::parse(raw);
            assert_eq!(value, Value::Text(text.into()), "`{raw}`");
            assert_eq!(value.bare(), text, "`{raw}`");
        }
    }

    /// **A value spanning lines is text, and cannot type itself from a line
    /// that was never about it.**
    ///
    /// [`Value::parse`] reaches TOML's grammar through a one-line document, and
    /// a raw value carrying a newline could otherwise finish that line early
    /// and put a whole second table after it — so the value would be typed by
    /// `true` while the user typed something else entirely.
    #[test]
    fn a_value_carrying_a_newline_is_stored_as_the_text_it_is() {
        for raw in ["true\n[other]\nx = 1", "42\n", "\rtrue"] {
            assert_eq!(Value::parse(raw), Value::Text(raw.into()), "{raw:?}");
        }
    }

    /// **An integer is never reported as a float.**
    ///
    /// A TOML integer deserializes into an `f64` without complaint, so the
    /// order [`Value::read`] asks in is the whole of this: ask for a float
    /// first and `vsync_delay = 1` reads back as `1.0`, and `set` would write
    /// that back into the player's file.
    #[test]
    fn each_kind_reads_back_as_itself_and_not_as_a_kind_that_would_accept_it() {
        for (toml, expected) in [
            ("k = true", Value::Bool(true)),
            ("k = 1", Value::Integer(1)),
            ("k = 0", Value::Integer(0)),
            ("k = 1.0", Value::Float(1.0)),
            ("k = \"1\"", Value::Text("1".into())),
        ] {
            let storage = MemoryStorage::new();
            storage
                .write(Path::new(SETTINGS_FILE), toml.as_bytes())
                .expect("memory storage accepts every write");
            let stack = SettingsStack::from_storage(&storage);
            assert_eq!(Value::read(&stack, "k"), Some(expected), "{toml}");
        }
    }

    /// **A key that is absent and a key holding something unreadable are
    /// different answers**, and `contains` is the only thing that tells them
    /// apart — which is what `get` branches on.
    #[test]
    fn a_list_reads_as_absent_and_still_answers_contains() {
        let storage = MemoryStorage::new();
        storage
            .write(Path::new(SETTINGS_FILE), b"size = [1920, 1080]\n")
            .expect("memory storage accepts every write");
        let stack = SettingsStack::from_storage(&storage);

        assert_eq!(Value::read(&stack, "size"), None);
        assert!(stack.contains("size"), "the key is in the file");
        assert!(!stack.contains("missing"), "and this one is not");
    }

    /// **Every kind survives being written to a file and read back**, through
    /// the real serializer and the real parser rather than a table in memory:
    /// the type is only useful if it is still that type after the round trip.
    #[test]
    fn every_kind_round_trips_through_a_real_settings_file() {
        for raw in ["true", "false", "42", "-7", "1.5", "Ada", "\"42\""] {
            let value = Value::parse(raw);
            let storage = MemoryStorage::new();

            let mut stack = SettingsStack::from_storage(&storage);
            value
                .write(&mut stack, "engine.video.probe")
                .expect("a fresh stack has a user layer");
            stack
                .save(&storage, Path::new(SETTINGS_FILE))
                .expect("memory storage accepts every write");

            let reloaded = SettingsStack::from_storage(&storage);
            assert_eq!(
                Value::read(&reloaded, "engine.video.probe"),
                Some(value.clone()),
                "`{raw}` did not survive the file"
            );
            assert_eq!(
                Value::read(&reloaded, "engine.video.probe")
                    .expect("just asserted")
                    .type_name(),
                value.type_name(),
                "`{raw}`"
            );
        }
    }

    /// The four renderings agree with each other: what a person sees, what a
    /// script parses, and what the value is called.
    #[test]
    fn the_human_and_json_renderings_of_a_value_are_the_same_value() {
        for (value, kind, bare, json) in [
            (Value::Bool(false), "boolean", "false", Json::Bool(false)),
            (Value::Integer(-7), "integer", "-7", Json::Number(-7)),
            (Value::Float(1.0), "float", "1.0", Json::Double(1.0)),
            (Value::Text("42".into()), "string", "42", Json::string("42")),
        ] {
            assert_eq!(value.type_name(), kind);
            assert_eq!(value.bare(), bare);
            assert_eq!(value.json(), json);
        }
    }

    /// `list`'s machine-readable half reports a dotted key per scalar in the
    /// file, in a stable order, names the file as their layer, and reports a
    /// list rather than dropping it.
    #[test]
    fn rows_report_one_record_per_scalar_under_its_dotted_key() {
        let storage = MemoryStorage::new();
        storage
            .write(
                Path::new(SETTINGS_FILE),
                b"[game]\nname = \"Ada\"\n\n[engine.video]\nshadows = false\nsize = [1920, 1080]\n",
            )
            .expect("memory storage accepts every write");
        let stack = SettingsStack::from_storage(&storage);

        let rendered: Vec<String> = rows(&stack)
            .iter()
            .filter(|row| row.layer == "user")
            .map(|row| row.record().to_string())
            .collect();
        assert_eq!(
            rendered,
            vec![
                r#"{"status":"read","key":"engine.video.shadows","type":"boolean","value":false,"layer":"user"}"#
                    .to_string(),
                r#"{"status":"unknown","key":"engine.video.size","type":"other","value":"[1920, 1080]","layer":"user"}"#
                    .to_string(),
                r#"{"status":"game","key":"game.name","type":"string","value":"Ada","layer":"user"}"#
                    .to_string(),
            ]
        );
    }

    /// **`list` names each key's layer**: what the file holds is `user`, and
    /// every engine key it does not hold is listed too, as `engine`, at the
    /// value the engine's own reader gives it.
    #[test]
    fn list_names_each_keys_layer_and_lists_the_engines_defaults() {
        let storage = MemoryStorage::new();
        storage
            .write(
                Path::new(SETTINGS_FILE),
                b"[engine.video]\nrender_scale = 0.5\n",
            )
            .expect("memory storage accepts every write");
        let stack = SettingsStack::from_storage(&storage);
        let rows = rows(&stack);
        let line_of = |key: &str| {
            rows.iter()
                .find(|row| row.key == key)
                .map(Row::line)
                .unwrap_or_else(|| panic!("{key} is not listed"))
        };

        assert_eq!(
            line_of("engine.video.render_scale"),
            "engine.video.render_scale = 0.5  (user)"
        );
        assert_eq!(
            line_of("engine.video.shadows"),
            "engine.video.shadows = true  (engine)",
            "an absent switch allows the effect"
        );
        assert_eq!(
            line_of("engine.video.ui_scale"),
            "engine.video.ui_scale = 1.0  (engine)"
        );
        for entry in crcbl::settings::catalogue() {
            assert!(
                rows.iter().any(|row| row.key == entry.key),
                "{} is not listed",
                entry.key
            );
        }
        assert!(
            rows.windows(2).all(|pair| pair[0].key < pair[1].key),
            "in key order, each key once"
        );
    }

    // ── preset ──────────────────────────────────────────────────────────

    /// **A tier written from a terminal reaches the file and not this
    /// process**, for every column of the table.
    ///
    /// The half the engine's own `quality` console command cannot report: a
    /// `ConsoleHost` stages into a `Deferred`, which records every seam and
    /// refuses none, so from there the answer is always [`Applied::Live`].
    /// [`NoEngine`] is the other end of that, and it is what this branch
    /// actually runs on — so if this ever reads [`Applied::Live`], the note the
    /// command prints has become a lie.
    #[test]
    fn a_tier_written_from_a_terminal_is_read_at_the_next_start_up() {
        for tier in QualityPreset::ALL {
            let mut stack = SettingsStack::from_storage(&MemoryStorage::new());
            assert_eq!(
                presets::select(&mut stack, tier, &mut NoEngine)
                    .expect("a memory stack accepts a write"),
                Applied::NextStart,
                "{tier:?} claimed a seam this process does not have",
            );
            assert_eq!(
                presets::current_values(&stack),
                tier.values(),
                "{tier:?} did not reach the stack it was written to",
            );
        }
    }

    /// **Selecting the same tier twice leaves the same file**, byte for byte
    /// and through the file rather than through the stack in hand — so a
    /// script that runs the command on every start has nothing to undo.
    #[test]
    fn selecting_a_tier_a_second_time_writes_the_same_file() {
        let storage = MemoryStorage::new();
        let path = Path::new(SETTINGS_FILE);

        let mut first = SettingsStack::from_storage(&storage);
        presets::select(&mut first, QualityPreset::Low, &mut NoEngine)
            .expect("a memory stack accepts a write");
        first
            .save(&storage, path)
            .expect("memory storage accepts every write");
        // As the text it is, so a failure here shows which line moved rather
        // than two arrays of bytes.
        let once = String::from_utf8(storage.read(path).expect("just written"))
            .expect("a settings file is TOML text");

        let mut again = SettingsStack::from_storage(&storage);
        presets::select(&mut again, QualityPreset::Low, &mut NoEngine)
            .expect("a memory stack accepts a write");
        again
            .save(&storage, path)
            .expect("memory storage accepts every write");

        assert_eq!(
            String::from_utf8(storage.read(path).expect("just written"))
                .expect("a settings file is TOML text"),
            once,
            "the second selection moved a file the first one had already settled",
        );
    }

    /// **The keys this branch reports are the keys the tier wrote, holding the
    /// values it wrote into them.**
    ///
    /// Both halves matter and neither is checkable without the other. A key
    /// spelled wrong here is one `list` would call `unknown` and nothing would
    /// ever read — the silent typo the status column exists for, arriving from
    /// this CLI's own output — and a value rendered from the wrong field would
    /// print a tier the file is not on.
    #[test]
    fn every_key_a_tier_reports_is_one_it_wrote_and_holds_the_value_reported() {
        for tier in QualityPreset::ALL {
            let mut stack = SettingsStack::from_storage(&MemoryStorage::new());
            presets::select(&mut stack, tier, &mut NoEngine)
                .expect("a memory stack accepts a write");
            for (key, reported) in tier_keys(tier.values()) {
                assert_eq!(
                    status_of(&key),
                    "read",
                    "`{key}` is not a key the engine reads",
                );
                assert_eq!(
                    Value::read(&stack, &key),
                    Some(reported),
                    "`{key}` for {tier:?}",
                );
            }
        }
    }

    /// **One key off its tier is `custom`**, which is the word the bare form
    /// prints and the reason it offers the tiers again.
    ///
    /// Written straight into the stack, the way a hand-edited file has it,
    /// rather than through a second tier — the label must come off the tier
    /// because the *keys* moved, not because something else was selected.
    #[test]
    fn a_key_moved_off_its_tier_is_reported_as_custom() {
        let mut stack = SettingsStack::from_storage(&MemoryStorage::new());
        presets::select(&mut stack, QualityPreset::Low, &mut NoEngine)
            .expect("a memory stack accepts a write");
        assert_eq!(presets::label(&stack), QualityPreset::Low.name());

        let scale = format!("{VIDEO_NAMESPACE}.{RENDER_SCALE_KEY}");
        Value::Float(0.5)
            .write(&mut stack, &scale)
            .expect("a fresh stack has a user layer");
        assert_eq!(
            presets::label(&stack),
            presets::CUSTOM,
            "a moved key still reads as the tier it came from",
        );
    }

    /// **The two ends a write can reach are named apart**, in both renderings:
    /// a `--json` word a consumer branches on, and a clause a person reads.
    #[test]
    fn the_two_ends_a_write_can_reach_are_named_apart() {
        let live = applied_names(Applied::Live);
        let next = applied_names(Applied::NextStart);
        assert_eq!(live.0, "live");
        assert_eq!(next.0, "next_start");
        assert_ne!(
            live.1, next.1,
            "a person reading the line cannot tell the two answers apart",
        );
    }

    /// **The tiers offered are the engine's own**, so a column added to its
    /// table is one this CLI offers the day it lands.
    #[test]
    fn the_names_offered_are_every_tier_the_engine_defines() {
        assert!(
            !QualityPreset::ALL.is_empty(),
            "an empty ladder proves nothing"
        );
        let offered = tier_names();
        for tier in QualityPreset::ALL {
            assert!(
                offered.contains(tier.name()),
                "`{offered}` does not offer {tier:?}",
            );
        }
    }

    /// **Each of the four statuses, against a key that really has it.**
    ///
    /// Written as the pairs rather than derived from the catalogue: deriving it
    /// would make the test agree with whatever `status_of` did, which is the
    /// one thing it is here to check.
    #[test]
    fn a_key_is_read_named_unknown_or_the_game_own() {
        for (key, wanted) in [
            ("engine.video.shadows", "read"),
            ("engine.video.render_scale", "read"),
            ("engine.video.anisotropic_filtering", "read"),
            ("engine.audio.music_volume", "read"),
            ("engine.video.display_mode", "read"),
            ("engine.video.monitor", "named"),
            ("engine.video.shadow", "unknown"),
            ("engine.audio.music", "unknown"),
            ("game.difficulty", "game"),
        ] {
            assert_eq!(status_of(key), wanted, "`{key}`");
        }
    }
}
