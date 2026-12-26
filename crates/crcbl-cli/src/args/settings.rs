//! `crcbl settings`: its help text, arguments and parser.

use super::*;

/// `crcbl settings --help`.
pub const SETTINGS_USAGE: &str = "\
crcbl settings — read or write a game's settings.toml

USAGE:
    crcbl settings [OPTIONS] list
    crcbl settings [OPTIONS] get <KEY>
    crcbl settings [OPTIONS] set <KEY> <VALUE>
    crcbl settings [OPTIONS] preset [<TIER>]

The file is `settings.toml` in the game's own config directory — on Linux that
is ~/.config/<APP>/settings.toml, and it is whatever the platform names
elsewhere. Every subcommand reports the path it used, so which file was read is
never a guess.

APP is the game the settings belong to. Without --app it is the package name of
the nearest Cargo.toml at or above the current directory, which is the same
project `crcbl run` and `crcbl build` work on. Outside a project, or in a
workspace root that declares no package, there is nothing to derive it from and
the command refuses rather than inventing a name.

`list` and `get` only read, and so does `preset` with no tier. `set` and
`preset <TIER>` are the only things here that write, and the only things that
create the config directory — a game's start-up never does.

WHAT list SHOWS:
    The player's settings file, and nothing else. A game's compiled-in defaults
    are layers that live in the game's own binary, so a key the game defaults
    and the player has never changed is absent here and still has a value when
    the game runs.

HOW set TYPES A VALUE:
    TOML's own value grammar decides, because the file it lands in is TOML:

        true, false            a boolean
        42, -7, 0x2a, 1_000    an integer
        1.5, 2e3, inf, nan     a float
        \"true\", \"42\"           quoted: a string of those characters
        anything else          a string of exactly the characters typed

    The type is the point. `engine.video.shadows` is read back as a boolean, and
    the string \"false\" is not one, so a value written as text there would be a
    line in the file that does nothing at all. Quote a value to force it to be
    text; a shell eats one layer of quotes, so that is `set game.name '\"42\"'`.

    A list or a table is stored as the text that was typed: this verb writes
    scalars, and `get` renders the same four kinds. A settings file may hold
    either — `list` shows them — but neither is something to write from here.

    A value starting with `-` would be read as an option, so `--` ends the
    options: `crcbl settings set game.offset -- -7`.

KEYS:
    A dotted path, `engine.video.shadows`. Each segment is ASCII letters,
    digits, `_` or `-`, which is what a TOML bare key is.

WHAT preset DOES:
    A quality tier is not a key: it is a name for a set of `[engine.video]`
    values, and selecting one writes every key it covers. So `preset low` and
    the `set` lines for those keys are the same edit to the same file, and
    nothing stores the word `low` anywhere.

    Bare `preset` prints the tier the file is on, which is derived from those
    keys rather than remembered — `custom` is what it says when they are not
    any one tier's set, which is a fresh file, a hand-edited one, and one key
    moved off a tier alike. The engine owns the list of tiers, so a name it
    does not know is refused with the names it does know.

    A preset written from here reaches the game at its next start-up, and the
    command says so: this process holds no renderer to show a setting in, so
    there is nothing for the write to change until the game reads the file.

EXIT CODES:
    0  the command answered, `get` on a key that is not set included
    1  the command failed: the file could not be read or written, `get` found
       a table or a list, which it does not render — `list` shows those — or
       `preset` was given a name that is not a quality tier
    2  the invocation was malformed

OPTIONS:
        --app <NAME>        Whose settings these are. Default: the package name
                            of the project in the current directory.
        --config-dir <DIR>  Use DIR in place of the platform's config directory,
                            so the file is DIR/<APP>/settings.toml. For a
                            sandbox, a CI job, or a second profile.
        --json              Emit one JSON object instead of human output.
    -h, --help              Print this text.";

/// Which half of `crcbl settings` was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsAction {
    /// Print the whole file.
    List,
    /// Print one dotted key's value.
    Get,
    /// Write one dotted key's value and persist the file.
    Set,
    /// Print the quality tier the file is on, or write one.
    ///
    /// A tier is not a key — it is a name for a set of `[engine.video]` values
    /// — so it is its own branch rather than a key `set` could write. See
    /// [`crcbl::settings::presets`], which owns both the names and the values.
    Preset,
}

impl SettingsAction {
    /// The name this branch is reported under in `--json`.
    pub fn name(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Get => "get",
            Self::Set => "set",
            Self::Preset => "preset",
        }
    }
}

/// `crcbl settings`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsArgs {
    /// Which branch to run.
    pub action: SettingsAction,
    /// The dotted key. Always `Some` for [`SettingsAction::Get`] and
    /// [`SettingsAction::Set`] and always `None` for
    /// [`SettingsAction::List`] and [`SettingsAction::Preset`] — the parser
    /// refuses the combinations that are neither, the way [`LodArgs::output`]
    /// is refused on the branches that write nothing.
    pub key: Option<String>,
    /// The value to write, as it was typed. Always `Some` for
    /// [`SettingsAction::Set`] and always `None` otherwise.
    ///
    /// Text rather than a typed value: what type it lands as is
    /// `settings_cmd`'s decision and is documented in [`SETTINGS_USAGE`], and
    /// making it here would put half the rule in the parser.
    pub value: Option<String>,
    /// The quality tier to select, as it was typed. `None` on
    /// [`SettingsAction::Preset`] is the bare form, which prints the tier the
    /// file is on instead of moving it, and it is always `None` on the other
    /// three.
    ///
    /// Text rather than a
    /// [`QualityPreset`](crcbl::settings::presets::QualityPreset), for
    /// [`value`](Self::value)'s reason: which words are tiers is
    /// `crcbl::settings::presets`' knowledge, and a parser that held the list
    /// would be a second copy of it that a new column has to be added to
    /// twice.
    pub tier: Option<String>,
    /// The game whose settings these are. `None` is "derive it from the project
    /// in the current directory", which is a filesystem question and so is left
    /// to the command.
    pub app: Option<String>,
    /// Stands in for the platform's config directory, so the file is
    /// `<config_dir>/<app>/settings.toml`.
    ///
    /// `None` is the platform's own answer. This exists because the platform's
    /// answer is not redirectable everywhere — `dirs` reads `XDG_CONFIG_HOME`
    /// on Linux and a Windows known folder on Windows — so a test, a container
    /// or a CI job that must not touch the developer's real `~/.config` has no
    /// portable way to say so through the environment.
    pub config_dir: Option<PathBuf>,
    /// Machine-readable output.
    pub json: bool,
}

pub(super) fn parse_settings(mut args: impl Iterator<Item = OsString>) -> Invocation {
    let mut app = None;
    let mut config_dir = None;
    let mut json = false;
    // The subcommand and its key and value, collected as they arrive so that
    // `crcbl settings --app mygame get engine.video.shadows` and
    // `crcbl settings get engine.video.shadows --app mygame` are the same
    // invocation. Every other subcommand here accepts its flags in any
    // position and this one is not the place to break that.
    let mut positional: Vec<OsString> = Vec::new();

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Invocation::Help(SETTINGS_USAGE),
            Some("--json") => json = true,
            // Everything after `--` is a subcommand, a key or a value, whatever
            // it looks like. A settings value can start with a `-` — a negative
            // number is the ordinary case — and there is otherwise no way to
            // type one: `crcbl settings set game.offset -- -7`. Same separator
            // `run` uses for the same reason.
            Some("--") => positional.extend(args.by_ref()),
            Some("--app") => {
                let Some(value) = args.next() else {
                    return bad("--app needs a name");
                };
                let Some(name) = value.to_str() else {
                    return not_text("settings", "name for --app", &value);
                };
                match check_app_name(name) {
                    Ok(()) => app = Some(name.to_string()),
                    Err(why) => {
                        return Invocation::BadUsage(format!(
                            "`--app {name}` is not a usable directory name: {why}"
                        ));
                    }
                }
            }
            // A path, so it stays an `OsString` all the way to `PathBuf`.
            Some("--config-dir") => match args.next() {
                Some(value) if !value.is_empty() => config_dir = Some(PathBuf::from(value)),
                _ => return bad("--config-dir needs a directory"),
            },
            Some(other) if other.starts_with('-') => {
                return Invocation::BadUsage(format!("`settings` has no option `{other}`"));
            }
            _ => positional.push(arg),
        }
    }

    let Some((first, rest)) = positional.split_first() else {
        return bad("`settings` needs a subcommand (list, get, set, preset)");
    };
    let action = match first.to_str() {
        Some("list") => SettingsAction::List,
        Some("get") => SettingsAction::Get,
        Some("set") => SettingsAction::Set,
        Some("preset") => SettingsAction::Preset,
        _ => {
            return Invocation::BadUsage(format!(
                "`settings` has no subcommand `{}` (known: list, get, set, preset)",
                first.to_string_lossy()
            ));
        }
    };

    // How many arguments each branch takes, checked before any of them is
    // read: an extra one is a typo the shell split in two, not something to
    // drop silently.
    //
    // `preset` is the one branch that takes *up to* its count rather than
    // exactly it: with a tier it writes one, without a tier it prints the one
    // the file is on, and both are things a person types on purpose.
    let wanted = match action {
        SettingsAction::List => 0,
        SettingsAction::Get | SettingsAction::Preset => 1,
        SettingsAction::Set => 2,
    };
    if rest.len() > wanted {
        return Invocation::BadUsage(format!(
            "`settings {}` takes {wanted} argument(s); `{}` is one too many",
            action.name(),
            rest[wanted].to_string_lossy()
        ));
    }

    let key = match action {
        SettingsAction::List | SettingsAction::Preset => None,
        _ => {
            let Some(raw) = rest.first() else {
                return Invocation::BadUsage(format!(
                    "`settings {}` needs a key, such as `engine.video.shadows`",
                    action.name()
                ));
            };
            let Some(key) = raw.to_str() else {
                return not_text("settings", "key", raw);
            };
            if let Err(why) = check_settings_key(key) {
                return Invocation::BadUsage(format!("`{key}` is not a settings key: {why}"));
            }
            Some(key.to_string())
        }
    };

    let value = match action {
        SettingsAction::Set => {
            let Some(raw) = rest.get(1) else {
                return Invocation::BadUsage(format!(
                    "`settings set {}` needs a value",
                    key.as_deref().unwrap_or_default()
                ));
            };
            // TOML is UTF-8 by definition, so a value that is not text is one
            // that could not be written to the file whatever it means.
            let Some(value) = raw.to_str() else {
                return not_text("settings", "value", raw);
            };
            Some(value.to_string())
        }
        _ => None,
    };

    let tier = match action {
        SettingsAction::Preset => match rest.first() {
            // A tier name lands in no file, so this is only the argv's own
            // encoding: a word that is not text cannot be one of the names
            // `crcbl::settings::presets` spells.
            Some(raw) => match raw.to_str() {
                Some(name) => Some(name.to_string()),
                None => return not_text("settings", "quality tier", raw),
            },
            None => None,
        },
        _ => None,
    };

    Invocation::Command(Command::Settings(SettingsArgs {
        action,
        key,
        value,
        tier,
        app,
        config_dir,
        json,
    }))
}
