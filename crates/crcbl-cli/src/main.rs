//! `crcbl` — headless control CLI for the Crucible game engine.
//!
//! Topic 11 (`docs/notes/tooling.md`) makes this a first-class pillar rather
//! than a convenience: **everything the engine and the editor can do must be
//! reachable without a window**, from a terminal, a script, a CI job or a
//! coding agent. The invariant it protects is that no capability is implemented
//! GUI-side, and the way it is protected is that the CLI is the thing CI runs.
//!
//! P0 ships the first three subcommands the topic schedules — `new`, `run`,
//! `build` — plus the design rules that are not per-command and would be
//! expensive to retrofit:
//!
//! | Rule | Where |
//! | --- | --- |
//! | `--json` on every subcommand, human output otherwise | `report::emit` |
//! | Exit 0 ok / 1 failed / 2 bad invocation | `report`, and `main` below |
//! | No prompt unless a TTY, and never required | `new` |
//! | Stable JSON schemas | `json`, and each command's field list |
//!
//! `screenshot`, `replay`, `crpix`, `lod`, `bench`, `sim`, `settings`,
//! `import`, `scene`, `edit` and `save` have landed since; `phys` has not.
//! The argument parser is written so adding one is a `match` arm.
//!
//! # This binary depends on the engine for GPU subcommands
//!
//! `new`, `run`, and `build` are pure-Cargo subcommands with no engine deps.
//! `screenshot` links the GPU backend; the binary's Cargo.toml adds the `crcbl`
//! umbrella to serve it. `sim` needs the same umbrella and opens no device: it
//! reaches `crcbl::ecs` and `crcbl::server` through it, which is why the
//! determinism harness costs this binary no dependency of its own.

mod args;
mod bench;
mod cargo;
mod crpix_cmd;
mod docgen;
mod gltf_open;
mod import_cmd;
mod json;
mod lod_cmd;
mod new;
mod profile_cmd;
mod replay_cmd;
mod report;
mod save_args;
mod save_cmd;
mod scene_args;
mod scene_cmd;
mod screenshot;
mod serve_cmd;
mod settings_cmd;
mod sim_cmd;

use std::process::ExitCode;

use crate::args::{Command, Invocation};
use crate::report::EXIT_USAGE;

fn main() -> ExitCode {
    // `args_os`, not `args`: the latter panics on an argument that is not valid
    // Unicode, and `--path`, `--engine`, `-o` and `replay`'s file all take
    // paths, which on Linux are bytes. See `args`'s module docs.
    let invocation = args::parse(std::env::args_os().skip(1));
    // Before any verb runs, so that a verb calling into the engine gets the
    // engine's own warnings on stderr rather than silence. `import` and `lod`
    // both drive `crcbl_scene`'s importer, which warns about every unsupported
    // extension, unresolvable image URI and non-triangle primitive it skipped;
    // installing the logger per verb is how one of them ended up with those
    // warnings and the other without. Everything a consumer reads — human line
    // or `--json` object — is on stdout, so the logger's banner and lines do
    // not collide with it. A documentation flag runs no verb: it prints or
    // writes its file and nothing else, the logger's banner included.
    if !matches!(invocation, Invocation::Docs(_)) {
        crcbl::core::log::init_logging();
    }

    match invocation {
        Invocation::Command(command) => {
            let json = command.json();
            let name = command.name();
            let result = match &command {
                Command::New(args) => new::run(args),
                Command::Run(args) => cargo::run(args),
                Command::Build(args) => cargo::build(args),
                Command::Screenshot(args) => screenshot::run(args),
                Command::Replay(args) => replay_cmd::run(args),
                Command::Crpix(args) => crpix_cmd::run(args),
                Command::Lod(args) => lod_cmd::run(args),
                Command::Import(args) => import_cmd::run(args),
                Command::Bench(args) => bench::run(args),
                Command::Sim(args) => sim_cmd::run(args),
                Command::Profile(args) => profile_cmd::run(args),
                Command::Settings(args) => settings_cmd::run(args),
                // The one verb whose success has more than one exit code.
                Command::Save(args) => {
                    let (result, success) = save_cmd::run(args);
                    return report::emit_as(name, json, result, success);
                }
                Command::Scene(args) => scene_cmd::run(args),
                Command::Edit(args) => scene_cmd::run_edit(args),
                Command::Serve(args) => serve_cmd::run(args),
            };
            report::emit(name, json, result)
        }
        Invocation::Help(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Invocation::Version => {
            println!("crcbl {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Invocation::Docs(docs) => docgen::run(&docs),
        Invocation::BadUsage(message) => {
            // Bad invocations are the one thing with no `--json` rendering: the
            // flag itself may be what failed to parse, so there is no reliable
            // way to know it was asked for.
            eprintln!("crcbl: {message}");
            eprintln!("\n{}", args::USAGE);
            ExitCode::from(EXIT_USAGE)
        }
    }
}
