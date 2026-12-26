//! `--completions`, `--man` and `--man-dir`, which the packages run for the
//! files they install, and the `clap` description of the command line they are
//! generated from.
//!
//! **Nothing parses with this.** `crate::args` is the parser; [`command`] says
//! again what it takes, because the generators read a `clap::Command` and
//! nothing else. Its texts come out of the `--help` ones, and the tests at the
//! end hold its commands and options to the parser's.

use std::io::{self, Write};
use std::process::ExitCode;

use clap::builder::{EnumValueParser, PossibleValue};
use clap::{Arg, ArgAction, ArgGroup, Command};
use clap_complete::{Generator as _, Shell};

use crate::args::{
    BENCH_USAGE, BUILD_USAGE, CRPIX_USAGE, Docs, IMPORT_USAGE, LOD_USAGE, NEW_USAGE, PROFILE_USAGE,
    REPLAY_USAGE, RUN_USAGE, SCENARIO_FLAGS, SCENARIOS, SCENES, SCREENSHOT_USAGE, SETTINGS_USAGE,
    SIM_USAGE, USAGE, scene_name,
};
use crate::report::EXIT_FAILED;
use crate::save_args::SAVE_USAGE;
use crate::scene_args::{EDIT_USAGE, SCENE_USAGE};

/// Prints or writes what a documentation flag asks for.
pub fn run(docs: &Docs) -> ExitCode {
    let written = match docs {
        Docs::Completions(shell) => to_stdout(|out| write_completions(*shell, out))
            .map_err(|error| format!("writing completions: {error}")),
        Docs::Man => to_stdout(write_man).map_err(|error| format!("writing the man page: {error}")),
        Docs::ManDir(dir) => clap_mangen::generate_to(command(), dir)
            .map_err(|error| format!("writing man pages into {}: {error}", dir.display())),
    };
    match written {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("crcbl: {message}");
            ExitCode::from(EXIT_FAILED)
        }
    }
}

fn to_stdout(write: impl FnOnce(&mut dyn Write) -> io::Result<()>) -> io::Result<()> {
    let mut out = io::stdout().lock();
    write(&mut out)?;
    out.flush()
}

fn write_completions(shell: Shell, out: &mut dyn Write) -> io::Result<()> {
    let mut command = command();
    command.set_bin_name("crcbl");
    command.build();
    // Not `clap_complete::generate`, which panics on a failed write.
    shell.try_generate(&command, out)
}

/// The root page, the same as the `crcbl.1` that `--man-dir` writes.
fn write_man(out: &mut dyn Write) -> io::Result<()> {
    clap_mangen::Man::new(command()).render(out)
}

/// The command line `crate::args` parses, for the generators.
fn command() -> Command {
    let root = Command::new("crcbl")
        .about(env!("CARGO_PKG_DESCRIPTION"))
        .version(env!("CARGO_PKG_VERSION"))
        // The grammar spells out its own `-h` and `-V` and has no `help`
        // subcommand, so `clap` is to add none of the three.
        .disable_help_flag(true)
        .disable_version_flag(true)
        .disable_help_subcommand(true);
    with_prose(root, USAGE)
        .arg(help(USAGE))
        .arg(flag(USAGE, "version").short('V'))
        .arg(value(USAGE, "completions").value_parser(EnumValueParser::<Shell>::new()))
        .arg(flag(USAGE, "man"))
        .arg(value(USAGE, "man-dir"))
        .subcommand(new_command())
        .subcommand(run_command())
        .subcommand(build_command())
        .subcommand(screenshot_command())
        .subcommand(replay_command())
        .subcommand(crpix_command())
        .subcommand(lod_command())
        .subcommand(import_command())
        .subcommand(bench_command())
        .subcommand(sim_command())
        .subcommand(profile_command())
        .subcommand(settings_command())
        .subcommand(save_command())
        .subcommand(scene_command())
        .subcommand(edit_command())
}

fn new_command() -> Command {
    top("new", NEW_USAGE)
        .arg(required("NAME"))
        .arg(value(NEW_USAGE, "path"))
        .arg(value(NEW_USAGE, "engine"))
        .arg(flag(NEW_USAGE, "force"))
        .arg(flag(NEW_USAGE, "json"))
}

fn run_command() -> Command {
    top("run", RUN_USAGE)
        .arg(flag(RUN_USAGE, "headless"))
        .arg(value(RUN_USAGE, "package").short('p'))
        .arg(flag(RUN_USAGE, "release"))
        .arg(flag(RUN_USAGE, "json"))
        .arg(
            Arg::new("ARGS")
                .value_name("ARGS")
                .action(ArgAction::Append)
                .num_args(0..)
                .last(true),
        )
}

fn build_command() -> Command {
    top("build", BUILD_USAGE)
        .arg(value(BUILD_USAGE, "target").value_parser([
            PossibleValue::new("native"),
            PossibleValue::new("wasm").aliases(["wasm32", "web"]),
        ]))
        .arg(value(BUILD_USAGE, "package").short('p'))
        .arg(flag(BUILD_USAGE, "release"))
        .arg(flag(BUILD_USAGE, "json"))
}

fn screenshot_command() -> Command {
    let scenes: Vec<&'static str> = SCENES.iter().map(|&scene| scene_name(scene)).collect();
    top("screenshot", SCREENSHOT_USAGE)
        .arg(value(SCREENSHOT_USAGE, "scene").value_parser(scenes))
        .arg(value(SCREENSHOT_USAGE, "size"))
        .arg(value(SCREENSHOT_USAGE, "output").short('o'))
        .arg(flag(SCREENSHOT_USAGE, "json"))
}

fn replay_command() -> Command {
    top("replay", REPLAY_USAGE)
        .arg(required("FILE"))
        .arg(value(REPLAY_USAGE, "recover"))
        .arg(flag(REPLAY_USAGE, "json"))
}

fn crpix_command() -> Command {
    top("crpix", CRPIX_USAGE)
        .arg(required("PNG").action(ArgAction::Append).num_args(1..))
        .arg(value(CRPIX_USAGE, "output").short('o').required(true))
        .arg(flag(CRPIX_USAGE, "force"))
        .arg(value(CRPIX_USAGE, "nine"))
        .arg(value(CRPIX_USAGE, "sample").value_parser(["pixel", "smooth"]))
        .arg(value(CRPIX_USAGE, "clip"))
        .arg(value(CRPIX_USAGE, "hold"))
        .arg(flag(CRPIX_USAGE, "json"))
}

/// `preview` is not listed: the parser takes it only to refuse it.
fn lod_command() -> Command {
    let branch = |name: &'static str, about: &'static str| {
        Command::new(name)
            .about(about)
            .arg(required("FILE"))
            .arg(value(LOD_USAGE, "node"))
            .arg(flag(LOD_USAGE, "json"))
            .arg(help(LOD_USAGE))
    };
    top("lod", LOD_USAGE)
        .subcommand(branch(
            "stats",
            "Report the LOD chain of each drawn mesh, and its DAG.",
        ))
        .subcommand(
            branch("gen", "Write one mesh primitive's cluster DAG.")
                .arg(value(LOD_USAGE, "primitive"))
                .arg(value(LOD_USAGE, "output").short('o').required(true))
                .arg(flag(LOD_USAGE, "force")),
        )
}

fn import_command() -> Command {
    top("import", IMPORT_USAGE)
        .arg(required("FILE"))
        .arg(flag(IMPORT_USAGE, "json"))
}

fn bench_command() -> Command {
    let scenarios: Vec<&'static str> = SCENARIOS.iter().map(|scenario| scenario.name()).collect();
    let command = top("bench", BENCH_USAGE)
        .arg(
            value(BENCH_USAGE, "scenario")
                .value_parser(scenarios)
                .required(true),
        )
        .arg(value(BENCH_USAGE, "iterations"))
        .arg(value(BENCH_USAGE, "warmup"))
        .arg(flag(BENCH_USAGE, "json"));
    // The flags only some scenarios read, each described under the heading of
    // every scenario that reads it.
    SCENARIO_FLAGS
        .iter()
        .fold(command, |command, &(spelling, owners)| {
            let long = spelling.trim_start_matches("--");
            let mut arg = Arg::new(long).long(long).action(ArgAction::Set);
            let mut texts = Vec::new();
            for owner in owners {
                let heading = format!("OPTIONS ({}):", owner.name());
                if let Some((value_name, text)) = documented(BENCH_USAGE, &heading, spelling, true)
                {
                    arg = arg.value_name(value_name);
                    texts.push(format!("({}) {text}", owner.name()));
                }
            }
            command.arg(arg.help(texts.join(" ")))
        })
}

fn sim_command() -> Command {
    top("sim", SIM_USAGE)
        .arg(value(SIM_USAGE, "ticks"))
        .arg(value(SIM_USAGE, "tick-rate"))
        .arg(value(SIM_USAGE, "seed"))
        .arg(value(SIM_USAGE, "threads"))
        .arg(flag(SIM_USAGE, "json"))
}

fn profile_command() -> Command {
    top("profile", PROFILE_USAGE).subcommand(
        Command::new("report")
            .about("Summarise a capture, or export it as a trace.")
            .arg(required("FILE"))
            .arg(value(PROFILE_USAGE, "chrome"))
            .arg(flag(PROFILE_USAGE, "json"))
            .arg(help(PROFILE_USAGE)),
    )
}

fn settings_command() -> Command {
    top("settings", SETTINGS_USAGE)
        .arg(value(SETTINGS_USAGE, "app").global(true))
        .arg(value(SETTINGS_USAGE, "config-dir").global(true))
        .arg(flag(SETTINGS_USAGE, "json").global(true))
        .subcommand(Command::new("list").about("Print the settings file."))
        .subcommand(
            Command::new("get")
                .about("Print one key's value.")
                .arg(required("KEY")),
        )
        .subcommand(
            Command::new("set")
                .about("Write one key's value.")
                .arg(required("KEY"))
                .arg(required("VALUE")),
        )
        .subcommand(
            Command::new("preset")
                .about("Print the quality tier, or select one.")
                .arg(required("TIER").required(false)),
        )
}

/// `restore` is not listed: the parser takes it only to refuse it.
fn save_command() -> Command {
    // The help's last line, which the pages of the verbs that take a file
    // repeat.
    let dashed = SAVE_USAGE.lines().next_back().unwrap_or_default();
    let takes_files = |name: &'static str, about: &'static str| {
        Command::new(name)
            .about(about)
            .long_about(format!("{about}\n\n{dashed}"))
    };
    top("save", SAVE_USAGE)
        .arg(flag(SAVE_USAGE, "json").global(true))
        .subcommand(
            Command::new("list")
                .about("List the files in a save directory.")
                .arg(value(SAVE_USAGE, "app"))
                .arg(value(SAVE_USAGE, "dir")),
        )
        .subcommand(
            takes_files("dump", "Print a save's header and sector table.")
                .arg(required("FILE"))
                .arg(flag(SAVE_USAGE, "hex")),
        )
        .subcommand(
            takes_files("diff", "Compare two saves.")
                .arg(required("A"))
                .arg(required("B")),
        )
}

fn scene_command() -> Command {
    let verb = |name: &'static str, about: &'static str| {
        Command::new(name).about(about).arg(required("DIR"))
    };
    top("scene", SCENE_USAGE)
        .arg(flag(SCENE_USAGE, "json").global(true))
        .subcommand(verb("list", "List every system and entity."))
        .subcommand(
            verb("query", "Print one entity, or a system's entities.")
                .arg(required("ENTITY|SYSTEM")),
        )
        .subcommand(
            verb("spawn", "Add an entity to a system.")
                .arg(required("SYSTEM"))
                .arg(
                    Arg::new("set")
                        .long("set")
                        .value_name("PATH=VALUE")
                        .action(ArgAction::Append)
                        .help("Write a field of the new entity in the same edit."),
                ),
        )
        .subcommand(
            verb("set", "Write one field.")
                .arg(required("ENTITY"))
                .arg(required("PATH"))
                .arg(required("VALUE"))
                .arg(
                    Arg::new("system")
                        .long("system")
                        .value_name("SYSTEM")
                        .action(ArgAction::Set)
                        .help("Which component, when the entity has several."),
                ),
        )
        .subcommand(verb("delete", "Remove an entity.").arg(required("ENTITY")))
        .subcommand(
            verb("move", "Write an entity's position.")
                .arg(required("ENTITY"))
                .arg(required("X"))
                .arg(required("Y"))
                .arg(required("Z")),
        )
        .subcommand(verb("undo", "Walk back the newest edit."))
        .subcommand(verb("redo", "Apply the newest undone edit again."))
}

fn edit_command() -> Command {
    let edit = Arg::new("e").short('e').action(ArgAction::Append);
    top("edit", EDIT_USAGE)
        .arg(required("DIR"))
        .arg(described(edit, EDIT_USAGE, "-e"))
        .arg(value(EDIT_USAGE, "serve").num_args(0..=1))
        .arg(flag(EDIT_USAGE, "lan"))
        .arg(flag(EDIT_USAGE, "json"))
        // One of the two, never both.
        .group(ArgGroup::new("mode").args(["e", "serve"]).required(true))
}

/// One of the root's commands, with its line in [`USAGE`]'s list, its own help
/// text's prose and its `-h`. Where a command has verbs, its `-h` is the one
/// the parser takes in place of a verb, and `global` options are the ones it
/// takes on either side of it.
fn top(name: &'static str, usage: &'static str) -> Command {
    let command = with_prose(Command::new(name).about(summary(name)), usage);
    match name {
        "settings" | "save" | "scene" => command.arg(help(usage).global(true)),
        _ => command.arg(help(usage)),
    }
}

fn required(value_name: &'static str) -> Arg {
    Arg::new(value_name).value_name(value_name).required(true)
}

fn help(usage: &'static str) -> Arg {
    flag(usage, "help").short('h')
}

/// `--long`, which takes nothing, described as `usage` does.
fn flag(usage: &'static str, long: &'static str) -> Arg {
    let arg = Arg::new(long).long(long).action(ArgAction::SetTrue);
    described(arg, usage, &format!("--{long}"))
}

/// `--long`, which takes a value, described as `usage` does.
fn value(usage: &'static str, long: &'static str) -> Arg {
    let arg = Arg::new(long).long(long).action(ArgAction::Set);
    described(arg, usage, &format!("--{long}"))
}

/// `arg` with the help, and the value's name, that `usage`'s options give
/// `spelling`.
fn described(arg: Arg, usage: &'static str, spelling: &str) -> Arg {
    let takes_value = arg.get_action().takes_values();
    match documented(usage, "OPTIONS", spelling, takes_value) {
        Some((value_name, text)) if takes_value => arg.value_name(value_name).help(text),
        Some((_, text)) => arg.help(text),
        None => arg,
    }
}

/// What `usage` says of the option `spelling`, under a heading that starts
/// with `heading`: the name of its value, empty unless it `takes_value`, and
/// the text beside it with the lines that continue it in the same column.
fn documented(
    usage: &'static str,
    heading: &str,
    spelling: &str,
    takes_value: bool,
) -> Option<(&'static str, String)> {
    let mut lines = usage.lines().peekable();
    let mut under = false;
    while let Some(line) = lines.next() {
        if !line.is_empty() && !line.starts_with(' ') {
            under = line.starts_with(heading);
            continue;
        }
        let mut rest = line.trim_start();
        let mut named = false;
        while under && rest.starts_with('-') {
            let (word, after) = rest.split_once(' ').unwrap_or((rest, ""));
            named |= word.trim_end_matches(',') == spelling;
            rest = after.trim_start();
        }
        if !named {
            continue;
        }
        let mut value_name = "";
        if takes_value {
            let (word, after) = rest.split_once(' ').unwrap_or((rest, ""));
            value_name = word.trim_matches(['<', '>', '[', ']']);
            rest = after.trim_start();
        }
        // Where the option's own line holds no text, the next line sets the
        // column.
        let mut column = (!rest.is_empty()).then(|| line.len() - rest.len());
        let mut text = rest.to_owned();
        while let Some(next) = lines.peek() {
            let indent = next.len() - next.trim_start().len();
            if next.trim().is_empty() || indent != *column.get_or_insert(indent) {
                break;
            }
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(next.trim());
            lines.next();
        }
        return Some((value_name, text));
    }
    None
}

/// The line [`USAGE`]'s command list gives `name`.
fn summary(name: &str) -> &'static str {
    USAGE
        .lines()
        .skip_while(|&line| line != "COMMANDS:")
        .find_map(|line| {
            let rest = line.trim_start().strip_prefix(name)?.strip_prefix(' ')?;
            let rest = rest.trim_start();
            match rest.strip_prefix('<') {
                Some(value) => value.split_once(' ').map(|(_, text)| text.trim_start()),
                None => Some(rest),
            }
        })
        .unwrap_or_default()
}

/// `command` with `usage`'s prose as its page's description: all of it but the
/// title line and the sections a page draws from the command itself.
fn with_prose(command: Command, usage: &str) -> Command {
    let mut prose = String::new();
    let mut drawn = false;
    for line in usage.lines().skip(1) {
        if !line.is_empty() && !line.starts_with(' ') {
            drawn = ["USAGE", "COMMANDS", "OPTIONS"]
                .iter()
                .any(|heading| line.starts_with(heading));
        }
        if !drawn {
            prose.push_str(line);
            prose.push('\n');
        }
    }
    match prose.trim_matches('\n') {
        "" => command,
        prose => command.long_about(prose.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::ffi::OsString;
    use std::path::PathBuf;

    use clap::ValueEnum as _;

    use super::*;
    use crate::args::{Invocation, parse};

    fn built() -> Command {
        let mut command = command();
        command.build();
        command
    }

    /// `command` and every command under it, each with the words that name it.
    fn tree<'a>(
        command: &'a Command,
        path: &mut Vec<&'a str>,
        out: &mut Vec<(Vec<&'a str>, &'a Command)>,
    ) {
        out.push((path.clone(), command));
        for sub in command.get_subcommands() {
            path.push(sub.get_name());
            tree(sub, path, out);
            path.pop();
        }
    }

    /// The `-x` and `--long` spellings of `arg`; none for a positional.
    fn spellings(arg: &Arg) -> Vec<String> {
        let short = arg.get_short().map(|short| format!("-{short}"));
        let long = arg.get_long().map(|long| format!("--{long}"));
        short.into_iter().chain(long).collect()
    }

    /// The parser's sources, which `body` reads a function's lines from.
    const PARSER: [&str; 11] = [
        include_str!("args.rs"),
        include_str!("args/bench.rs"),
        include_str!("args/capture.rs"),
        include_str!("args/crpix.rs"),
        include_str!("args/lod.rs"),
        include_str!("args/project.rs"),
        include_str!("args/screenshot.rs"),
        include_str!("args/settings.rs"),
        include_str!("args/sim.rs"),
        include_str!("save_args.rs"),
        include_str!("scene_args.rs"),
    ];

    /// What a parser function names that the model leaves out: `help`, which
    /// is `--help` spelled as a word, and the words taken only to be refused
    /// with a reason.
    const UNLISTED: &[(&str, &str)] = &[
        ("parse", "help"),
        ("parse_lod", "preview"),
        ("parse_save", "restore"),
        ("parse_import", "-o"),
        ("parse_import", "--out"),
        ("parse_import", "--output"),
    ];

    /// The lines of the parser function `name`, without its comment lines.
    fn body(name: &str) -> Vec<&'static str> {
        let starts = [
            format!("fn {name}("),
            format!("pub fn {name}("),
            format!("pub(super) fn {name}("),
        ];
        let mut bodies = Vec::new();
        for source in PARSER {
            let mut lines = source.lines();
            while let Some(line) = lines.next() {
                if starts.iter().any(|start| line.starts_with(start)) {
                    // To the brace in the first column, which ends it.
                    let body: Vec<&str> = lines
                        .by_ref()
                        .take_while(|&line| line != "}")
                        .filter(|line| !line.trim_start().starts_with("//"))
                        .collect();
                    bodies.push(body);
                }
            }
        }
        assert_eq!(bodies.len(), 1, "expected one parser function `{name}`");
        bodies.remove(0)
    }

    /// The string literals of a parser function's `body`: those shaped like an
    /// option wherever they are, and those shaped like a word where they are
    /// part of a match pattern.
    fn literals(body: &[&'static str]) -> (BTreeSet<&'static str>, BTreeSet<&'static str>) {
        let quoted = |text: &'static str| text.split('"').skip(1).step_by(2);
        let option = |literal: &&str| {
            let long = literal.strip_prefix("--").is_some_and(|name| {
                !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '-')
            });
            let short = literal.len() == 2
                && literal.starts_with('-')
                && literal.ends_with(|c: char| c.is_ascii_alphabetic());
            long || short
        };
        let word = |literal: &&str| {
            !literal.is_empty()
                && literal
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        };
        let mut options: BTreeSet<&str> = BTreeSet::new();
        let mut words: BTreeSet<&str> = BTreeSet::new();
        for (at, &line) in body.iter().enumerate() {
            options.extend(quoted(line).filter(option));
            let Some((pattern, _)) = line.split_once("=>") else {
                continue;
            };
            words.extend(quoted(pattern).filter(word));
            // The lines above that hold the rest of a pattern rustfmt wrapped,
            // or the pattern of a guard it put on a line of its own.
            let mut first = at;
            while first > 0
                && (body[first].trim_start().starts_with(['|', ')'])
                    || body[first].trim_start().starts_with("if ")
                    || body[first - 1].ends_with('('))
            {
                first -= 1;
                words.extend(quoted(body[first]).filter(word));
            }
        }
        (options, words)
    }

    /// A word is read from a pattern rustfmt wrapped, and from one whose guard
    /// it put on the next line, and from nothing around them.
    #[test]
    fn literals_reads_a_pattern_over_several_lines() {
        let wrapped = [
            r#"    let branch = match first.expect("given") {"#,
            r#"        Some("#,
            r#"            branch @ ("list""#,
            r#"            | "dump""#,
            r#"            | "diff"),"#,
            r#"        ) => branch,"#,
        ];
        assert_eq!(
            literals(&wrapped).1,
            BTreeSet::from(["list", "dump", "diff"])
        );
        let guarded = [
            r#"    let name = "other";"#,
            r#"        Some("report")"#,
            r#"            if ready =>"#,
        ];
        assert_eq!(literals(&guarded).1, BTreeSet::from(["report"]));
    }

    /// **The parser's words are the model's.** Every option and command the
    /// parser's functions match is in the model, and the model has no other.
    ///
    /// What this cannot see: a word matched by anything but a string literal
    /// in the command's `parse_*` function (a const, a helper of its own), which
    /// verb of a command an option belongs to, which options are required,
    /// positionals, the values an option takes beyond the words matched, and
    /// what the help says.
    #[test]
    fn the_model_has_the_parsers_commands_and_options() {
        let command = built();
        let mut commands = vec![(vec!["parse".to_owned()], &command)];
        for sub in command.get_subcommands() {
            let mut functions = vec![format!("parse_{}", sub.get_name())];
            if sub.get_name() == "scene" {
                functions.push("parse_verb".to_owned());
            }
            commands.push((functions, sub));
        }
        let mut unlisted: BTreeSet<(&str, &str)> = UNLISTED.iter().copied().collect();

        for (functions, model) in commands {
            let mut options: BTreeSet<&str> = BTreeSet::new();
            let mut words: BTreeSet<&str> = BTreeSet::new();
            for function in &functions {
                let (found_options, found_words) = literals(&body(function));
                options.extend(found_options);
                words.extend(found_words);
            }
            for &(function, literal) in UNLISTED {
                if functions.iter().any(|name| name == function)
                    && (options.remove(literal) | words.remove(literal))
                {
                    unlisted.remove(&(function, literal));
                }
            }

            // The root's options are its own; a command's are its verbs' too.
            let mut within = Vec::new();
            if functions[0] == "parse" {
                within.push(model);
            } else {
                let mut under = Vec::new();
                tree(model, &mut Vec::new(), &mut under);
                within.extend(under.into_iter().map(|(_, command)| command));
            }
            let args: Vec<&Arg> = within.iter().flat_map(|c| c.get_arguments()).collect();

            let listed: BTreeSet<String> = args.iter().flat_map(|arg| spellings(arg)).collect();
            let matched: BTreeSet<String> = options.iter().map(|&o| o.to_owned()).collect();
            assert_eq!(listed, matched, "{functions:?}: model, then parser");

            let subcommands: BTreeSet<&str> =
                model.get_subcommands().map(Command::get_name).collect();
            for name in &subcommands {
                assert!(words.contains(name), "{functions:?} matches no `{name}`");
            }
            let values: BTreeSet<String> = args
                .iter()
                .flat_map(|arg| arg.get_possible_values())
                .flat_map(|value| {
                    value
                        .get_name_and_aliases()
                        .map(str::to_owned)
                        .collect::<Vec<_>>()
                })
                .collect();
            for word in words {
                assert!(
                    subcommands.contains(word) || values.contains(word),
                    "{functions:?} matches `{word}`, which the model does not list"
                );
            }
        }
        assert!(unlisted.is_empty(), "no longer in the parser: {unlisted:?}");
    }

    /// The arguments after a command's own words that make it parse.
    const BASES: &[(&str, &[&str])] = &[
        ("", &[]),
        ("new", &["x"]),
        ("run", &[]),
        ("build", &[]),
        ("screenshot", &[]),
        ("replay", &["f"]),
        ("crpix", &["a.png", "-o", "s", "--clip", "c"]),
        ("lod stats", &["f"]),
        ("lod gen", &["f", "-o", "o"]),
        ("import", &["f"]),
        ("bench", &[]),
        ("sim", &[]),
        ("profile report", &["f"]),
        ("settings list", &[]),
        ("settings get", &["k"]),
        ("settings set", &["k", "v"]),
        ("settings preset", &[]),
        ("save list", &[]),
        ("save dump", &["f"]),
        ("save diff", &["a", "b"]),
        ("scene list", &["d"]),
        ("scene query", &["d", "e"]),
        ("scene spawn", &["d", "s"]),
        ("scene set", &["d", "e", "p", "v"]),
        ("scene delete", &["d", "e"]),
        ("scene move", &["d", "e", "1", "2", "3"]),
        ("scene undo", &["d"]),
        ("scene redo", &["d"]),
        ("edit", &["d", "-e", "undo"]),
    ];

    /// The command line for `path`, with what `spelling` needs beside it.
    fn line(path: &[&str], spelling: &str) -> Vec<OsString> {
        let name = path.join(" ");
        let mut base = BASES
            .iter()
            .find(|(command, _)| *command == name)
            .unwrap_or_else(|| panic!("no base arguments for `{name}`"))
            .1
            .to_vec();
        match (name.as_str(), spelling) {
            ("bench", _) => {
                let scenario = SCENARIO_FLAGS
                    .iter()
                    .find(|(flag, _)| *flag == spelling)
                    .map_or(SCENARIOS[0], |(_, owners)| owners[0]);
                base = vec!["--scenario", scenario.name()];
            }
            ("edit", "--serve") => base = vec!["d"],
            ("edit", "--lan") => base = vec!["d", "--serve"],
            _ => {}
        }
        path.iter().chain(&base).map(OsString::from).collect()
    }

    /// **The parser takes every option the model lists**, on the command it is
    /// listed on and with every value listed for it, and refuses one that is
    /// not listed.
    #[test]
    fn the_parser_takes_what_the_model_lists() {
        let command = built();
        let mut commands = Vec::new();
        tree(&command, &mut Vec::new(), &mut commands);

        for (path, model) in commands {
            // A command with verbs parses nothing without one.
            if !path.is_empty() && model.has_subcommands() {
                continue;
            }
            for arg in model.get_arguments() {
                for spelling in spellings(arg) {
                    let mut values: Vec<Option<String>> = arg
                        .get_possible_values()
                        .iter()
                        .flat_map(|value| {
                            value
                                .get_name_and_aliases()
                                .map(|name| Some(name.to_owned()))
                                .collect::<Vec<_>>()
                        })
                        .collect();
                    if values.is_empty() {
                        let sample = arg.get_action().takes_values().then(|| {
                            let name = arg.get_value_names().and_then(<[_]>::first);
                            match name.map(|name| name.as_str()) {
                                Some("WxH") => "2x2",
                                Some("L,R,T,B") => "1,1,1,1",
                                Some("PATH=VALUE") => "a=1",
                                Some("COMMAND") => "undo",
                                _ => "1",
                            }
                            .to_owned()
                        });
                        values.push(sample);
                    }
                    for value in values {
                        let mut argv = line(&path, &spelling);
                        argv.push(OsString::from(&spelling));
                        argv.extend(value.map(OsString::from));
                        let parsed = parse(argv.clone());
                        assert!(
                            !matches!(parsed, Invocation::BadUsage(_)),
                            "{argv:?}: {parsed:?}"
                        );
                    }
                }
            }
            let mut argv = line(&path, "--no-such-option");
            argv.push(OsString::from("--no-such-option"));
            let parsed = parse(argv.clone());
            assert!(
                matches!(parsed, Invocation::BadUsage(_)),
                "{argv:?}: {parsed:?}"
            );
        }
    }

    /// The model is one `clap` accepts, and every command and option in it got
    /// its text out of the help.
    #[test]
    fn every_command_and_option_is_described() {
        command().debug_assert();
        let command = built();
        let mut commands = Vec::new();
        tree(&command, &mut Vec::new(), &mut commands);

        for (path, model) in commands {
            let about = model.get_about().map(ToString::to_string);
            assert!(about.is_some_and(|text| !text.is_empty()), "{path:?}");
            for arg in model.get_arguments().filter(|arg| !arg.is_positional()) {
                let help = arg.get_help().map(ToString::to_string);
                assert!(
                    help.is_some_and(|text| !text.is_empty()),
                    "{path:?} {}",
                    arg.get_id()
                );
                if arg.get_action().takes_values() {
                    let name = arg.get_value_names().and_then(<[_]>::first);
                    assert!(
                        name.is_some_and(|name| !name.is_empty()),
                        "{path:?} {}",
                        arg.get_id()
                    );
                }
            }
        }
    }

    #[test]
    fn completions_name_the_commands_for_every_shell() {
        for &shell in Shell::value_variants() {
            let mut out = Vec::new();
            write_completions(shell, &mut out).expect("write completions");
            let script = String::from_utf8(out).expect("completions are UTF-8");
            assert!(script.contains("screenshot"), "{shell}: {script:?}");
        }
    }

    /// A directory that is removed when the test ends.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("crcbl-docgen-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("a temporary directory");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn man_dir_writes_a_page_for_every_command_and_nothing_else() {
        let dir = TempDir::new();
        clap_mangen::generate_to(command(), &dir.0).expect("write man pages");

        let command = command();
        let mut commands = Vec::new();
        tree(&command, &mut Vec::new(), &mut commands);
        let mut expected = BTreeSet::new();
        for (path, _) in commands {
            let page: Vec<&str> = std::iter::once("crcbl").chain(path).collect();
            let page = format!("{}.1", page.join("-"));
            assert!(expected.insert(page), "two commands share a page name");
        }
        assert!(expected.contains("crcbl-lod-stats.1"), "{expected:?}");
        let written: BTreeSet<String> = std::fs::read_dir(&dir.0)
            .expect("read the directory")
            .map(|entry| {
                let name = entry.expect("read an entry").file_name();
                name.into_string().expect("page names are UTF-8")
            })
            .collect();
        assert_eq!(written, expected);

        for name in ["crcbl-save.1", "crcbl-save-dump.1", "crcbl-save-diff.1"] {
            let page = std::fs::read_to_string(dir.0.join(name)).expect("read a page");
            assert!(page.contains("A FILE starting with"), "{name}: {page:?}");
        }

        for name in &written {
            let page = std::fs::read_to_string(dir.0.join(name)).expect("read a page");
            let title = name.trim_end_matches(".1");
            assert!(
                page.contains(&format!(".TH {title} 1 ")),
                "{name}: {page:?}"
            );
        }
    }
}
