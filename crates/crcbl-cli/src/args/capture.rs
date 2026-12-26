//! `crcbl profile` and `crcbl replay`: their help texts, arguments and
//! parsers.

use super::*;

/// `crcbl profile report`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileArgs {
    /// Path to the `.crcblprof` capture read.
    pub file: PathBuf,
    /// `--chrome <OUT>`: also write the capture as Chrome Trace Event JSON.
    pub chrome: Option<PathBuf>,
    /// Machine-readable output.
    pub json: bool,
}

/// `crcbl replay`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplayArgs {
    /// Path to the .crpl file: the one read, or with `recover` the one
    /// written.
    pub file: PathBuf,
    /// `--recover <SPOOL>`: write `file` from the spool of a recording that
    /// did not finish, rather than read it.
    pub recover: Option<PathBuf>,
    /// Machine-readable output.
    pub json: bool,
}

/// `crcbl profile --help`.
pub const PROFILE_USAGE: &str = "\
crcbl profile — read a .crcblprof profiler capture

USAGE:
    crcbl profile report <FILE> [OPTIONS]

A capture is what a run writes when CRCBL_PROFILE_CAPTURE names a path: the
last frames of its CPU spans and GPU passes. `report` prints, per outermost CPU
span and per GPU pass, the p50 and p95 of its cost per frame. The GPU's times
are on the GPU's own clock; a capture does not yet align the two.

OPTIONS:
        --chrome <OUT>  Also write the capture as Chrome Trace Event JSON,
                        for Perfetto or chrome://tracing.
        --json          Emit one JSON object instead of human output.
    -h, --help          Print this text.";

/// `crcbl replay --help`.
pub const REPLAY_USAGE: &str = "\
crcbl replay — read a .crpl replay file and dump its metadata

USAGE:
    crcbl replay <FILE> [OPTIONS]
    crcbl replay --recover <SPOOL> <FILE> [OPTIONS]

A recording that did not finish — a game run with `--record <FILE>` that was
killed or crashed — leaves FILE empty and its spool, FILE.spool, beside it.
`--recover` writes FILE from the spool: every record it holds whole, dropping
one the game died writing. FILE must be empty or not exist; the spool is left
for you to remove.

OPTIONS:
        --recover <SPOOL>  Write FILE from SPOOL instead of reading it.
        --json             Emit one JSON object instead of human output.
    -h, --help             Print this text.";

pub(super) fn parse_profile(mut args: impl Iterator<Item = OsString>) -> Invocation {
    match args.next() {
        Some(verb) if verb == "report" => {}
        Some(verb) if verb == "-h" || verb == "--help" => return Invocation::Help(PROFILE_USAGE),
        Some(verb) => {
            return Invocation::BadUsage(format!(
                "`profile` has no verb `{}`; the one it has is `report`",
                verb.to_string_lossy()
            ));
        }
        None => return bad("`profile` needs a verb: `profile report <FILE>`"),
    }
    let mut parsed = ProfileArgs {
        file: PathBuf::new(),
        chrome: None,
        json: false,
    };
    let mut file = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Invocation::Help(PROFILE_USAGE),
            Some("--json") => parsed.json = true,
            Some("--chrome") => match args.next() {
                Some(_) if parsed.chrome.is_some() => return bad("--chrome was given twice"),
                Some(out) => parsed.chrome = Some(PathBuf::from(out)),
                None => return bad("--chrome needs an output path"),
            },
            Some(other) if other.starts_with('-') => {
                return Invocation::BadUsage(format!("`profile report` has no option `{other}`"));
            }
            Some(_) | None if file.is_none() => file = Some(PathBuf::from(arg)),
            _ => {
                return Invocation::BadUsage(format!(
                    "`profile report` takes one capture; `{}` is a second one",
                    arg.to_string_lossy()
                ));
            }
        }
    }
    let Some(file) = file else {
        return bad("`profile report` needs a .crcblprof capture path");
    };
    parsed.file = file;
    Invocation::Command(Command::Profile(parsed))
}

pub(super) fn parse_replay(mut args: impl Iterator<Item = OsString>) -> Invocation {
    let mut parsed = ReplayArgs {
        file: PathBuf::new(),
        recover: None,
        json: false,
    };
    let mut file = None;

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Invocation::Help(REPLAY_USAGE),
            Some("--json") => parsed.json = true,
            // A path, so it stays an `OsString` all the way to `PathBuf`.
            Some("--recover") => match args.next() {
                Some(_) if parsed.recover.is_some() => return bad("--recover was given twice"),
                Some(spool) => parsed.recover = Some(PathBuf::from(spool)),
                None => return bad("--recover needs a spool path"),
            },
            Some(other) if other.starts_with('-') => {
                return Invocation::BadUsage(format!("`replay` has no option `{other}`"));
            }
            Some(_) | None if file.is_none() => file = Some(PathBuf::from(arg)),
            _ => {
                return Invocation::BadUsage(format!(
                    "`replay` takes one file; `{}` is a second one",
                    arg.to_string_lossy()
                ));
            }
        }
    }

    let Some(file) = file else {
        return bad(if parsed.recover.is_some() {
            "`replay --recover` needs the .crpl file path to write"
        } else {
            "`replay` needs a .crpl file path"
        });
    };
    parsed.file = file;
    Invocation::Command(Command::Replay(parsed))
}
