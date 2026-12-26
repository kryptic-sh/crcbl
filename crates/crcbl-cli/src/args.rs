//! Argument parsing, and the decision not to take `clap`.
//!
//! # Decision: hand-rolled
//!
//! `clap` is the obvious choice, it is well maintained, its licence passes
//! `deny.toml`, and it is not a framework that would own engine policy. It was
//! still rejected for P0, on four grounds:
//!
//! 1. **Size, for what it buys.** `clap` with its default features brings a
//!    dependency tree of its own to parse this CLI's subcommands and flags,
//!    which are one `match`. **This ground is weaker than it was written**, and
//!    saying so is the point of recording it: the original text called `clap`
//!    "by a wide margin, the largest dependency in the engine" against a
//!    workspace whose third-party list it then enumerated. That list is far
//!    longer now — `ash`, `gltf` and `serde` are each larger than `clap` — so
//!    the superlative is false and only the ratio survives. Read
//!    `[workspace.dependencies]` in the root `Cargo.toml` for what the baseline
//!    actually is rather than trusting a sentence here.
//! 2. **Consistency with decisions already made.** The windowing plan
//!    rejected `winit`, `x11rb` and `wayland-client` and this workspace
//!    hand-wrote a Wayland protocol scanner and its own libxcb bindings rather
//!    than take them. A CLI that reaches for a parser generator while the
//!    window system is hand-rolled is not a coherent position.
//! 3. **The policy is ours anyway.** The exit-code contract (0 ok, 1 failed, 2
//!    bad invocation), the `--json` mirror of every human message, and "no
//!    prompt unless a TTY" are all decisions this crate makes and tests. `clap`
//!    would supply the tokenizer, which is the part that is one `match`.
//! 4. **What else it would bring to parsing is not needed.** Derive macros,
//!    generated dispatch and colourised help are what this CLI would gain by
//!    parsing with it, and it asks for none of them.
//!
//! **Parsing stays here** (decided 2026-12-22 by the owner), which supersedes
//! the point at which this module once meant to reconsider. `clap` is a
//! dependency of this crate for `crate::docgen` alone, which describes this
//! command line again to generate completions and man pages: a command or
//! option added here is added there too, and its tests fail until it is. The
//! parser stays isolated behind [`Invocation`].
//!
//! # Arguments are `OsString`s, not `String`s
//!
//! `std::env::args()` panics on an argument that is not valid Unicode, which on
//! Linux is any path a filesystem will happily hand you. Every flag this CLI
//! takes a *path* for — `--path`, `--engine`, `-o`, and `replay`'s file — would
//! therefore abort with exit 101 rather than the contracted exit 2 or a working
//! command. So the parser reads `OsString`s and only ever asks for UTF-8 where
//! the value genuinely has to be text: a subcommand name, a flag, a Cargo
//! package name, a `WxH` size. Those cases fail as a bad invocation, with the
//! offending argument rendered lossily so the message is still readable.

use std::ffi::OsString;
use std::path::PathBuf;

use clap::ValueEnum as _;
use clap_complete::Shell;

use crate::save_args::{SaveArgs, parse_save};
use crate::scene_args::{EditArgs, SceneArgs, ServeArgs, parse_edit, parse_scene};

mod bench;
mod capture;
mod crpix;
mod lod;
mod project;
mod screenshot;
mod settings;
mod sim;

use bench::parse_bench;
use capture::{parse_profile, parse_replay};
use crpix::parse_crpix;
use lod::{parse_import, parse_lod};
use project::{parse_build, parse_new, parse_run};
use screenshot::parse_screenshot;
use settings::parse_settings;
use sim::parse_sim;

pub use bench::{BENCH_USAGE, BenchArgs, BenchScenario, SCENARIO_FLAGS, SCENARIOS};
#[cfg(test)]
pub use bench::{
    DEFAULT_BENCH_BODIES, DEFAULT_BENCH_ENTITIES, DEFAULT_BENCH_EXTENT, DEFAULT_BENCH_TICKS,
};
#[cfg(test)]
use bench::{
    DEFAULT_BENCH_CHUNK, DEFAULT_BENCH_ITEMS, DEFAULT_BENCH_ITERATIONS, DEFAULT_BENCH_WARMUP,
};
pub use capture::{PROFILE_USAGE, ProfileArgs, REPLAY_USAGE, ReplayArgs};
pub use crpix::{CRPIX_USAGE, CrpixArgs};
pub use lod::{IMPORT_USAGE, ImportArgs, LOD_USAGE, LodAction, LodArgs};
pub use project::{BUILD_USAGE, BuildArgs, NEW_USAGE, NewArgs, RUN_USAGE, RunArgs, Target};
pub use screenshot::{SCENES, SCREENSHOT_USAGE, ScreenshotArgs, scene_name};
pub use settings::{SETTINGS_USAGE, SettingsAction, SettingsArgs};
#[cfg(test)]
pub use sim::{DEFAULT_SIM_SEED, DEFAULT_SIM_THREADS, DEFAULT_SIM_TICK_HZ, DEFAULT_SIM_TICKS};
pub use sim::{SIM_USAGE, SimArgs};

/// Top-level `--help`. Its first line's summary is the package `description`
/// in `Cargo.toml`.
pub const USAGE: &str = concat!(
    "crcbl — ",
    env!("CARGO_PKG_DESCRIPTION"),
    "

USAGE:
    crcbl <COMMAND> [OPTIONS]

COMMANDS:
    new <NAME>    Scaffold a game project that builds and runs immediately.
    run           Run the project in the current directory.
    build         Build the project in the current directory.
    screenshot    Offscreen render the scene and write a PNG.
    replay        Read a .crpl replay file and dump its metadata.
    crpix         Convert PNG frames into one .crpix sprite sheet.
    lod           Report or generate a glTF mesh's LOD chain.
    import        Import a glTF and report what came out of it.
    bench         Run a fixed benchmark scenario and report its distribution.
    sim           Run the determinism harness and print its state hash.
    profile       Summarise a .crcblprof capture, or export it as a trace.
    settings      Read or write a game's settings.toml.
    save          List, dump or compare a game's save files.
    scene         List, query or edit a scene directory, with undo.
    edit          Apply several edits to a scene directory, or serve it.

OPTIONS (every command):
        --json    Emit one JSON object instead of human output.
    -h, --help    Print help for the command, or this text.
    -V, --version Print the version.

OPTIONS (instead of a command):
        --completions <SHELL>  Print the completions for SHELL: bash, elvish,
                               fish, powershell or zsh.
        --man                  Print the crcbl(1) man page.
        --man-dir <DIR>        Write crcbl.1 and a page for every command
                               into DIR, which must exist.

EXIT CODES:
    0  ok        1  the command failed        2  bad invocation
    `scene` and `edit` add their own codes for a refused edit; see their help.
    `save diff` takes `cmp`'s: 0 the same, 1 different, 2 trouble.

Run `crcbl <COMMAND> --help` for a command's own options."
);

/// What the command line asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Invocation {
    /// A command to carry out.
    Command(Command),
    /// Print this text and exit 0.
    Help(&'static str),
    /// Print the version and exit 0.
    Version,
    /// Print or write a file the packages install.
    Docs(Docs),
    /// The invocation is malformed, for this reason. Exit 2.
    BadUsage(String),
}

/// A documentation flag, which `crate::docgen` answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Docs {
    /// `--completions`: a shell's completion script.
    Completions(Shell),
    /// `--man`: the root man page.
    Man,
    /// `--man-dir`: every man page, into this directory.
    ManDir(PathBuf),
}

/// One of the CLI's subcommands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Scaffold a project.
    New(NewArgs),
    /// Run one.
    Run(RunArgs),
    /// Build one.
    Build(BuildArgs),
    /// Offscreen render → PNG.
    Screenshot(ScreenshotArgs),
    /// Read a .crpl replay file.
    Replay(ReplayArgs),
    /// PNG frames → one .crpix sheet.
    Crpix(CrpixArgs),
    /// A glTF mesh's LOD chain, reported or generated.
    Lod(LodArgs),
    /// One glTF document, imported and counted.
    Import(ImportArgs),
    /// One fixed benchmark scenario, timed.
    Bench(BenchArgs),
    /// The determinism harness: N ticks of a seed-generated world, hashed.
    Sim(SimArgs),
    /// A profiler capture, summarised or exported.
    Profile(ProfileArgs),
    /// A game's `settings.toml`, read or written.
    Settings(SettingsArgs),
    /// A game's save files, listed, dumped or compared.
    Save(SaveArgs),
    /// A scene directory, read or edited one verb at a time.
    Scene(SceneArgs),
    /// A scene directory, edited by several `-e` commands in one run.
    Edit(EditArgs),
    /// A scene directory, served to edit clients until `quit`.
    Serve(ServeArgs),
}

impl Command {
    /// The name that appears in `--json` output and in error messages.
    pub fn name(&self) -> &'static str {
        match self {
            Self::New(_) => "new",
            Self::Run(_) => "run",
            Self::Build(_) => "build",
            Self::Screenshot(_) => "screenshot",
            Self::Replay(_) => "replay",
            Self::Crpix(_) => "crpix",
            // One name for the whole subcommand tree, with the branch reported
            // as a field of its own — see [`LodAction::name`]. A `"command"`
            // that varied with an inner verb would make every consumer match on
            // a set of strings that grows with the CLI.
            Self::Lod(_) => "lod",
            Self::Import(_) => "import",
            // The scenario is a field of its own, for the reason above.
            Self::Bench(_) => "bench",
            Self::Sim(_) => "sim",
            Self::Profile(_) => "profile",
            // The branch is a field of its own, for the reason above.
            Self::Settings(_) => "settings",
            // The branch is a field of its own, for the reason above.
            Self::Save(_) => "save",
            // The verb is a field of its own, for the reason above.
            Self::Scene(_) => "scene",
            // `edit --serve`: one subcommand, whichever way it runs.
            Self::Edit(_) | Self::Serve(_) => "edit",
        }
    }

    /// Whether this invocation asked for machine-readable output.
    pub fn json(&self) -> bool {
        match self {
            Self::New(args) => args.json,
            Self::Run(args) => args.json,
            Self::Build(args) => args.json,
            Self::Screenshot(args) => args.json,
            Self::Replay(args) => args.json,
            Self::Crpix(args) => args.json,
            Self::Lod(args) => args.json,
            Self::Import(args) => args.json,
            Self::Bench(args) => args.json,
            Self::Sim(args) => args.json,
            Self::Profile(args) => args.json,
            Self::Settings(args) => args.json,
            Self::Save(args) => args.json,
            Self::Scene(args) => args.json,
            Self::Edit(args) => args.json,
            // Refused beside `--serve`: its output is a running log.
            Self::Serve(_) => false,
        }
    }
}

/// Parses arguments, which must **not** include the program name.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Invocation {
    let mut args = args.into_iter().peekable();
    let Some(first) = args.next() else {
        return Invocation::BadUsage("no command given".to_string());
    };

    match first.to_str() {
        Some("-h" | "--help" | "help") => Invocation::Help(USAGE),
        Some("-V" | "--version") => Invocation::Version,
        Some("--completions") => parse_completions(args),
        Some("--man") => alone(args, "--man", Docs::Man),
        Some("--man-dir") => match args.next() {
            Some(dir) if !dir.is_empty() => {
                alone(args, "--man-dir", Docs::ManDir(PathBuf::from(dir)))
            }
            _ => bad("--man-dir needs a directory"),
        },
        Some("new") => parse_new(args),
        Some("run") => parse_run(args),
        Some("build") => parse_build(args),
        Some("screenshot") => parse_screenshot(args),
        Some("replay") => parse_replay(args),
        Some("profile") => parse_profile(args),
        Some("crpix") => parse_crpix(args),
        Some("lod") => parse_lod(args),
        Some("import") => parse_import(args),
        Some("bench") => parse_bench(args),
        Some("sim") => parse_sim(args),
        Some("settings") => parse_settings(args),
        Some("save") => parse_save(args),
        Some("scene") => parse_scene(args),
        Some("edit") => parse_edit(args),
        Some(other) if other.starts_with('-') => {
            Invocation::BadUsage(format!("unrecognized option `{other}`"))
        }
        // A command name is never a path, so a non-UTF-8 one is a typo rather
        // than something to support. It is still exit 2, not a panic.
        Some(other) => Invocation::BadUsage(format!("unrecognized command `{other}`")),
        None => Invocation::BadUsage(format!(
            "unrecognized command `{}`",
            first.to_string_lossy()
        )),
    }
}

fn parse_completions(mut args: impl Iterator<Item = OsString>) -> Invocation {
    let Some(value) = args.next() else {
        return bad("--completions needs a shell");
    };
    match value.to_str().and_then(|name| name.parse::<Shell>().ok()) {
        Some(shell) => alone(args, "--completions", Docs::Completions(shell)),
        None => {
            let known: Vec<String> = Shell::value_variants()
                .iter()
                .map(ToString::to_string)
                .collect();
            Invocation::BadUsage(format!(
                "unknown shell `{}` (known: {})",
                value.to_string_lossy(),
                known.join(", ")
            ))
        }
    }
}

/// A documentation flag takes nothing beside its own value.
fn alone(mut args: impl Iterator<Item = OsString>, flag: &str, docs: Docs) -> Invocation {
    match args.next() {
        None => Invocation::Docs(docs),
        Some(extra) => Invocation::BadUsage(format!(
            "`{flag}` takes no other argument; got `{}`",
            extra.to_string_lossy()
        )),
    }
}

/// A non-UTF-8 argument where only text will do.
fn not_text(command: &str, what: &str, arg: &OsString) -> Invocation {
    Invocation::BadUsage(format!(
        "`{command}` needs a {what} that is valid UTF-8; `{}` is not",
        arg.to_string_lossy()
    ))
}

/// The next argument as a whole number, for the three values `sim` takes.
///
/// Separate from [`count`] because these are `u64` and not `usize`: `--seed` is
/// an opaque sixty-four-bit value and `--ticks` is a tick budget, and neither is
/// a size that has to fit in a host pointer. Parsing them as `usize` would make
/// a thirty-two-bit host refuse seeds that a sixty-four-bit one accepts, and two
/// machines disagreeing about which seeds exist is precisely what a determinism
/// harness must not do.
fn whole(args: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<u64, String> {
    let Some(value) = args.next() else {
        return Err(format!("{flag} needs a number"));
    };
    value
        .to_str()
        .and_then(|text| text.parse::<u64>().ok())
        .ok_or_else(|| {
            format!(
                "`{flag}` expects a whole number; got `{}`",
                value.to_string_lossy()
            )
        })
}

/// The next argument as a count, for the numbers `bench` takes.
///
/// Separate from [`index`] because the two say different things when they
/// refuse: an index is a position in a file's node list and a count is a size,
/// and a message naming the wrong one sends a reader to the wrong flag.
fn count(args: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<usize, String> {
    let Some(value) = args.next() else {
        return Err(format!("{flag} needs a count"));
    };
    value
        .to_str()
        .and_then(|text| text.parse::<usize>().ok())
        .ok_or_else(|| {
            format!(
                "`{flag}` expects a whole number; got `{}`",
                value.to_string_lossy()
            )
        })
}

/// The next argument as a zero-based index, for `--node` and `--primitive`.
fn index(args: &mut impl Iterator<Item = OsString>, flag: &str) -> Result<usize, String> {
    let Some(value) = args.next() else {
        return Err(format!("{flag} needs an index"));
    };
    value
        .to_str()
        .and_then(|text| text.parse::<usize>().ok())
        .ok_or_else(|| {
            format!(
                "`{flag}` expects a zero-based index; got `{}`",
                value.to_string_lossy()
            )
        })
}

/// Whether `name` is a frame or clip name a `.crpix` can spell back.
///
/// Checked because `trace` writes the name into the file verbatim and does not
/// look at it: a name with a space in it becomes two tokens in a clip's frame
/// list, a `:` ends the name early in a `frame …:` line, and a `#` opens a
/// comment. Each produces a file the format's own parser refuses or, worse,
/// reads as something else — so the refusal belongs here, before anything is
/// written. The clip keywords are refused for the same reason: the parser reads
/// `loop`, `reverse`, `pingpong` and `@` as flags, not frame names.
pub fn check_sheet_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("it is empty");
    }
    if name.chars().any(char::is_whitespace) {
        return Err("a clip lists its frames separated by spaces, so a name cannot contain one");
    }
    if name.contains(':') {
        return Err("`:` is what ends a name in the format");
    }
    if name.contains('#') {
        return Err("`#` opens a comment, so the rest of the name would be discarded");
    }
    // A name that is exactly a clip keyword is read as that keyword when the
    // clip's frame list is parsed back: `loop`, `reverse` and `pingpong`
    // become flags and `@` becomes the hold marker. A frame named any of them
    // writes a clip that is not the frames asked for — silently, with exit 0 —
    // and a stem of exactly `@` fails the parse-back and blames the tool. Only
    // the exact token collides: the parser matches whole whitespace-separated
    // tokens, so `loop2` and `a@b` are ordinary frame names.
    if matches!(name, "loop" | "reverse" | "pingpong" | "@") {
        return Err(
            "it is a clip keyword (`loop`, `reverse`, `pingpong`, `@`) that the format reads as a flag",
        );
    }
    Ok(())
}

fn bad(message: &str) -> Invocation {
    Invocation::BadUsage(message.to_string())
}

/// Whether `name` is safe to use as the config directory of a game.
///
/// It becomes a path component under the platform's config directory, so this
/// is a boundary check and not a style one: `..`, a separator, or a drive
/// prefix would put `settings.toml` somewhere the user did not name. Restricted
/// to the characters a Cargo package name already allows, because the default
/// comes from one — see [`SettingsArgs::app`].
pub fn check_app_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("it is empty");
    }
    if !name
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '_' || character == '-')
    {
        return Err("only letters, digits, `-` and `_` are allowed");
    }
    if name.starts_with('-') {
        return Err("it would be read as an option");
    }
    Ok(())
}

/// Whether `key` is a dotted settings key this CLI will read and write.
///
/// Each segment has to be a TOML *bare* key, so that a key typed here is
/// spelled in `settings.toml` exactly as it was typed and a person editing the
/// file by hand meets no quoting. An empty segment — `a..b`, a leading or a
/// trailing dot — is refused rather than written: `crcbl_store`'s dotted
/// navigation splits on `.` and would create a table whose name is the empty
/// string, which nothing could then read back.
fn check_settings_key(key: &str) -> Result<(), &'static str> {
    if key.is_empty() {
        return Err("it is empty");
    }
    for segment in key.split('.') {
        if segment.is_empty() {
            return Err("a dot has nothing on one side of it");
        }
        if !segment.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '_' || character == '-'
        }) {
            return Err("a segment is ASCII letters, digits, `_` and `-`");
        }
    }
    Ok(())
}

/// Whether `name` can be both a directory name and a Cargo package name.
///
/// Checked here, at parse time, because a name that only fails once half the
/// files are written is the worst possible time to find out.
fn check_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("it is empty");
    }
    if !name
        .chars()
        .all(|character| character.is_ascii_alphanumeric() || character == '_' || character == '-')
    {
        return Err("only letters, digits, `-` and `_` are allowed");
    }
    if name.starts_with(|character: char| character.is_ascii_digit()) {
        return Err("a crate name cannot start with a digit");
    }
    if name.starts_with('-') {
        return Err("it would be read as an option");
    }
    // The keywords that actually collide with a crate name. `cargo new` checks
    // the full list; this is the subset someone plausibly types.
    const RESERVED: &[&str] = &[
        "crate",
        "self",
        "super",
        "extern",
        "test",
        "main",
        "core",
        "std",
        "alloc",
        "proc_macro",
    ];
    if RESERVED.contains(&name) {
        return Err("it is a Rust keyword or a reserved crate name");
    }
    Ok(())
}

#[cfg(test)]
mod tests;
