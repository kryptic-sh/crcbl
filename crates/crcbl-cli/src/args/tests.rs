use super::*;

use std::path::Path;

use crcbl::args::MAX_TICK_HZ;
use crcbl_sprite::{NineSlice, SampleMode};
use crcbl_store::settings::SETTINGS_FILE;

fn parse_args(args: &[&str]) -> Invocation {
    parse(args.iter().map(OsString::from))
}

fn command(args: &[&str]) -> Command {
    match parse_args(args) {
        Invocation::Command(command) => command,
        other => panic!("expected a command, got {other:?}"),
    }
}

#[test]
fn the_three_p0_subcommands_parse() {
    assert!(matches!(command(&["new", "game"]), Command::New(_)));
    assert!(matches!(command(&["run"]), Command::Run(_)));
    assert!(matches!(command(&["build"]), Command::Build(_)));
}

/// `--json` on *every* subcommand is a stated design rule, so it is tested
/// as one rather than per command.
#[test]
fn json_is_accepted_by_every_subcommand() {
    for args in [
        vec!["new", "game", "--json"],
        vec!["run", "--json"],
        vec!["build", "--json"],
        vec!["screenshot", "--json"],
        vec!["replay", "file.crpl", "--json"],
        vec![
            "replay",
            "--recover",
            "file.crpl.spool",
            "file.crpl",
            "--json",
        ],
        vec!["crpix", "a.png", "-o", "a.crpix", "--json"],
        vec!["lod", "stats", "a.gltf", "--json"],
        vec!["lod", "gen", "a.gltf", "-o", "a.dag", "--json"],
        vec!["import", "a.gltf", "--json"],
        vec!["bench", "--scenario", "jobs", "--json"],
        vec!["bench", "--scenario", "phys", "--json"],
        vec!["sim", "--json"],
        vec!["profile", "report", "a.crcblprof", "--json"],
        vec!["settings", "--app", "g", "list", "--json"],
        vec!["settings", "--app", "g", "get", "a.b", "--json"],
        vec!["settings", "--app", "g", "set", "a.b", "c", "--json"],
        vec!["save", "list", "--json"],
        vec!["save", "dump", "a.crb", "--json"],
        vec!["save", "diff", "a.crb", "b.crb", "--json"],
    ] {
        assert!(command(&args).json(), "{args:?} should have set --json");
    }
}

/// `profile` has one verb, `report`, which takes one capture and an
/// optional trace path; anything else is a bad invocation that says why.
#[test]
fn profile_report_takes_a_capture_and_an_optional_trace() {
    let Command::Profile(args) =
        command(&["profile", "report", "a.crcblprof", "--chrome", "a.json"])
    else {
        panic!("`profile report` is the profile command");
    };
    assert_eq!(args.file, Path::new("a.crcblprof"));
    assert_eq!(args.chrome.as_deref(), Some(Path::new("a.json")));
    assert!(!args.json);

    for (args, says) in [
        (vec!["profile"], "needs a verb"),
        (vec!["profile", "export", "a.crcblprof"], "no verb `export`"),
        (vec!["profile", "report"], "needs a .crcblprof"),
        (vec!["profile", "report", "a", "b"], "a second one"),
        (
            vec!["profile", "report", "a", "--chrome"],
            "needs an output path",
        ),
    ] {
        let Invocation::BadUsage(message) = parse_args(&args) else {
            panic!("{args:?} is not a usable invocation");
        };
        assert!(message.contains(says), "{args:?}: {message}");
    }
}

#[test]
fn new_takes_a_name_and_its_options() {
    let Command::New(args) = command(&[
        "new",
        "mygame",
        "--path",
        "/tmp/x",
        "--engine",
        "/src/crcbl",
        "--force",
    ]) else {
        panic!("expected new");
    };
    assert_eq!(args.name, "mygame");
    assert_eq!(args.path.as_deref(), Some(std::path::Path::new("/tmp/x")));
    assert_eq!(
        args.engine.as_deref(),
        Some(std::path::Path::new("/src/crcbl"))
    );
    assert!(args.force);
}

#[test]
fn run_passes_everything_after_a_double_dash_to_the_game() {
    let Command::Run(args) = command(&[
        "run",
        "--headless",
        "--",
        "--headless",
        "--frames",
        "3",
        "--json",
    ]) else {
        panic!("expected run");
    };
    assert!(args.headless);
    assert!(!args.json, "`--json` after `--` belongs to the game");
    assert_eq!(
        args.passthrough,
        ["--headless", "--frames", "3", "--json"].map(OsString::from)
    );
}

/// The difference between "unknown target" and "wrong tool" is the
/// difference between a typo and a signpost, so `wasm` parses and is
/// refused downstream — see [`crate::cargo`].
#[test]
fn wasm_is_a_recognized_target_and_anything_else_is_not() {
    let Command::Build(args) = command(&["build", "--target", "wasm"]) else {
        panic!("expected build");
    };
    assert_eq!(args.target, Target::Wasm);
    assert!(matches!(
        parse_args(&["build", "--target", "ps5"]),
        Invocation::BadUsage(_)
    ));
}

#[test]
fn help_and_version_are_reachable_from_everywhere() {
    assert_eq!(parse_args(&["--help"]), Invocation::Help(USAGE));
    assert_eq!(parse_args(&["help"]), Invocation::Help(USAGE));
    assert_eq!(parse_args(&["new", "--help"]), Invocation::Help(NEW_USAGE));
    assert_eq!(parse_args(&["run", "-h"]), Invocation::Help(RUN_USAGE));
    assert_eq!(
        parse_args(&["build", "--help"]),
        Invocation::Help(BUILD_USAGE)
    );
    assert_eq!(parse_args(&["-V"]), Invocation::Version);
}

/// Exit code 2 is a contract; every path to it is enumerated so none of
/// them can silently become "succeeded with a default".
#[test]
fn bad_invocations_are_named() {
    for args in [
        vec![],
        vec!["frobnicate"],
        vec!["--nope"],
        vec!["new"],
        vec!["new", "a", "b"],
        vec!["new", "game", "--path"],
        vec!["new", "game", "--engine"],
        vec!["new", "game", "--wat"],
        vec!["run", "stray"],
        vec!["run", "-p"],
        vec!["build", "--target"],
        vec!["build", "--target", "ps5"],
        vec!["build", "stray"],
        vec!["replay"],
        vec!["replay", "--recover"],
        vec!["replay", "--recover", "file.crpl.spool"],
        vec![
            "replay",
            "--recover",
            "a.spool",
            "--recover",
            "b.spool",
            "file.crpl",
        ],
        vec!["screenshot", "--size"],
        vec!["screenshot", "--size", "1920"],
        vec!["screenshot", "--size", "nonsensexthing"],
        vec!["screenshot", "--size", "0x1080"],
        vec!["screenshot", "--size", "1920x0"],
        // The two the review names: an overflowing product and a 40 GB
        // allocation. Both are exit 2, not a panic and not an OOM.
        vec!["screenshot", "--size", "4000000000x4000000000"],
        vec!["screenshot", "--size", "100000x100000"],
        vec!["screenshot", "--size", "16385x16"],
        vec!["screenshot", "--size", "16x16385"],
        vec!["screenshot", "-o"],
        // `crpix` needs both halves of its invocation, and every flag that
        // takes a value needs one.
        vec!["crpix"],
        vec!["crpix", "a.png"],
        vec!["crpix", "-o", "out.crpix"],
        vec!["crpix", "a.png", "-o"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--nine"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--nine", "4,4,4"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--nine", "4,4,4,4,4"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--nine", "4,4,4,x"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--nine", "-1,0,0,0"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--sample"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--sample", "linear"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--clip"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--clip", "two words"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--clip", "a:b"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--clip", ""],
        vec!["crpix", "a.png", "-o", "out.crpix", "--hold"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--hold", "many"],
        // The library writes no `@` for a hold of 0 and the parser refuses
        // `@ 0`, so a zero would silently read back as 1. `--clip` is here
        // so this case tests the zero and not the rule below it.
        vec![
            "crpix",
            "a.png",
            "-o",
            "out.crpix",
            "--clip",
            "flap",
            "--hold",
            "0",
        ],
        // A hold with nothing to hold: `--clip` is what writes the clip.
        vec!["crpix", "a.png", "-o", "out.crpix", "--hold", "6"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--nope"],
        // `lod` needs a branch and a file, `gen` needs somewhere to write,
        // and a flag that belongs to one branch is refused on the other
        // rather than ignored.
        vec!["lod"],
        vec!["lod", "frobnicate", "a.gltf"],
        vec!["lod", "stats"],
        vec!["lod", "gen"],
        vec!["lod", "gen", "a.gltf"],
        vec!["lod", "stats", "a.gltf", "b.gltf"],
        vec!["lod", "stats", "a.gltf", "-o", "out.dag"],
        vec!["lod", "stats", "a.gltf", "--force"],
        vec!["lod", "stats", "a.gltf", "--primitive", "0"],
        vec!["lod", "stats", "a.gltf", "--node"],
        vec!["lod", "stats", "a.gltf", "--node", "first"],
        vec!["lod", "stats", "a.gltf", "--node", "-1"],
        vec!["lod", "gen", "a.gltf", "-o"],
        vec!["lod", "gen", "a.gltf", "-o", "out.dag", "--primitive"],
        vec!["lod", "gen", "a.gltf", "-o", "out.dag", "--nope"],
    ] {
        assert!(
            matches!(parse_args(&args), Invocation::BadUsage(_)),
            "{args:?} should be a bad invocation"
        );
    }
}

/// Every option `lod` advertises reaches the struct the command reads, and
/// the branch is what decides which of them are legal.
#[test]
fn lod_takes_its_branch_its_file_and_the_options_that_belong_to_it() {
    let Command::Lod(args) = command(&[
        "lod",
        "gen",
        "meshes/car.glb",
        "-o",
        "car.dag",
        "--node",
        "3",
        "--primitive",
        "1",
        "--force",
    ]) else {
        panic!("expected lod");
    };
    assert_eq!(args.action, LodAction::Gen);
    assert_eq!(args.file, PathBuf::from("meshes/car.glb"));
    assert_eq!(args.output, Some(PathBuf::from("car.dag")));
    assert_eq!(args.node, Some(3));
    assert_eq!(args.primitive, Some(1));
    assert!(args.force);

    let Command::Lod(args) = command(&["lod", "stats", "car.glb"]) else {
        panic!("expected lod");
    };
    assert_eq!(args.action, LodAction::Stats);
    assert_eq!((args.node, args.primitive, args.output), (None, None, None));
    assert!(!args.force && !args.json);

    // `preview` parses so that the command can refuse it with a reason;
    // an unknown branch does not parse at all.
    let Command::Lod(args) = command(&["lod", "preview", "car.glb"]) else {
        panic!("expected lod");
    };
    assert_eq!(args.action, LodAction::Preview);
}

/// `lod --help` and `lod <branch> --help` are the same text, because there
/// is one page and a branch is not a subcommand with options of its own.
#[test]
fn lod_help_is_reachable_from_the_branch_as_well_as_the_command() {
    for argv in [
        vec!["lod", "--help"],
        vec!["lod", "-h"],
        vec!["lod", "stats", "--help"],
        vec!["lod", "gen", "a.gltf", "--help"],
    ] {
        assert_eq!(parse_args(&argv), Invocation::Help(LOD_USAGE), "{argv:?}");
    }
}

/// The one positional reaches the struct, `--json` is the only option, and
/// the path is taken verbatim — the asset-key rules are the command's, so a
/// name the parser cannot judge still parses.
#[test]
fn import_takes_one_file_and_the_json_flag() {
    let Command::Import(args) = command(&["import", "meshes/car.glb"]) else {
        panic!("expected import");
    };
    assert_eq!(args.file, PathBuf::from("meshes/car.glb"));
    assert!(!args.json);

    // Either order: the flag is not positional.
    for argv in [
        vec!["import", "car.glb", "--json"],
        vec!["import", "--json", "car.glb"],
    ] {
        let Command::Import(args) = command(&argv) else {
            panic!("expected import for {argv:?}");
        };
        assert_eq!((args.file, args.json), (PathBuf::from("car.glb"), true));
    }
}

#[test]
fn import_help_is_its_own_page() {
    for argv in [vec!["import", "--help"], vec!["import", "-h"]] {
        assert_eq!(
            parse_args(&argv),
            Invocation::Help(IMPORT_USAGE),
            "{argv:?}"
        );
    }
}

/// The file is required, a second one is refused, and an option `import`
/// does not have is refused as an option rather than swallowed as a path.
#[test]
fn import_refuses_a_malformed_invocation() {
    let Invocation::BadUsage(message) = parse_args(&["import"]) else {
        panic!("a missing file should be a bad invocation");
    };
    assert!(message.contains("needs a glTF file"), "{message}");

    let Invocation::BadUsage(message) = parse_args(&["import", "a.gltf", "b.gltf"]) else {
        panic!("two files should be a bad invocation");
    };
    assert!(message.contains("b.gltf"), "{message}");

    let Invocation::BadUsage(message) = parse_args(&["import", "a.gltf", "--frobnicate"]) else {
        panic!("an unknown option should be a bad invocation");
    };
    assert!(message.contains("--frobnicate"), "{message}");
}

/// `--out` is refused **with the reason**, not as an unknown option: the CLI
/// plan (`docs/tooling.md`) sketched it and nothing here writes one yet. The
/// difference is what tells a reader "not built" from "typo".
#[test]
fn import_refuses_the_output_directory_it_cannot_write() {
    for argv in [
        vec!["import", "car.glb", "--out", "cooked/"],
        vec!["import", "car.glb", "-o", "cooked/"],
        vec!["import", "car.glb", "--output", "cooked/"],
    ] {
        let Invocation::BadUsage(message) = parse_args(&argv) else {
            panic!("{argv:?} should be a bad invocation");
        };
        assert!(
            message.contains("--out") && message.contains("is not built"),
            "{argv:?} must be refused by name and with the reason: {message}"
        );
        assert!(
            !message.contains("cooked/"),
            "the refusal is about --out, not about the directory after it: {message}"
        );
    }
}

/// The help says the two things a reader would otherwise have to find out by
/// running it: `--out` is refused, and what was skipped arrives as warnings.
#[test]
fn the_import_help_says_what_it_does_not_do() {
    for value in ["--out", "warnings", "CRCBL_LOG"] {
        assert!(
            IMPORT_USAGE.contains(value),
            "`import --help` does not name `{value}`:\n{IMPORT_USAGE}"
        );
    }
}

/// The help text quotes the cap as a literal, so it is pinned to the
/// constant it describes.
#[test]
fn the_screenshot_help_names_the_real_size_cap() {
    let max = crcbl::screenshot::MAX_DIMENSION;
    assert!(
        SCREENSHOT_USAGE.contains(&max.to_string()),
        "`screenshot --help` must name the {max} cap:\n{SCREENSHOT_USAGE}"
    );
}

/// The scene selector, including the default: `crcbl screenshot` with no
/// `--scene` has to keep drawing what it drew before there was one, because
/// the golden-image suites that call it were written against that frame.
///
/// Every scene in [`SCENES`] is driven through the real parser rather than
/// through [`scene_from_name`], because the failure this guards is a name
/// the *parser* cannot reach — a table entry the `--scene` arm never
/// consults would pass a direct call and fail here.
#[test]
fn every_scene_in_the_table_is_reachable_and_the_default_is_still_the_cube() {
    use crcbl::screenshot::Scene;

    let Command::Screenshot(args) = command(&["screenshot"]) else {
        panic!("expected screenshot");
    };
    assert_eq!(args.scene, Scene::Cube, "the default frame moved");

    for &scene in SCENES {
        let name = scene_name(scene);
        let argv = vec!["screenshot", "--scene", name];
        let Command::Screenshot(args) = command(&argv) else {
            panic!("expected screenshot");
        };
        assert_eq!(args.scene, scene, "--scene {name}");
    }

    // Distinct names, because [`scene_from_name`] takes the first match: two
    // scenes sharing one word would make the second unreachable while every
    // assertion above still passed.
    let mut names: Vec<&str> = SCENES.iter().map(|&scene| scene_name(scene)).collect();
    let total = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), total, "two scenes answer to one --scene name");

    // A scene the CLI does not know is exit 2, not a silent fall back to the
    // default — a typo in a harness would otherwise compare the cube twice
    // and report that every shader agrees.
    for argv in [
        vec!["screenshot", "--scene"],
        vec!["screenshot", "--scene", "menu"],
    ] {
        assert!(
            matches!(parse_args(&argv), Invocation::BadUsage(_)),
            "{argv:?} should be a bad invocation"
        );
    }
}

/// `--help` lists what `--scene` takes, and the two are the same list.
///
/// The usage text is a literal — `concat!` takes literals and a `&'static
/// str` const is not one — so this is what stops it drifting from
/// [`SCENES`], exactly as `the_screenshot_help_names_the_real_size_cap`
/// stops it drifting from the size cap.
#[test]
fn the_screenshot_help_names_every_scene_it_will_draw() {
    for &scene in SCENES {
        let name = scene_name(scene);
        assert!(
            SCREENSHOT_USAGE.contains(name),
            "`screenshot --help` does not name the scene `{name}`:\n\
                 {SCREENSHOT_USAGE}"
        );
    }
}

/// The largest frame the engine will render is still a *good* invocation;
/// the bound is a cap, not an off-by-one.
#[test]
fn the_largest_accepted_size_is_the_engines_own_limit() {
    let max = crcbl::screenshot::MAX_DIMENSION;
    let Command::Screenshot(args) = command(&["screenshot", "--size", &format!("{max}x{max}")])
    else {
        panic!("expected screenshot");
    };
    assert_eq!((args.width, args.height), (max, max));
}

/// `std::env::args()` panics on a non-UTF-8 argument, and every one of
/// these flags takes a path. A path a filesystem accepts must reach the
/// command intact, and a non-UTF-8 value where only text will do must be
/// exit 2 rather than exit 101.
#[cfg(unix)]
#[test]
fn a_non_utf8_path_survives_and_a_non_utf8_name_is_exit_two() {
    use std::os::unix::ffi::OsStringExt;

    let weird = || OsString::from_vec(b"/tmp/n\xfft-utf8".to_vec());
    let parse_os = |args: Vec<OsString>| parse(args);

    let Invocation::Command(Command::New(args)) = parse_os(vec![
        OsString::from("new"),
        OsString::from("mygame"),
        OsString::from("--path"),
        weird(),
        OsString::from("--engine"),
        weird(),
    ]) else {
        panic!("a non-UTF-8 --path/--engine is a usable invocation");
    };
    assert_eq!(args.path.as_deref(), Some(std::path::Path::new(&weird())));
    assert_eq!(args.engine.as_deref(), Some(std::path::Path::new(&weird())));

    let Invocation::Command(Command::Screenshot(args)) = parse_os(vec![
        OsString::from("screenshot"),
        OsString::from("-o"),
        weird(),
    ]) else {
        panic!("a non-UTF-8 -o is a usable invocation");
    };
    assert_eq!(args.output, std::path::PathBuf::from(weird()));

    let Invocation::Command(Command::Replay(args)) =
        parse_os(vec![OsString::from("replay"), weird()])
    else {
        panic!("a non-UTF-8 replay file is a usable invocation");
    };
    assert_eq!(args.file, std::path::PathBuf::from(weird()));
    assert_eq!(args.recover, None);

    let Invocation::Command(Command::Replay(args)) = parse_os(vec![
        OsString::from("replay"),
        OsString::from("--recover"),
        weird(),
        OsString::from("out.crpl"),
    ]) else {
        panic!("a non-UTF-8 spool is a usable invocation");
    };
    assert_eq!(args.recover, Some(std::path::PathBuf::from(weird())));
    assert_eq!(args.file, std::path::PathBuf::from("out.crpl"));

    // Game arguments are the game's business, paths included.
    let Invocation::Command(Command::Run(args)) = parse_os(vec![
        OsString::from("run"),
        OsString::from("--"),
        OsString::from("--scene"),
        weird(),
    ]) else {
        panic!("expected run");
    };
    assert_eq!(args.passthrough, vec![OsString::from("--scene"), weird()]);

    // And where the value has to be text, it is a named bad invocation.
    for args in [
        vec![weird()],
        vec![OsString::from("new"), weird()],
        vec![OsString::from("build"), OsString::from("-p"), weird()],
        vec![OsString::from("build"), OsString::from("--target"), weird()],
        vec![
            OsString::from("screenshot"),
            OsString::from("--size"),
            weird(),
        ],
    ] {
        assert!(
            matches!(parse_os(args.clone()), Invocation::BadUsage(_)),
            "{args:?} should be a bad invocation"
        );
    }
}

/// Every option `crpix` advertises reaches the struct the command reads,
/// and the inputs keep the order they were typed in — which is the frame
/// order of the sheet, so it is the one thing here that is not cosmetic.
#[test]
fn crpix_takes_its_inputs_in_order_and_all_of_its_options() {
    let Command::Crpix(args) = command(&[
        "crpix",
        "up.png",
        "mid.png",
        "down.png",
        "-o",
        "bird.crpix",
        "--force",
        "--nine",
        "1,2,3,4",
        "--sample",
        "smooth",
        "--clip",
        "flap",
        "--hold",
        "6",
    ]) else {
        panic!("expected crpix");
    };
    assert_eq!(
        args.inputs,
        ["up.png", "mid.png", "down.png"].map(PathBuf::from)
    );
    assert_eq!(args.output, PathBuf::from("bird.crpix"));
    assert!(args.force);
    // Left, right, top, bottom — the order `NineSlice::new` takes and the
    // order the generated `nine:` line is written in.
    assert_eq!(args.nine, Some(NineSlice::new(1, 2, 3, 4)));
    assert_eq!(args.sample, SampleMode::Smooth);
    assert_eq!(args.clip.as_deref(), Some("flap"));
    assert_eq!(args.hold, 6);
}

/// The defaults, stated as a test because they are the documented surface:
/// no nine-slice, `pixel`, no clip, a hold of one tick, and no overwrite.
#[test]
fn crpix_defaults_to_a_plain_sheet_that_will_not_overwrite() {
    let Command::Crpix(args) = command(&["crpix", "a.png", "-o", "a.crpix"]) else {
        panic!("expected crpix");
    };
    assert_eq!(args.nine, None);
    assert_eq!(args.sample, SampleMode::Pixel);
    assert_eq!(args.clip, None);
    assert_eq!(args.hold, 1);
    assert!(!args.force);
    assert!(!args.json);
}

/// An input path is a path: it may be anything a filesystem accepts, and
/// a flag-looking one after `-o` is that flag's value, not a new flag.
#[cfg(unix)]
#[test]
fn a_non_utf8_input_or_output_reaches_the_command() {
    use std::os::unix::ffi::OsStringExt;

    let weird = || OsString::from_vec(b"/tmp/fr\xffme.png".to_vec());
    let Invocation::Command(Command::Crpix(args)) = parse(vec![
        OsString::from("crpix"),
        weird(),
        OsString::from("-o"),
        weird(),
    ]) else {
        panic!("a non-UTF-8 input and output are a usable invocation");
    };
    assert_eq!(args.inputs, vec![PathBuf::from(weird())]);
    assert_eq!(args.output, PathBuf::from(weird()));
}

/// The `bench` defaults, stated as a test because they are the documented
/// surface — and because a sweep of `--chunk` only means something against
/// a starting point that is written down.
#[test]
fn bench_defaults_to_the_pass_it_stands_in_for() {
    let Command::Bench(args) = command(&["bench", "--scenario", "jobs"]) else {
        panic!("expected bench");
    };
    assert_eq!(args.scenario, BenchScenario::Jobs);
    assert_eq!(args.items, DEFAULT_BENCH_ITEMS);
    assert_eq!(args.chunk, DEFAULT_BENCH_CHUNK);
    assert_eq!(args.iterations, DEFAULT_BENCH_ITERATIONS);
    assert_eq!(args.warmup, DEFAULT_BENCH_WARMUP);
    // `None`, not a number: the pool's own rule is what picks it, and the
    // parser must not bake a worker count into the invocation.
    assert_eq!(args.workers, None);
    assert!(!args.json);

    let Command::Bench(args) = command(&[
        "bench",
        "--scenario",
        "jobs",
        "--workers",
        "0",
        "--items",
        "64",
        "--chunk",
        "8",
        "--iterations",
        "3",
        "--warmup",
        "0",
    ]) else {
        panic!("expected bench");
    };
    // Zero workers and zero warm-up are answers, not typos.
    assert_eq!(args.workers, Some(0));
    assert_eq!(args.warmup, 0);
    assert_eq!((args.items, args.chunk, args.iterations), (64, 8, 3));
}

/// A scenario that answers to nothing is refused **by name**, with the ones
/// that do exist listed — and omitting `--scenario` is refused the same way
/// rather than running whichever happens to be first.
#[test]
fn bench_refuses_an_unknown_scenario_and_names_the_ones_that_exist() {
    let Invocation::BadUsage(message) = parse_args(&["bench", "--scenario", "frobnicate"]) else {
        panic!("an unknown scenario is a bad invocation");
    };
    assert!(message.contains("frobnicate"), "{message}");
    assert!(message.contains("jobs"), "{message}");

    let Invocation::BadUsage(message) = parse_args(&["bench"]) else {
        panic!("a missing --scenario is a bad invocation");
    };
    for scenario in SCENARIOS {
        assert!(message.contains(scenario.name()), "{message}");
    }
}

/// **Every scenario in the table is reachable, answers to a distinct name,
/// and is named in the help.**
///
/// Driven through the real parser rather than through [`scenario_from_name`]
/// for the reason
/// `every_scene_in_the_table_is_reachable_and_the_default_is_still_the_cube`
/// gives: a table entry the `--scenario` arm never consults would pass a
/// direct call and fail here. The help check is what stops [`BENCH_USAGE`] —
/// a literal, because `concat!` takes literals — drifting from
/// [`SCENARIOS`], and it is the same guard the `--scene` list has.
#[test]
fn every_bench_scenario_is_reachable_distinctly_named_and_documented() {
    for &scenario in SCENARIOS {
        let name = scenario.name();
        let Command::Bench(args) = command(&["bench", "--scenario", name]) else {
            panic!("expected bench");
        };
        assert_eq!(args.scenario, scenario, "--scenario {name}");
        assert!(
            BENCH_USAGE.contains(name),
            "`bench --help` does not name the scenario `{name}`:\n{BENCH_USAGE}"
        );
    }

    // Distinct names, because [`scenario_from_name`] takes the first match:
    // two scenarios sharing one word would make the second unreachable
    // while every assertion above still passed.
    let mut names: Vec<&str> = SCENARIOS.iter().map(|&s| s.name()).collect();
    let total = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), total, "two scenarios answer to one --scenario");
}

/// The `phys` defaults, stated as a test for
/// `bench_defaults_to_the_pass_it_stands_in_for`'s reason — and because a
/// body count without a density is not a number anybody can use, so the
/// density the default run reports at has to be written down somewhere that
/// fails when it moves.
#[test]
fn bench_phys_defaults_to_a_crowd_at_a_stated_density() {
    let Command::Bench(args) = command(&["bench", "--scenario", "phys"]) else {
        panic!("expected bench");
    };
    assert_eq!(args.scenario, BenchScenario::Phys);
    assert_eq!(args.bodies, DEFAULT_BENCH_BODIES);
    assert_eq!(args.extent, DEFAULT_BENCH_EXTENT);
    // One tick, which is the run the scenario reported before `--ticks`
    // existed: every number already recorded against a default invocation
    // is a number this default still produces.
    assert_eq!(args.ticks, DEFAULT_BENCH_TICKS);
    // Shared with `jobs` rather than twinned, so a sweep of one scenario's
    // sample count is a sweep of the other's.
    assert_eq!(args.iterations, DEFAULT_BENCH_ITERATIONS);
    assert_eq!(args.warmup, DEFAULT_BENCH_WARMUP);

    let Command::Bench(args) = command(&[
        "bench",
        "--scenario",
        "phys",
        "--bodies",
        "500",
        "--extent",
        "12",
        "--ticks",
        "64",
        "--iterations",
        "3",
        "--warmup",
        "0",
    ]) else {
        panic!("expected bench");
    };
    assert_eq!((args.bodies, args.extent, args.ticks), (500, 12, 64));
    assert_eq!((args.iterations, args.warmup), (3, 0));

    // The help quotes each default as a literal, so it is pinned to the
    // constant it describes — `the_screenshot_help_names_the_real_size_cap`
    // and for the same reason: `BENCH_USAGE` is a literal, because
    // `concat!` takes literals, so nothing else can stop the two drifting.
    //
    // Searched inside the `phys` section rather than the whole page, and
    // for the whole `Default: N.` phrase: a bare `48` or `64` appears in the
    // other scenario's options too, and an assertion that a number is
    // *somewhere* on the page passes for a default that moved.
    let phys_options = BENCH_USAGE
        .split_once("OPTIONS (phys):")
        .expect("the help has a phys section")
        .1;
    for value in [
        DEFAULT_BENCH_BODIES,
        DEFAULT_BENCH_EXTENT,
        DEFAULT_BENCH_TICKS,
    ] {
        assert!(
            phys_options.contains(&format!("Default: {value}.")),
            "`bench --help` does not name the default {value}:\n{phys_options}"
        );
    }

    // And a count flag with nothing after it is exit 2, not a default.
    for argv in [
        vec!["bench", "--scenario", "phys", "--bodies"],
        vec!["bench", "--scenario", "phys", "--extent"],
        vec!["bench", "--scenario", "phys", "--ticks"],
        vec!["bench", "--scenario", "phys", "--bodies", "lots"],
        vec!["bench", "--scenario", "phys", "--ticks", "many"],
    ] {
        assert!(
            matches!(parse_args(&argv), Invocation::BadUsage(_)),
            "{argv:?} should be a bad invocation"
        );
    }
}

/// The `ecs` default, pinned for
/// `bench_defaults_to_the_pass_it_stands_in_for`'s reason, and the help
/// quoting it pinned to the constant for
/// `bench_phys_defaults_to_a_crowd_at_a_stated_density`'s.
#[test]
fn bench_ecs_defaults_to_a_world_of_the_stated_size() {
    let Command::Bench(args) = command(&["bench", "--scenario", "ecs"]) else {
        panic!("expected bench");
    };
    assert_eq!(args.scenario, BenchScenario::Ecs);
    assert_eq!(args.entities, DEFAULT_BENCH_ENTITIES);
    assert_eq!(args.iterations, DEFAULT_BENCH_ITERATIONS);
    assert_eq!(args.warmup, DEFAULT_BENCH_WARMUP);

    let Command::Bench(args) = command(&["bench", "--scenario", "ecs", "--entities", "300"]) else {
        panic!("expected bench");
    };
    assert_eq!(args.entities, 300);

    let ecs_options = BENCH_USAGE
        .split_once("OPTIONS (ecs):")
        .expect("the help has an ecs section")
        .1;
    assert!(
        ecs_options.contains(&format!("Default: {DEFAULT_BENCH_ENTITIES}.")),
        "`bench --help` does not name the default:\n{ecs_options}"
    );
    assert!(matches!(
        parse_args(&["bench", "--scenario", "ecs", "--entities"]),
        Invocation::BadUsage(_)
    ));
    // Refused where it is not read. Asserted by name here because
    // `a_bench_flag_is_refused_on_the_scenario_that_does_not_read_it` walks
    // `SCENARIO_FLAGS`, and so cannot see a flag the table forgot.
    for other in ["jobs", "phys"] {
        assert!(
            matches!(
                parse_args(&["bench", "--scenario", other, "--entities", "5"]),
                Invocation::BadUsage(_)
            ),
            "`--entities` was accepted on `{other}`"
        );
    }
}

/// **A flag that belongs to one scenario is refused on the other, by name,
/// and pointed at the scenario that reads it.**
///
/// `parse_lod`'s rule and its reason: a flag that silently does nothing
/// teaches that it works. Here it would teach that a density was applied to
/// a `jobs` run, or that a worker count changed a `phys` one — and the run
/// would print a plausible distribution either way.
///
/// Driven from [`SCENARIO_FLAGS`] so a flag added to the table without an
/// arm to accept it fails here too.
#[test]
fn a_bench_flag_is_refused_on_the_scenario_that_does_not_read_it() {
    for &(flag, owners) in SCENARIO_FLAGS {
        for &scenario in SCENARIOS {
            let argv = vec!["bench", "--scenario", scenario.name(), flag, "1"];
            if owners.contains(&scenario) {
                assert!(
                    matches!(parse_args(&argv), Invocation::Command(_)),
                    "{argv:?} is a scenario that owns {flag}"
                );
                continue;
            }
            let Invocation::BadUsage(message) = parse_args(&argv) else {
                panic!("{argv:?} should be a bad invocation");
            };
            assert!(message.contains(flag), "{message}");
            for owner in owners {
                assert!(message.contains(owner.name()), "{message}");
            }
            assert!(message.contains(scenario.name()), "{message}");
        }
    }
}

/// Every count a zero makes meaningless, each refused naming its own flag.
/// `--workers 0` and `--warmup 0` are in the accepted list above.
#[test]
fn bench_refuses_the_counts_a_zero_would_empty() {
    for (scenario, flag) in [
        ("jobs", "--items"),
        ("jobs", "--chunk"),
        ("jobs", "--iterations"),
        ("phys", "--bodies"),
        ("phys", "--extent"),
        ("phys", "--ticks"),
        ("phys", "--iterations"),
        ("ecs", "--entities"),
        ("ecs", "--iterations"),
    ] {
        let Invocation::BadUsage(message) =
            parse_args(&["bench", "--scenario", scenario, flag, "0"])
        else {
            panic!("`--scenario {scenario} {flag} 0` should be a bad invocation");
        };
        assert!(message.contains(flag), "{message}");
    }
    // And a count that is not a number at all.
    assert!(matches!(
        parse_args(&["bench", "--scenario", "jobs", "--items", "lots"]),
        Invocation::BadUsage(_)
    ));
}

/// `sim`'s defaults, and the range its tick rate is held to.
///
/// The defaults are pinned because they are the invocation every recorded
/// hash was produced by: a default that moved would silently reprice every
/// `hash:… ticks:1000` anybody has written down.
#[test]
fn sim_defaults_to_a_thousand_ticks_at_the_server_rate() {
    let Command::Sim(args) = command(&["sim"]) else {
        panic!("expected sim");
    };
    assert_eq!(args.ticks, DEFAULT_SIM_TICKS);
    assert_eq!(args.tick_hz, DEFAULT_SIM_TICK_HZ);
    assert_eq!(args.seed, DEFAULT_SIM_SEED);
    assert_eq!(args.threads, DEFAULT_SIM_THREADS);
    assert!(!args.json);

    let Command::Sim(args) = command(&[
        "sim",
        "--ticks",
        "7",
        "--tick-hz",
        "240",
        "--seed",
        "18446744073709551615",
    ]) else {
        panic!("expected sim");
    };
    // A seed no `usize` is guaranteed to hold, taken whole — see [`whole`].
    assert_eq!((args.ticks, args.tick_hz, args.seed), (7, 240, u64::MAX));

    let Command::Sim(args) = command(&["sim", "--threads", "8"]) else {
        panic!("expected sim");
    };
    assert_eq!(args.threads, 8);
    for argv in [
        vec!["sim", "--threads"],
        vec!["sim", "--threads", "0"],
        vec!["sim", "--threads", "-2"],
    ] {
        assert!(
            matches!(parse_args(&argv), Invocation::BadUsage(_)),
            "{argv:?} should be a bad invocation"
        );
    }
}

/// Both ends of the tick-rate range, refused at parse time.
///
/// Zero used to divide by zero computing the period and abort with exit 101
/// rather than the contracted exit 2; one above [`MAX_TICK_HZ`] truncates
/// the same division to a zero-nanosecond period, which `FrameClock::
/// with_period` asserts on. Both are bad invocations here.
#[test]
fn sim_refuses_a_tick_rate_that_has_no_period() {
    for rate in ["0", "1000000001", "4294967296", "-1", "banana"] {
        assert!(
            matches!(
                parse_args(&["sim", "--tick-hz", rate]),
                Invocation::BadUsage(_)
            ),
            "`--tick-hz {rate}` should be a bad invocation"
        );
    }
    for rate in ["1", "1000000000"] {
        let Command::Sim(args) = command(&["sim", "--tick-hz", rate]) else {
            panic!("`--tick-hz {rate}` is inside the range");
        };
        assert_eq!(args.tick_hz.to_string(), rate);
    }
    // A flag with nothing after it is exit 2, not a default.
    for argv in [
        vec!["sim", "--ticks"],
        vec!["sim", "--tick-hz"],
        vec!["sim", "--seed"],
        vec!["sim", "--ticks", "banana"],
        vec!["sim", "--seed", "banana"],
    ] {
        assert!(
            matches!(parse_args(&argv), Invocation::BadUsage(_)),
            "{argv:?} should be a bad invocation"
        );
    }
}

/// A scene argument and `--input` are refused by name rather than ignored: the
/// CLI plan sketched both, neither is built, and a positional silently dropped
/// would print a hash for a world nobody asked for.
#[test]
fn sim_refuses_the_scene_and_the_input_script_it_does_not_have() {
    for argv in [vec!["sim", "--input", "script.ron"], vec!["sim", "--hash"]] {
        assert!(
            matches!(parse_args(&argv), Invocation::BadUsage(_)),
            "{argv:?} should be a bad invocation"
        );
    }
    // The positional says *why* rather than reporting an unknown option,
    // and it quotes what was typed so the message is about this run.
    let Invocation::BadUsage(message) = parse_args(&["sim", "towers.scene"]) else {
        panic!("a scene argument should be a bad invocation");
    };
    assert!(message.contains("towers.scene"), "{message}");
    assert!(message.contains("--seed"), "{message}");
}

/// The help quotes each default and the tick-rate cap as literals, so they
/// are pinned to the constants they describe — `the_screenshot_help_names_
/// the_real_size_cap`'s arrangement, for its reason: [`SIM_USAGE`] is a
/// literal because `concat!` takes literals, so nothing else can stop the
/// two drifting.
#[test]
fn the_sim_help_names_the_real_defaults_and_the_tick_rate_cap() {
    for value in [
        format!("Default: {DEFAULT_SIM_TICKS}."),
        format!("Default: {DEFAULT_SIM_TICK_HZ}."),
        format!("Default: {DEFAULT_SIM_SEED}."),
        format!("Default: {DEFAULT_SIM_THREADS}."),
        format!("1..={MAX_TICK_HZ}"),
    ] {
        assert!(
            SIM_USAGE.contains(&value),
            "`sim --help` does not name `{value}`:\n{SIM_USAGE}"
        );
    }
    // And the output contract, which the docs and every consumer read.
    assert!(
        SIM_USAGE.contains("hash:<hex> ticks:<n> final_tick:<n>"),
        "{SIM_USAGE}"
    );
}

#[test]
fn project_names_are_checked_before_anything_is_written() {
    for name in ["", "1game", "my game", "my.game", "crate", "std", "-x"] {
        assert!(
            matches!(parse_args(&["new", name]), Invocation::BadUsage(_)),
            "`{name}` should be rejected"
        );
    }
    for name in ["mygame", "my-game", "my_game", "game2"] {
        assert!(
            matches!(parse_args(&["new", name]), Invocation::Command(_)),
            "`{name}` should be accepted"
        );
    }
}
// ── settings ────────────────────────────────────────────────────────

fn settings(args: &[&str]) -> SettingsArgs {
    match command(args) {
        Command::Settings(parsed) => parsed,
        other => panic!("expected `settings`, got {other:?}"),
    }
}

/// Each branch parses to its own action, and only the branches that take a
/// key and a value carry them.
#[test]
fn settings_parses_its_four_subcommands() {
    let list = settings(&["settings", "list"]);
    assert_eq!(list.action, SettingsAction::List);
    assert_eq!((list.key.as_deref(), list.value.as_deref()), (None, None));

    let get = settings(&["settings", "get", "engine.video.shadows"]);
    assert_eq!(get.action, SettingsAction::Get);
    assert_eq!(get.key.as_deref(), Some("engine.video.shadows"));
    assert_eq!(get.value, None);

    let set = settings(&["settings", "set", "engine.video.shadows", "false"]);
    assert_eq!(set.action, SettingsAction::Set);
    assert_eq!(set.key.as_deref(), Some("engine.video.shadows"));
    assert_eq!(set.value.as_deref(), Some("false"));

    let preset = settings(&["settings", "preset", "low"]);
    assert_eq!(preset.action, SettingsAction::Preset);
    assert_eq!(preset.tier.as_deref(), Some("low"));
    assert_eq!(
        (preset.key.as_deref(), preset.value.as_deref()),
        (None, None),
        "a tier is not a key and not a value"
    );
}

/// **`preset` is the one branch whose argument is optional**, and the
/// parser judges neither half of it: the bare form prints the tier the file
/// is on, and which words *are* tiers is `crcbl::settings::presets`'
/// knowledge — a parser holding that list would be a second copy of it.
#[test]
fn a_preset_takes_a_tier_or_nothing_and_the_parser_judges_neither() {
    let bare = settings(&["settings", "preset"]);
    assert_eq!(bare.action, SettingsAction::Preset);
    assert_eq!(bare.tier, None);

    // Not a tier, and still parsed: the refusal is the command's, so that
    // it can name the tiers that do exist.
    let nonsense = settings(&["settings", "preset", "ultra"]);
    assert_eq!(nonsense.tier.as_deref(), Some("ultra"));

    // Every other branch leaves it alone.
    for argv in [
        vec!["settings", "list"],
        vec!["settings", "get", "a.b"],
        vec!["settings", "set", "a.b", "c"],
    ] {
        assert_eq!(settings(&argv).tier, None, "{argv:?}");
    }
}

/// `--app` and `--config-dir` are accepted on either side of the
/// subcommand, because every other command here takes its flags in any
/// position and a settings invocation typed the natural way must not be a
/// usage error.
#[test]
fn settings_takes_its_options_before_or_after_the_subcommand() {
    for argv in [
        vec![
            "settings",
            "--app",
            "mygame",
            "--config-dir",
            "/tmp/c",
            "get",
            "a.b",
        ],
        vec![
            "settings",
            "get",
            "a.b",
            "--app",
            "mygame",
            "--config-dir",
            "/tmp/c",
        ],
        vec![
            "settings",
            "--app",
            "mygame",
            "get",
            "--config-dir",
            "/tmp/c",
            "a.b",
        ],
    ] {
        let parsed = settings(&argv);
        assert_eq!(parsed.app.as_deref(), Some("mygame"), "{argv:?}");
        assert_eq!(
            parsed.config_dir.as_deref(),
            Some(Path::new("/tmp/c")),
            "{argv:?}"
        );
        assert_eq!(parsed.key.as_deref(), Some("a.b"), "{argv:?}");
    }
}

/// A negative number is an ordinary settings value and starts with the
/// character that opens an option, so there has to be a way to type one.
#[test]
fn settings_takes_a_value_that_looks_like_an_option_after_a_double_dash() {
    let parsed = settings(&["settings", "set", "game.offset", "--", "-7"]);
    assert_eq!(parsed.value.as_deref(), Some("-7"));
    // Without it, `-7` is what it looks like.
    assert!(matches!(
        parse_args(&["settings", "set", "game.offset", "-7"]),
        Invocation::BadUsage(_)
    ));
}

/// Every shape that is not an invocation, each for a different reason: no
/// branch, a branch that does not exist, a missing key, a missing value, an
/// argument too many, a key that could not be written back, and an `--app`
/// that would put `settings.toml` somewhere nobody named.
#[test]
fn settings_refuses_a_malformed_invocation() {
    for argv in [
        vec!["settings"],
        vec!["settings", "frobnicate"],
        vec!["settings", "get"],
        vec!["settings", "set"],
        vec!["settings", "set", "a.b"],
        vec!["settings", "list", "a.b"],
        vec!["settings", "get", "a.b", "c"],
        vec!["settings", "set", "a.b", "c", "d"],
        vec!["settings", "preset", "low", "medium"],
        vec!["settings", "get", ""],
        vec!["settings", "get", "a..b"],
        vec!["settings", "get", ".a"],
        vec!["settings", "get", "a."],
        vec!["settings", "get", "a b"],
        vec!["settings", "get", "a/b"],
        vec!["settings", "--app", "", "list"],
        vec!["settings", "--app", "..", "list"],
        vec!["settings", "--app", "a/b", "list"],
        vec!["settings", "--app", "-x", "list"],
        vec!["settings", "--app"],
        vec!["settings", "--config-dir"],
        vec!["settings", "--config-dir", "", "list"],
        vec!["settings", "--frobnicate", "list"],
    ] {
        assert!(
            matches!(parse_args(&argv), Invocation::BadUsage(_)),
            "{argv:?} should be a bad invocation"
        );
    }
}

/// `..` as an app name is the one refusal that is a boundary and not a
/// style rule: it would resolve the settings file outside the config
/// directory the platform named.
#[test]
fn an_app_name_is_a_single_path_component() {
    for name in ["", "..", ".", "a/b", "a\\b", "-x", "a b", "a.b"] {
        assert!(
            check_app_name(name).is_err(),
            "`{name}` must not become a directory name"
        );
    }
    for name in ["mygame", "my-game", "my_game", "2048"] {
        assert!(check_app_name(name).is_ok(), "`{name}` is a usable name");
    }
}

#[test]
fn settings_help_is_the_settings_help() {
    for argv in [
        vec!["settings", "--help"],
        vec!["settings", "-h"],
        vec!["settings", "get", "--help"],
        vec!["settings", "set", "a.b", "c", "--help"],
        vec!["settings", "preset", "--help"],
    ] {
        assert_eq!(
            parse_args(&argv),
            Invocation::Help(SETTINGS_USAGE),
            "{argv:?}"
        );
    }
}

/// The help names the file it reads and the escape hatch for a value that
/// looks like an option, because both are things a user cannot discover by
/// trying.
#[test]
fn the_settings_help_names_the_file_and_the_double_dash() {
    for value in [
        SETTINGS_FILE,
        "set game.offset -- -7",
        "--app",
        "--config-dir",
        // A tier is not a key, so `preset` is the one branch a person
        // cannot guess the existence of from the other three.
        "preset [<TIER>]",
    ] {
        assert!(
            SETTINGS_USAGE.contains(value),
            "`settings --help` does not name `{value}`:\n{SETTINGS_USAGE}"
        );
    }
}
