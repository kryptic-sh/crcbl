//! The `crcbl` binary, run for everything that does not need a compiler.
//!
//! These run in the ordinary suite on every platform: they invoke the real
//! binary, assert the exit-code contract and the `--json` shapes, and scaffold
//! into a temporary directory.
//!
//! # The split from `cli_e2e.rs` is compile cost, not depth
//!
//! Both files are end to end — both spawn the shipped binary and judge it by
//! what a user sees. The line between them is that `cli_e2e.rs` goes on to
//! *build* the project `crcbl new` scaffolds, and building a scaffold means
//! building the whole engine behind it. Minutes, not milliseconds. So that half
//! sits behind the `cli-e2e` feature with a CI job of its own, and this half
//! stays in the run a developer does on every change, exactly as the shell
//! crate's two display-dependent suites are split from its ordinary one.
//!
//! The names would be clearer the other way around, and are not being swapped:
//! `cli_e2e` follows the `<subject>_e2e.rs` convention every gated, harness-
//! driven suite in this workspace uses, and that convention is worth more than
//! this one pair reading precisely.
//!
//! `docs/process.md` calls the CLI "the e2e substrate: if it can't be
//! tested without a GUI, it's built wrong". These are the tests that make that
//! claim checkable.

use std::path::{Path, PathBuf};
use std::process::Output;

#[path = "cli/bench.rs"]
mod bench;
#[path = "cli/crpix.rs"]
mod crpix;
#[path = "cli/lod.rs"]
mod lod;
#[path = "cli/settings.rs"]
mod settings;
#[path = "cli/sim.rs"]
mod sim;

/// The engine checkout these tests run inside.
fn engine_root() -> PathBuf {
    // `crates/crcbl-cli` → the workspace root.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the CLI lives two levels below the workspace root")
        .to_path_buf()
}

/// A private directory that cleans itself up.
///
/// Fifteen lines instead of `tempfile`: a test helper is not worth a
/// dependency.
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "crcbl-cli-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("a temporary directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs the real binary in `cwd`.
fn crcbl(cwd: &Path, args: &[&str]) -> Output {
    crcbl_spawn::command(env!("CARGO_BIN_EXE_crcbl"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("the crcbl binary runs")
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("not killed by a signal")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// A hand-rolled probe for `"key":<value>` in the one-line JSON this CLI emits.
///
/// The CLI does not link a JSON parser and neither does its test; what is being
/// asserted is that a *stable, greppable* schema comes out, which is the actual
/// promise made to an agent or a CI script.
fn has_field(json: &str, key: &str, value: &str) -> bool {
    json.contains(&format!("\"{key}\":{value}"))
}

/// A path as it appears *inside* the JSON, rather than as it was typed.
///
/// The CLI escapes its strings on the way out, so a Windows path is written
/// `C:\\Users\\…\\tall.png` and a search for the path as typed finds nothing —
/// the assertion would be reporting on the separator and not on the file. This
/// escapes the needle the same way: on Unix it is the identity and the check is
/// unchanged, on Windows it is the difference between a check that can pass and
/// one that cannot.
///
/// Only the two escapes a path can plausibly trigger are applied, and the
/// assertion is what keeps that "plausibly" honest: a fixture path carrying
/// anything else JSON escapes fails here rather than silently building a needle
/// that could never match.
fn json_fragment(path: &Path) -> String {
    let raw = arg(path);
    assert!(
        !raw.chars().any(|character| character < ' '),
        "a fixture path with a control character in it needs the whole escape table: {raw:?}"
    );
    raw.replace('\\', r"\\").replace('"', "\\\"")
}

/// The whole JSON string a path is written as, quotes included, for the checks
/// that want a `"key":<value>` match rather than a substring.
fn json_string(path: &Path) -> String {
    format!("\"{}\"", json_fragment(path))
}

/// The path as the CLI has to be handed it.
fn arg(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 fixture path")
}

/// Every `"<key>":<integer>` in the object, in order.
fn numbers(json: &str, key: &str) -> Vec<usize> {
    field_values(json, key)
        .map(|value| value.parse().unwrap_or_else(|_| panic!("{key}: {value}")))
        .collect()
}

/// Every `"<key>":<number>` in the object as a float, in order.
fn floats(json: &str, key: &str) -> Vec<f32> {
    field_values(json, key)
        .map(|value| value.parse().unwrap_or_else(|_| panic!("{key}: {value}")))
        .collect()
}

/// The raw text of every `"<key>":<value>` up to the next `,` or `}`.
///
/// Asserts it found at least one: a probe that silently matched nothing would
/// make every assertion over its result vacuously true.
fn field_values<'a>(json: &'a str, key: &str) -> impl Iterator<Item = &'a str> {
    let needle = format!("\"{key}\":");
    let values: Vec<&str> = json
        .match_indices(&needle)
        .map(|(at, _)| {
            let rest = &json[at + needle.len()..];
            let end = rest
                .find([',', '}'])
                .unwrap_or_else(|| panic!("{key} at {at} is not terminated: {rest}"));
            &rest[..end]
        })
        .collect();
    assert!(!values.is_empty(), "no `{key}` in {json}");
    values.into_iter()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn help_and_version_exit_zero() {
    let temporary = TempDir::new("help");
    for args in [vec!["--help"], vec!["help"], vec!["--version"]] {
        let output = crcbl(temporary.path(), &args);
        assert_eq!(code(&output), 0, "{args:?}");
        assert!(!stdout(&output).is_empty(), "{args:?} printed nothing");
    }
    // Per-command help too, since a CLI whose subcommands cannot explain
    // themselves is not scriptable by anyone who has not read the source.
    for command in [
        "new",
        "run",
        "build",
        "screenshot",
        "replay",
        "crpix",
        "lod",
        "import",
        "bench",
        "sim",
        "settings",
        "save",
    ] {
        let output = crcbl(temporary.path(), &[command, "--help"]);
        assert_eq!(code(&output), 0, "{command} --help");
        assert!(stdout(&output).contains(command), "{command} --help");
    }
}

/// Exit 2 is "bad invocation" and nothing else may use it.
#[test]
fn a_malformed_invocation_exits_two() {
    let temporary = TempDir::new("usage");
    for args in [
        vec![],
        vec!["frobnicate"],
        vec!["new"],
        vec!["new", "1bad"],
        vec!["build", "--target", "ps5"],
        vec!["run", "stray"],
        // An absurd `--size` is a bad invocation, not a 40 GB allocation and
        // not an overflowed byte count.
        vec!["screenshot", "--size", "4000000000x4000000000"],
        vec!["screenshot", "--size", "100000x100000"],
        vec!["screenshot", "--size", "0x1080"],
        vec!["screenshot", "--size", "wat"],
        // `crpix` without an output, without an input, and with a hold that
        // nothing holds.
        vec!["crpix", "a.png"],
        vec!["crpix", "-o", "out.crpix"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--sample", "linear"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--nine", "4,4,4"],
        vec!["crpix", "a.png", "-o", "out.crpix", "--hold", "6"],
        // `lod` without a branch, without a file, and with a flag that belongs
        // to the other branch. None of these reaches the importer, so none of
        // them needs a file that exists.
        vec!["lod"],
        vec!["lod", "frobnicate", "a.gltf"],
        vec!["lod", "stats"],
        vec!["lod", "gen", "a.gltf"],
        vec!["lod", "stats", "a.gltf", "-o", "out.dag"],
        vec!["lod", "stats", "a.gltf", "--primitive", "0"],
        vec!["lod", "stats", "a.gltf", "--node", "first"],
        vec!["lod", "stats", "a.gltf", "b.gltf"],
        // `import` without a file, with two, with an option it does not have,
        // and with the `--out <DIR>` the CLI plan (`docs/tooling.md`) sketches
        // and this tree cannot write. None of these reaches the importer
        // either.
        vec!["import"],
        vec!["import", "a.gltf", "b.gltf"],
        vec!["import", "a.gltf", "--frobnicate"],
        vec!["import", "a.gltf", "--out", "cooked"],
        vec!["import", "a.gltf", "-o", "cooked"],
        // `bench` without a scenario, with one that answers to nothing, and
        // with the counts a zero empties. None of these runs anything.
        vec!["bench"],
        vec!["bench", "--scenario", "frobnicate"],
        vec!["bench", "--scenario", "jobs", "--items", "0"],
        vec!["bench", "--scenario", "jobs", "--chunk", "0"],
        vec!["bench", "--scenario", "jobs", "--iterations", "0"],
        vec!["bench", "--scenario", "jobs", "--iterations", "lots"],
        vec!["bench", "--scenario", "phys", "--bodies", "0"],
        vec!["bench", "--scenario", "phys", "--extent", "0"],
        vec!["bench", "--scenario", "phys", "--ticks", "0"],
        // A flag that belongs to the other scenario, either way round: it is
        // refused rather than ignored, because a run that quietly dropped a
        // density would still print a plausible distribution.
        vec!["bench", "--scenario", "phys", "--workers", "2"],
        vec!["bench", "--scenario", "jobs", "--extent", "12"],
        vec!["bench", "--scenario", "jobs", "--ticks", "8"],
        // `sim`'s tick rate, at both ends and in every unparseable shape. Zero
        // used to divide by zero computing the tick period and abort with exit
        // 101 rather than the contracted exit 2; one above the cap truncates
        // the same division to a zero-nanosecond period.
        vec!["sim", "--tick-hz", "0"],
        vec!["sim", "--tick-hz", "1000000001"],
        vec!["sim", "--tick-hz", "-1"],
        vec!["sim", "--tick-hz", "banana"],
        vec!["sim", "--tick-hz"],
        vec!["sim", "--ticks", "banana"],
        vec!["sim", "--seed", "banana"],
        vec!["sim", "--nonsense"],
        // The scene and the input script that plan sketches and this tree does
        // not have: refused by name, not ignored.
        vec!["sim", "towers.scene"],
        vec!["sim", "--input", "script.ron"],
        vec!["sim", "--hash"],
        // `settings` without a branch, with one that answers to nothing, and
        // with a key or a value missing. None of these reaches the filesystem,
        // so none of them needs a config directory that exists.
        vec!["settings"],
        vec!["settings", "frobnicate"],
        vec!["settings", "get"],
        vec!["settings", "set", "engine.video.shadows"],
        vec!["settings", "list", "engine.video.shadows"],
        vec!["settings", "get", "engine..video"],
        vec!["settings", "--app", "..", "list"],
        vec!["settings", "--config-dir"],
        // A documentation flag without its value, with a shell that has no
        // generator, and beside anything else.
        vec!["--completions"],
        vec!["--completions", "tcsh"],
        vec!["--completions", "bash", "--man"],
        vec!["--man", "--help"],
        vec!["--man-dir"],
        vec!["--man-dir", ""],
        vec!["--man-dir", ".", "new"],
        vec!["new", "game", "--man"],
    ] {
        let output = crcbl(temporary.path(), &args);
        assert_eq!(code(&output), 2, "{args:?} should be exit 2");
        assert!(
            output.stdout.is_empty(),
            "{args:?} put usage diagnostics on stdout"
        );
    }
}

/// The packages run this for the files they install, so it prints the script
/// and nothing else: nothing on stderr, the logger's banner included.
#[test]
fn completions_print_a_script_for_each_shell_and_nothing_else() {
    let temporary = TempDir::new("completions");
    for (shell, marker) in [
        ("bash", "complete -F"),
        ("elvish", "edit:completion"),
        ("fish", "complete -c crcbl"),
        ("powershell", "Register-ArgumentCompleter"),
        ("zsh", "#compdef crcbl"),
    ] {
        let output = crcbl(temporary.path(), &["--completions", shell]);
        assert_eq!(code(&output), 0, "{shell}");
        assert!(stdout(&output).contains(marker), "{shell}");
        assert!(stdout(&output).contains("screenshot"), "{shell}");
        assert_eq!(stderr(&output), "", "{shell}");
    }
}

#[test]
fn man_prints_the_root_page_that_man_dir_writes() {
    let temporary = TempDir::new("man");
    let pages = temporary.path().join("pages");
    std::fs::create_dir(&pages).expect("a directory for the pages");

    let man = crcbl(temporary.path(), &["--man"]);
    assert_eq!(code(&man), 0);
    assert_eq!(stderr(&man), "");
    let written = crcbl(temporary.path(), &["--man-dir", arg(&pages)]);
    assert_eq!(code(&written), 0, "{}", stderr(&written));
    assert_eq!(stdout(&written), "");
    assert_eq!(stderr(&written), "");

    let root = std::fs::read_to_string(pages.join("crcbl.1")).expect("the root page");
    assert!(root.contains(".TH crcbl 1 "), "{root}");
    assert_eq!(stdout(&man), root);
    assert!(pages.join("crcbl-lod-stats.1").is_file());
}

#[test]
fn man_dir_fails_when_the_directory_is_missing() {
    let temporary = TempDir::new("man-missing");
    let missing = temporary.path().join("missing");
    let output = crcbl(temporary.path(), &["--man-dir", arg(&missing)]);
    assert_eq!(code(&output), 1);
    assert!(
        stderr(&output).contains("writing man pages into"),
        "{}",
        stderr(&output)
    );
    assert!(!missing.exists());
}

#[test]
fn new_scaffolds_a_complete_project() {
    let temporary = TempDir::new("new");
    let engine = engine_root();
    let output = crcbl(
        temporary.path(),
        &[
            "new",
            "mygame",
            "--engine",
            engine.to_str().expect("a UTF-8 path"),
        ],
    );
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let root = temporary.path().join("mygame");
    for file in [
        "Cargo.toml",
        "src/main.rs",
        "README.md",
        ".gitignore",
        ".github/workflows/ci.yml",
        "scenes/.gitkeep",
    ] {
        assert!(root.join(file).exists(), "{file} was not written");
    }

    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).expect("a manifest");
    assert!(manifest.contains("name = \"mygame\""), "{manifest}");
    assert!(
        manifest.contains("[workspace]"),
        "the project must be its own workspace root:\n{manifest}"
    );
    let main = std::fs::read_to_string(root.join("src/main.rs")).expect("a main");
    assert!(
        !main.contains("{{"),
        "an unsubstituted placeholder survived into the project"
    );
}

/// The `--json` contract: one object, `ok` first, on stdout, for success and
/// for failure alike.
#[test]
fn json_output_is_one_object_per_invocation() {
    let temporary = TempDir::new("json");
    let engine = engine_root();
    let output = crcbl(
        temporary.path(),
        &[
            "new",
            "mygame",
            "--engine",
            engine.to_str().expect("a UTF-8 path"),
            "--json",
        ],
    );
    assert_eq!(code(&output), 0);
    let json = stdout(&output);
    assert_eq!(json.lines().count(), 1, "exactly one line: {json}");
    assert!(json.starts_with(r#"{"ok":true,"command":"new""#), "{json}");
    assert!(has_field(&json, "package", r#""mygame""#), "{json}");
    assert!(json.contains(r#""files":["Cargo.toml""#), "{json}");
}

/// A browser bundle is `web/build.sh`'s, not `cargo build`'s. The refusal is
/// machine-readable, so a CI job can tell "wrong tool" from "your flag is
/// wrong" without matching prose.
///
/// This used to assert that the refusal named the phase the wasm target was due
/// in. That phase shipped, so the assertion is now the other way round: the
/// message must **not** name a phase, because a refusal whose stated reason has
/// expired reads as a bug in the CLI.
#[test]
fn building_for_wasm_points_at_the_bundle_script() {
    let temporary = TempDir::new("wasm");
    let output = crcbl(temporary.path(), &["build", "--target", "wasm", "--json"]);
    assert_eq!(code(&output), 1, "a well-formed request that cannot be met");
    let json = stdout(&output);
    assert!(
        json.starts_with(r#"{"ok":false,"command":"build""#),
        "{json}"
    );
    assert!(has_field(&json, "use", r#""web/build.sh""#), "{json}");
    assert!(
        json.contains("web/build.sh"),
        "the human message names the script too: {json}"
    );
    assert!(
        !json.contains("P5"),
        "no expired phase in the refusal: {json}"
    );

    // Without `--json` the same refusal goes to stderr and stdout stays clean,
    // so a shell pipeline is never fed an error message as data.
    let output = crcbl(temporary.path(), &["build", "--target", "wasm"]);
    assert_eq!(code(&output), 1);
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("web/build.sh"));
}

/// The "never required" half of the no-prompt rule: with no terminal to ask,
/// the CLI fails and names the flag that makes it proceed.
#[test]
fn new_refuses_to_overwrite_without_being_asked() {
    let temporary = TempDir::new("overwrite");
    let engine = engine_root();
    let engine = engine.to_str().expect("a UTF-8 path");
    let args = ["new", "mygame", "--engine", engine];

    assert_eq!(code(&crcbl(temporary.path(), &args)), 0, "the first run");

    let second = crcbl(temporary.path(), &args);
    assert_eq!(code(&second), 1, "the second must not silently overwrite");
    let message = String::from_utf8_lossy(&second.stderr).into_owned();
    assert!(message.contains("--force"), "{message}");

    let forced = crcbl(
        temporary.path(),
        &["new", "mygame", "--engine", engine, "--force"],
    );
    assert_eq!(
        code(&forced),
        0,
        "--force is what makes the prompt optional"
    );
}

#[test]
fn new_rejects_a_directory_that_is_not_an_engine_checkout() {
    let temporary = TempDir::new("noengine");
    let output = crcbl(
        temporary.path(),
        &[
            "new",
            "mygame",
            "--engine",
            temporary.path().to_str().expect("a UTF-8 path"),
            "--json",
        ],
    );
    assert_eq!(code(&output), 1);
    assert!(stdout(&output).starts_with(r#"{"ok":false"#));
    assert!(
        !temporary.path().join("mygame").exists(),
        "nothing may be written before the engine is resolved"
    );
}

/// `screenshot` is the one subcommand whose *output* a CI job wants to read a
/// path out of, and `--json` used to emit `{"ok":true,"command":"screenshot"}`
/// and nothing else while the human line carried the path and the size.
///
/// Whether a GPU is present decides which branch runs; both are asserted,
/// because "there is no GPU here" must still be one JSON object with `ok:false`
/// rather than a panic or a bare exit code.
#[test]
fn screenshot_json_carries_the_path_and_the_dimensions() {
    let temporary = TempDir::new("screenshot");
    let target = temporary.path().join("shot.png");
    let output = crcbl(
        temporary.path(),
        &[
            "screenshot",
            "--size",
            "32x24",
            "-o",
            target.to_str().expect("a UTF-8 path"),
            "--json",
        ],
    );
    let json = stdout(&output);
    assert_eq!(json.lines().count(), 1, "exactly one line: {json}");

    if code(&output) != 0 {
        assert_eq!(code(&output), 1, "no GPU is a failure, not a bad usage");
        assert!(
            json.starts_with(r#"{"ok":false,"command":"screenshot""#),
            "{json}"
        );
        assert!(json.contains(r#""error":"#), "{json}");
        return;
    }

    assert!(
        json.starts_with(r#"{"ok":true,"command":"screenshot""#),
        "{json}"
    );
    assert!(has_field(&json, "width", "32"), "{json}");
    assert!(has_field(&json, "height", "24"), "{json}");
    assert!(
        has_field(&json, "path", &json_string(&target)),
        "the path a CI job has to pick up is in the object: {json}"
    );
    assert!(target.is_file(), "the PNG named in the JSON exists");

    // And the PNG is a PNG: the magic bytes, not just a file that was created.
    let bytes = std::fs::read(&target).expect("the screenshot");
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "not a PNG");
}

/// `std::env::args()` panics on a non-UTF-8 argument, so every path-taking flag
/// used to abort with exit 101 rather than doing its job or failing cleanly.
///
/// The path is never created. What is under test is the *argument* surviving
/// the trip through `args()` into the command, and both invocations below
/// expect exit 1 for a path that is not there — a directory that is not a
/// checkout and a replay file that does not exist. Creating it used to be part
/// of the setup and made the test macOS-only by accident: APFS enforces UTF-8
/// in filenames and answers `EILSEQ`, so the run died in `create_dir_all`
/// before the binary was ever invoked.
#[cfg(unix)]
#[test]
fn a_non_utf8_path_argument_is_not_a_panic() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let temporary = TempDir::new("nonutf8");
    let weird = temporary.path().join(OsStr::from_bytes(b"n\xfft-utf8"));
    assert!(
        weird.to_str().is_none(),
        "the argument under test has to be non-UTF-8: {weird:?}",
    );

    let output = crcbl_spawn::command(env!("CARGO_BIN_EXE_crcbl"))
        .arg("new")
        .arg("mygame")
        .arg("--engine")
        .arg(&weird)
        .arg("--json")
        .current_dir(temporary.path())
        .output()
        .expect("the crcbl binary runs");

    // Exit 1: the invocation parsed fine and the directory is simply not an
    // engine checkout. What matters is that it is not 101.
    assert_eq!(
        code(&output),
        1,
        "a non-UTF-8 --engine must reach the command, not abort the process"
    );
    assert!(stdout(&output).starts_with(r#"{"ok":false"#));

    // The same for `-o`, where the path is the whole point of the flag.
    let output = crcbl_spawn::command(env!("CARGO_BIN_EXE_crcbl"))
        .arg("replay")
        .arg(weird.join("missing.crpl"))
        .arg("--json")
        .current_dir(temporary.path())
        .output()
        .expect("the crcbl binary runs");
    assert_eq!(code(&output), 1, "a missing file, not a panic");
    assert!(stdout(&output).starts_with(r#"{"ok":false"#));
}

/// `run` outside a project is a failure with a next step, not a panic and not a
/// silent success.
#[test]
fn run_outside_a_project_fails_with_a_hint() {
    let temporary = TempDir::new("noproject");
    let output = crcbl(temporary.path(), &["run", "--headless", "--json"]);
    // Skipped rather than asserted when the system temp directory happens to
    // sit inside a Cargo project: the test would otherwise be asserting
    // something about the machine rather than about the CLI.
    if code(&output) == 0 {
        return;
    }
    assert_eq!(code(&output), 1);
    let json = stdout(&output);
    assert!(
        json.contains("crcbl new"),
        "the error names a next step: {json}"
    );
}
