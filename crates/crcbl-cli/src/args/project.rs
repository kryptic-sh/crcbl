//! `crcbl new`, `crcbl run` and `crcbl build`: their help texts, arguments
//! and parsers.

use super::*;

/// `crcbl new --help`.
pub const NEW_USAGE: &str = "\
crcbl new — scaffold a game project

USAGE:
    crcbl new <NAME> [OPTIONS]

The result is a standalone Cargo project with its own workspace, depending on
the engine by path. It builds and runs the moment it is created:

    crcbl new mygame && cd mygame && crcbl run --headless

OPTIONS:
        --path <DIR>     Create the project under DIR instead of the current
                         directory.
        --engine <DIR>   Use this Crucible checkout instead of searching
                         upwards from the current directory for one.
        --force          Overwrite an existing, non-empty directory.
        --json           Emit one JSON object instead of human output.
    -h, --help           Print this text.";

/// `crcbl run --help`.
pub const RUN_USAGE: &str = "\
crcbl run — run the project in the current directory

USAGE:
    crcbl run [OPTIONS] [-- <ARGS>...]

Everything after `--` is passed to the game unchanged.

OPTIONS:
        --headless          Run with no window. Passed through to the game,
                            which is what implements it.
    -p, --package <NAME>    Build and run this package (for a workspace).
        --release           Build with optimizations.
        --json              Emit one JSON object instead of human output.
    -h, --help              Print this text.";

/// `crcbl build --help`.
pub const BUILD_USAGE: &str = "\
crcbl build — build the project in the current directory

USAGE:
    crcbl build [OPTIONS]

OPTIONS:
        --target <TARGET>   `native` (the default). `wasm` is planned for P5
                            and fails cleanly until then.
    -p, --package <NAME>    Build this package (for a workspace).
        --release           Build with optimizations.
        --json              Emit one JSON object instead of human output.
    -h, --help              Print this text.";

/// `crcbl new`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewArgs {
    /// Project and package name.
    pub name: String,
    /// Parent directory. Defaults to the current directory.
    pub path: Option<PathBuf>,
    /// Engine checkout to depend on. Defaults to a search upwards from the
    /// current directory.
    pub engine: Option<PathBuf>,
    /// Overwrite a non-empty destination.
    pub force: bool,
    /// Machine-readable output.
    pub json: bool,
}

/// `crcbl run`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunArgs {
    /// Pass `--headless` to the game.
    pub headless: bool,
    /// Cargo package to run.
    pub package: Option<String>,
    /// Build with optimizations.
    pub release: bool,
    /// Machine-readable output.
    pub json: bool,
    /// Everything after `--`.
    ///
    /// `OsString` because these are the *game's* arguments and the game's
    /// arguments include paths.
    pub passthrough: Vec<OsString>,
}

/// `crcbl build`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildArgs {
    /// What to build for.
    pub target: Target,
    /// Cargo package to build.
    pub package: Option<String>,
    /// Build with optimizations.
    pub release: bool,
    /// Machine-readable output.
    pub json: bool,
}

/// What `crcbl build --target` accepts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Target {
    /// This machine. The default.
    #[default]
    Native,
    /// The wasm/Pages bundle, which `web/build.sh` builds and this does not.
    ///
    /// Recognized so it can be *refused* by name, pointing at the script that
    /// assembles the bundle, rather than as an "unknown target" — the
    /// difference between "wrong tool" and "typo" matters to someone reading a
    /// CI log. See [`crate::cargo`]'s module docs for why it is not just a
    /// `cargo build` with a `--target` flag.
    Wasm,
}

pub(super) fn parse_new(mut args: impl Iterator<Item = OsString>) -> Invocation {
    let mut parsed = NewArgs {
        name: String::new(),
        path: None,
        engine: None,
        force: false,
        json: false,
    };
    let mut name = None;

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Invocation::Help(NEW_USAGE),
            Some("--json") => parsed.json = true,
            Some("--force") => parsed.force = true,
            // A directory, so it stays an `OsString` all the way to `PathBuf`.
            Some("--path") => match args.next() {
                Some(value) => parsed.path = Some(PathBuf::from(value)),
                None => return bad("--path needs a directory"),
            },
            Some("--engine") => match args.next() {
                Some(value) => parsed.engine = Some(PathBuf::from(value)),
                None => return bad("--engine needs a directory"),
            },
            Some(other) if other.starts_with('-') => {
                return Invocation::BadUsage(format!("`new` has no option `{other}`"));
            }
            Some(other) if name.is_none() => name = Some(other.to_string()),
            Some(other) => {
                return Invocation::BadUsage(format!(
                    "`new` takes one name; `{other}` is a second one"
                ));
            }
            // A project name becomes a crate name, which `check_name` already
            // restricts to ASCII; a non-UTF-8 one could never have passed.
            None => return not_text("new", "project name", &arg),
        }
    }

    let Some(name) = name else {
        return bad("`new` needs a project name");
    };
    if let Err(reason) = check_name(&name) {
        return Invocation::BadUsage(format!("`{name}` is not a usable project name: {reason}"));
    }
    parsed.name = name;
    Invocation::Command(Command::New(parsed))
}

pub(super) fn parse_run(mut args: impl Iterator<Item = OsString>) -> Invocation {
    let mut parsed = RunArgs {
        headless: false,
        package: None,
        release: false,
        json: false,
        passthrough: Vec::new(),
    };

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Invocation::Help(RUN_USAGE),
            Some("--json") => parsed.json = true,
            Some("--headless") => parsed.headless = true,
            Some("--release") => parsed.release = true,
            // A Cargo package name, which Cargo itself requires to be UTF-8.
            Some("-p" | "--package") => match args.next() {
                Some(value) => match value.into_string() {
                    Ok(name) => parsed.package = Some(name),
                    Err(value) => return not_text("run", "package name", &value),
                },
                None => return bad("--package needs a name"),
            },
            // Everything after `--` belongs to the game, including things that
            // look like our own flags — and including paths, so it is not
            // required to be UTF-8.
            Some("--") => {
                parsed.passthrough.extend(args);
                break;
            }
            Some(other) => {
                return Invocation::BadUsage(format!(
                    "`run` has no argument `{other}` (pass game arguments after `--`)"
                ));
            }
            None => {
                return Invocation::BadUsage(format!(
                    "`run` has no argument `{}` (pass game arguments after `--`)",
                    arg.to_string_lossy()
                ));
            }
        }
    }
    Invocation::Command(Command::Run(parsed))
}

pub(super) fn parse_build(mut args: impl Iterator<Item = OsString>) -> Invocation {
    let mut parsed = BuildArgs {
        target: Target::Native,
        package: None,
        release: false,
        json: false,
    };

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Invocation::Help(BUILD_USAGE),
            Some("--json") => parsed.json = true,
            Some("--release") => parsed.release = true,
            Some("-p" | "--package") => match args.next() {
                Some(value) => match value.into_string() {
                    Ok(name) => parsed.package = Some(name),
                    Err(value) => return not_text("build", "package name", &value),
                },
                None => return bad("--package needs a name"),
            },
            Some("--target") => {
                let Some(value) = args.next() else {
                    return bad("--target needs a value");
                };
                match value.to_str() {
                    Some("native") => parsed.target = Target::Native,
                    Some("wasm" | "wasm32" | "web") => parsed.target = Target::Wasm,
                    Some(other) => {
                        return Invocation::BadUsage(format!(
                            "unknown target `{other}` (known: native, wasm)"
                        ));
                    }
                    None => {
                        return Invocation::BadUsage(format!(
                            "unknown target `{}` (known: native, wasm)",
                            value.to_string_lossy()
                        ));
                    }
                }
            }
            Some(other) => {
                return Invocation::BadUsage(format!("`build` has no argument `{other}`"));
            }
            None => {
                return Invocation::BadUsage(format!(
                    "`build` has no argument `{}`",
                    arg.to_string_lossy()
                ));
            }
        }
    }
    Invocation::Command(Command::Build(parsed))
}
