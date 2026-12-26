//! `crcbl lod` and `crcbl import`: their help texts, arguments and parsers.

use super::*;

/// `crcbl lod --help`.
pub const LOD_USAGE: &str = "\
crcbl lod — report or generate a glTF mesh's LOD chain

USAGE:
    crcbl lod stats <FILE> [OPTIONS]
    crcbl lod gen <FILE> -o <FILE> [OPTIONS]

`stats` resolves the LOD chain of every mesh the file draws and reports, per
level, where the geometry came from — the file's own, or the cluster-DAG
generator — alongside its triangle and cluster counts and its error range, then
the shape of each DAG behind it: groups per level, and whether the levels really
halve or stall.

`gen` builds one mesh primitive's cluster DAG headlessly and writes it as a
cooked .dag artifact, the format `crates/crcbl-shaders/clusters/*.dag` is in.

`preview` — offscreen renders per level, owed in
`docs/backlog/rendering-lod-unbuilt.md` — is not implemented. It is recognized so that asking for it fails saying so rather than
looking like a typo.

FILE is a .gltf or .glb, and its file name has to be a legal asset key: ASCII
letters, digits, `.`, `_` and `-`. That is the rule every asset this engine
loads obeys, so that a tree which loads from a directory also loads over HTTP.

OPTIONS:
        --node <INDEX>       Work on this node alone. Default: `stats` reports
                             every node that draws a mesh, `gen` takes the only
                             one and refuses a file with several.
        --primitive <INDEX>  (gen) Which primitive of that node's mesh to build
                             a DAG for. Default: the only one, or a refusal.
    -o, --output <FILE>      (gen) Write the .dag here. Required; an existing
                             file is left alone unless --force is given.
        --force              (gen) Overwrite the output file if it exists.
        --json               Emit one JSON object instead of human output.
    -h, --help               Print this text.";

/// `crcbl import --help`.
pub const IMPORT_USAGE: &str = "\
crcbl import — import a glTF and report what came out of it

USAGE:
    crcbl import <FILE> [OPTIONS]

Runs the asset import pipeline over one document and prints what it holds: the
meshes, the primitives across them, the materials, the images, every entry of
the nodes array, and the instances — one per node that draws a mesh.

FILE is a .gltf or .glb, and its file name has to be a legal asset key: ASCII
letters, digits, `.`, `_` and `-`. That is the rule every asset this engine
loads obeys, so that a tree which loads from a directory also loads over HTTP.

WHAT WAS SKIPPED:
    The importer reports its own skips as warnings on stderr — an extension it
    does not support, an image whose URI will not resolve, a primitive that is
    not a triangle list — and this verb installs the engine logger so they are
    on the terminal beside the counts. CRCBL_LOG sets the level; the default
    shows them.

    A skip is not a failure. A document that imported with warnings exits 0, and
    the counts include what was skipped: an image the file names but the
    directory does not have is still an image the document declares. The one
    exception is an extension the file lists as required and the importer does
    not implement: the verb fails and names it.

    This verb does not write a scene. `docs/backlog/assets-bake-and-cooked-mesh.md`
    sketches `--out <DIR>`, and it is not built — the importer produces an in-memory
    scene and nothing writes it out as a `.scn/` document yet — so `--out` is
    refused by name rather than ignored.

OPTIONS:
        --json    Emit one JSON object instead of human output.
    -h, --help    Print this text.";

/// Which half of `crcbl lod` was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LodAction {
    /// Report the chain and the DAG behind it.
    Stats,
    /// Build one primitive's DAG and write the cooked artifact.
    Gen,
    /// Offscreen renders per level.
    ///
    /// Recognized so it can be *refused* with a reason rather than as an
    /// unknown subcommand — the difference between "not yet" and "never", the
    /// same distinction [`Target::Wasm`] is parsed to make about "wrong tool".
    Preview,
}

impl LodAction {
    /// The name this branch is reported under in `--json`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Stats => "stats",
            Self::Gen => "gen",
            Self::Preview => "preview",
        }
    }
}

/// `crcbl lod`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LodArgs {
    /// Which branch to run.
    pub action: LodAction,
    /// The glTF to read.
    pub file: PathBuf,
    /// Restrict to one node of the scene. `gen` needs exactly one and takes it
    /// from here when the file has several.
    pub node: Option<usize>,
    /// Which primitive of that node's mesh `gen` builds. `None` is "the only
    /// one", which is a refusal when there are several.
    pub primitive: Option<usize>,
    /// Where `gen` writes the `.dag`. Always `Some` for
    /// [`LodAction::Gen`] and always `None` otherwise — the parser refuses the
    /// combinations that are neither.
    pub output: Option<PathBuf>,
    /// Overwrite an existing output file.
    pub force: bool,
    /// Machine-readable output.
    pub json: bool,
}

/// `crcbl import`.
///
/// There is no output directory: the CLI plan (`docs/tooling.md`) sketched
/// `--out <dir>`, and what an import should write is undecided —
/// `crcbl_scene::scn` can write a `.scn/` now, but nothing here calls it
/// (`docs/backlog/assets-bake-and-cooked-mesh.md`). [`IMPORT_USAGE`] still gives
/// the older reason, and `parse_import` refuses `--out` by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportArgs {
    /// The glTF to read.
    pub file: PathBuf,
    /// Machine-readable output.
    pub json: bool,
}

pub(super) fn parse_lod(mut args: impl Iterator<Item = OsString>) -> Invocation {
    let Some(first) = args.next() else {
        return bad("`lod` needs a subcommand (stats, gen)");
    };
    let action = match first.to_str() {
        Some("-h" | "--help") => return Invocation::Help(LOD_USAGE),
        Some("stats") => LodAction::Stats,
        Some("gen") => LodAction::Gen,
        Some("preview") => LodAction::Preview,
        _ => {
            return Invocation::BadUsage(format!(
                "`lod` has no subcommand `{}` (known: stats, gen, preview)",
                first.to_string_lossy()
            ));
        }
    };

    let mut parsed = LodArgs {
        action,
        file: PathBuf::new(),
        node: None,
        primitive: None,
        output: None,
        force: false,
        json: false,
    };
    let mut file = None;

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Invocation::Help(LOD_USAGE),
            Some("--json") => parsed.json = true,
            Some("--force") => parsed.force = true,
            Some("--node") => match index(&mut args, "--node") {
                Ok(value) => parsed.node = Some(value),
                Err(message) => return Invocation::BadUsage(message),
            },
            Some("--primitive") => match index(&mut args, "--primitive") {
                Ok(value) => parsed.primitive = Some(value),
                Err(message) => return Invocation::BadUsage(message),
            },
            // A path, so it stays an `OsString` all the way to `PathBuf`.
            Some("-o" | "--output") => match args.next() {
                Some(value) => parsed.output = Some(PathBuf::from(value)),
                None => return bad("--output needs a path"),
            },
            Some(other) if other.starts_with('-') => {
                return Invocation::BadUsage(format!("`lod` has no option `{other}`"));
            }
            // The glTF. A path, so any bytes a filesystem accepts — the *asset
            // key* rules apply to the file name and are enforced by the command,
            // where a refusal can explain itself.
            Some(_) | None if file.is_none() => file = Some(PathBuf::from(arg)),
            _ => {
                return Invocation::BadUsage(format!(
                    "`lod {}` takes one file; `{}` is a second one",
                    action.name(),
                    arg.to_string_lossy()
                ));
            }
        }
    }

    let Some(file) = file else {
        return Invocation::BadUsage(format!("`lod {}` needs a glTF file", action.name()));
    };
    parsed.file = file;

    // Every flag that belongs to one branch is refused on the others rather
    // than ignored: a flag that silently does nothing teaches that it works.
    if action == LodAction::Gen {
        if parsed.output.is_none() {
            return bad("`lod gen` needs an output path (-o <FILE>)");
        }
    } else {
        if parsed.output.is_some() {
            return Invocation::BadUsage(format!(
                "`lod {}` writes nothing, so it has no --output; `lod gen` is the \
                 half that does",
                action.name()
            ));
        }
        if parsed.force {
            return Invocation::BadUsage(format!(
                "`lod {}` writes nothing, so there is nothing for --force to overwrite",
                action.name()
            ));
        }
        if parsed.primitive.is_some() {
            return Invocation::BadUsage(format!(
                "`lod {}` reports every primitive, so it has no --primitive",
                action.name()
            ));
        }
    }

    Invocation::Command(Command::Lod(parsed))
}

pub(super) fn parse_import(args: impl Iterator<Item = OsString>) -> Invocation {
    let mut json = false;
    let mut file = None;

    // A `for` rather than the `while let` every other parser here uses: no arm
    // of this one reads a value of its own, so nothing needs the iterator.
    for arg in args {
        match arg.to_str() {
            Some("-h" | "--help") => return Invocation::Help(IMPORT_USAGE),
            Some("--json") => json = true,
            // Sketched by the CLI plan and not built. Refused with the reason
            // rather than as an unknown option: the difference between "not
            // yet" and "typo", the same distinction `Target::Wasm`,
            // [`LodAction::Preview`] and `sim`'s scene argument are parsed to
            // make. The directory after it is never looked at, so the message
            // is about `--out` and not about a second file.
            Some("-o" | "--out" | "--output") => {
                return bad(
                    "`import` writes nothing, so it has no --out: the importer produces an \
                     in-memory scene and writing it as a .scn/ document is not built. \
                     `crcbl lod gen` is the one verb that writes a cooked artifact",
                );
            }
            Some(other) if other.starts_with('-') => {
                return Invocation::BadUsage(format!("`import` has no option `{other}`"));
            }
            // The glTF. A path, so any bytes a filesystem accepts — the *asset
            // key* rules apply to the file name and are enforced by the command,
            // where a refusal can explain itself.
            Some(_) | None if file.is_none() => file = Some(PathBuf::from(arg)),
            _ => {
                return Invocation::BadUsage(format!(
                    "`import` takes one file; `{}` is a second one",
                    arg.to_string_lossy()
                ));
            }
        }
    }

    let Some(file) = file else {
        return bad("`import` needs a glTF file");
    };
    Invocation::Command(Command::Import(ImportArgs { file, json }))
}
