//! `crcbl lod` and `crcbl import` end to end: LOD chains, DAGs and imports.

use super::*;

// ---------------------------------------------------------------------------
// `crcbl lod`
// ---------------------------------------------------------------------------

/// A triangle mesh: positions, and a triangle list over them.
type Mesh = (Vec<[f32; 3]>, Vec<u32>);

/// A `side`×`side` vertex grid over the dune surface, as one triangle list.
///
/// Curved rather than flat because a plane simplifies at no quadric cost at all:
/// every level of its DAG would report an error of zero, and a report that only
/// ever prints zero cannot be told from one that prints the wrong number.
///
/// **The surface is [`crcbl::shaders::dunes::height`]**, which is both the patch
/// the engine ships a committed DAG for and the fixture `crcbl-scene`'s own
/// simplifier tests decimate — so this exercises the report against the geometry
/// the rest of the workspace already reasons about, rather than a third surface.
/// It is also a quartic and calls no `sin`: the results below depend on which
/// edges the decimator collapses, and a transcendental would make them depend on
/// the platform's libm as well.
fn grid(side: usize) -> Mesh {
    assert!(side > 1, "a grid of {side} has no quads");
    let mut positions = Vec::with_capacity(side * side);
    for row in 0..side {
        for column in 0..side {
            let (x, z) = (column as f32, row as f32);
            positions.push([x, crcbl::shaders::dunes::height(x, z), z]);
        }
    }

    let mut indices = Vec::with_capacity((side - 1) * (side - 1) * 6);
    for row in 0..side - 1 {
        for column in 0..side - 1 {
            let corner = (row * side + column) as u32;
            let below = corner + side as u32;
            indices.extend_from_slice(&[corner, below, corner + 1]);
            indices.extend_from_slice(&[corner + 1, below, below + 1]);
        }
    }
    (positions, indices)
}

/// One node of a fixture document, and the mesh it draws.
struct LodNode<'a> {
    /// The node's `name`, which is what the `name_LOD1` convention reads.
    name: &'a str,
    /// The mesh it draws, or `None` for a node that draws nothing.
    mesh: Option<&'a Mesh>,
    /// The body of its `MSFT_lod` extension, written verbatim so a malformed
    /// one can be a fixture too.
    lod_ids: Option<&'a str>,
}

/// Writes `<stem>.gltf` and the `<stem>.bin` it names, and returns the
/// document's path. Every node is in the default scene.
///
/// # Why this is here rather than shared with `crcbl-scene`
///
/// That crate has the same fixture — `gltf_fixture::lod_glb` — and it is
/// `#[cfg(test)] pub(crate)`, so no other crate's tests can see it. The
/// alternatives were checking a `.glb` into the repository, which is a blob
/// nobody reviewing a change could read (the objection `crcbl-scene`'s own
/// fixture module records), or making that module public surface for a test to
/// borrow. This writes glTF's *text* form and a little-endian float dump beside
/// it, so it duplicates no container logic at all: the part `lod_glb` exists for
/// — `.glb` chunk headers and their padding — is exactly the part not repeated
/// here.
fn write_gltf(directory: &Path, stem: &str, nodes: &[LodNode<'_>]) -> PathBuf {
    let mut bin: Vec<u8> = Vec::new();
    let (mut meshes, mut accessors, mut views, mut node_json) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());

    for node in nodes {
        let mesh = node.mesh.map(|(positions, indices)| {
            let position_view = views.len();
            views.push(format!(
                r#"{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#,
                bin.len(),
                positions.len() * 12
            ));
            for position in positions {
                for component in position {
                    bin.extend_from_slice(&component.to_le_bytes());
                }
            }
            views.push(format!(
                r#"{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#,
                bin.len(),
                indices.len() * 4
            ));
            for index in indices {
                bin.extend_from_slice(&index.to_le_bytes());
            }
            accessors.push(format!(
                r#"{{"bufferView":{position_view},"componentType":5126,"count":{},"type":"VEC3"}}"#,
                positions.len()
            ));
            accessors.push(format!(
                r#"{{"bufferView":{},"componentType":5125,"count":{},"type":"SCALAR"}}"#,
                position_view + 1,
                indices.len()
            ));
            meshes.push(format!(
                r#"{{"name":"{}","primitives":[{{"attributes":{{"POSITION":{position_view}}},"indices":{}}}]}}"#,
                node.name,
                position_view + 1
            ));
            meshes.len() - 1
        });

        let mut fields = vec![format!(r#""name":"{}""#, node.name)];
        if let Some(mesh) = mesh {
            fields.push(format!(r#""mesh":{mesh}"#));
        }
        if let Some(ids) = node.lod_ids {
            fields.push(format!(r#""extensions":{{"MSFT_lod":{ids}}}"#));
        }
        node_json.push(format!("{{{}}}", fields.join(",")));
    }

    let scene: Vec<String> = (0..nodes.len()).map(|node| node.to_string()).collect();
    let document = format!(
        r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[{}]}}],"nodes":[{}],
"meshes":[{}],"accessors":[{}],"bufferViews":[{}],
"buffers":[{{"byteLength":{},"uri":"{stem}.bin"}}]}}"#,
        scene.join(","),
        node_json.join(","),
        meshes.join(","),
        accessors.join(","),
        views.join(","),
        bin.len(),
    );

    let path = directory.join(format!("{stem}.gltf"));
    std::fs::write(&path, document).expect("the fixture document is written");
    std::fs::write(directory.join(format!("{stem}.bin")), bin).expect("the fixture buffer");
    path
}

/// A node drawing `mesh`, with no `MSFT_lod`.
fn node<'a>(name: &'a str, mesh: &'a Mesh) -> LodNode<'a> {
    LodNode {
        name,
        mesh: Some(mesh),
        lod_ids: None,
    }
}

/// The whole `--json` object of a `lod` run that has to succeed.
fn lod_json(directory: &Path, args: &[&str]) -> String {
    let mut argv = vec!["lod"];
    argv.extend_from_slice(args);
    argv.push("--json");
    let output = crcbl(directory, &argv);
    assert_eq!(
        code(&output),
        0,
        "{argv:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    stdout(&output)
}

/// A mesh with no hand-authored levels gets a generated chain, and the report
/// carries what the generator measured — not only that levels exist.
///
/// The triangle counts are asserted as a *halving* rather than as literals: the
/// figures belong to the simplifier and would pin this test to its output, but
/// that each level is coarser than the one below and roughly half of it is the
/// property the LOD plan (`docs/rendering.md`) states and the DAG builder
/// targets.
#[test]
fn lod_stats_reports_a_generated_chain_and_the_dag_behind_it() {
    let temporary = TempDir::new("lod-stats");
    let base = grid(24);
    let file = write_gltf(temporary.path(), "plain", &[node("car", &base)]);

    let json = lod_json(temporary.path(), &["stats", arg(&file)]);
    assert_eq!(json.lines().count(), 1, "exactly one line: {json}");
    assert!(json.starts_with(r#"{"ok":true,"command":"lod""#), "{json}");
    assert!(has_field(&json, "action", r#""stats""#), "{json}");
    assert!(
        has_field(&json, "path", &json_string(&file)),
        "the file a script picks up is in the object: {json}"
    );

    // LOD0 is the file's own geometry, and the whole mesh of it.
    assert!(
        json.contains(&format!(
            r#"{{"level":0,"origin":"hand","via":"base","node":0,"node_name":"car","mesh":0,"triangles":{}"#,
            base.1.len() / 3
        )),
        "LOD0 is the base mesh, verbatim: {json}"
    );
    // And every level below it is the generator's, at its own DAG depth.
    for level in 1..4 {
        assert!(
            json.contains(&format!(
                r#"{{"level":{level},"origin":"generated","dag_level":{level},"#
            )),
            "LOD{level} is a uniform cut at depth {level}: {json}"
        );
    }

    let triangles = numbers(&json, "triangles");
    // Chain levels first, then the DAG's own — the same mesh twice, so the
    // sequence restarts. Both halves have to shrink.
    let (chain, dag) = triangles.split_at(triangles.len() / 2);
    assert_eq!(chain, dag, "the chain and its DAG are the same four levels");
    assert!(chain.len() > 2, "a chain of {chain:?} proves nothing");
    for pair in chain.windows(2) {
        assert!(
            pair[1] < pair[0] && pair[1] * 3 > pair[0],
            "levels {chain:?} do not halve",
        );
    }

    // The error curve rises, which is the reason the report exists: a coarser
    // level costs more, and selection reads exactly this number. Split the same
    // way, for the same reason.
    let all = floats(&json, "error_max");
    let (errors, mirror) = all.split_at(all.len() / 2);
    assert_eq!(errors, mirror, "the chain and its DAG report one curve");
    assert_eq!(
        errors[0], 0.0,
        "the base mesh departs from itself by nothing"
    );
    for pair in errors.windows(2) {
        assert!(
            pair[1] > pair[0],
            "the error curve {errors:?} is not rising"
        );
    }

    // Nothing stalled on a mesh that halves cleanly — and the field is there to
    // say so rather than being absent when the answer is "no".
    assert!(has_field(&json, "stalled_levels", "0"), "{json}");
    assert!(has_field(&json, "stalled", "false"), "{json}");
    assert!(!json.contains(r#""stalled":true"#), "{json}");
}

/// The provenance half: a hand-authored level says which node it came out of and
/// what tied it there, and the generator is never run behind it.
#[test]
fn lod_stats_names_the_node_a_hand_authored_level_came_from() {
    let temporary = TempDir::new("lod-hand");
    let (base, coarse, coarser) = (grid(24), grid(12), grid(7));
    let file = write_gltf(
        temporary.path(),
        "hand",
        &[
            node("car", &base),
            node("car_LOD1", &coarse),
            node("car_LOD2", &coarser),
        ],
    );

    let json = lod_json(temporary.path(), &["stats", arg(&file)]);

    assert!(
        json.contains(
            r#"{"level":1,"origin":"hand","via":"name","node":1,"node_name":"car_LOD1","mesh":1"#
        ),
        "LOD1 is node 1's geometry, found by its name: {json}"
    );
    assert!(
        json.contains(
            r#"{"level":2,"origin":"hand","via":"name","node":2,"node_name":"car_LOD2","mesh":2"#
        ),
        "{json}"
    );
    assert!(
        !json.contains(r#""origin":"generated""#),
        "a complete hand-authored chain is never touched by the generator: {json}"
    );
    assert!(
        json.contains(r#""dags":[]"#),
        "and no DAG was built at all: {json}"
    );
    // A hand level below LOD0 was never clustered here, so there is no cluster
    // count and no error to report — and the report says nothing rather than
    // inventing one. LOD0's own clusters would be the only ones, and there is
    // no DAG to have clustered it either.
    assert!(
        !json.contains(r#""clusters""#) && !json.contains(r#""error_max""#),
        "an engine number appeared for geometry the engine never built: {json}"
    );

    // The three nodes are one chain, not three: nodes 1 and 2 are levels of
    // node 0 and are not reported again as bases of their own.
    assert_eq!(
        json.matches(r#"{"node":0,"#).count() + json.matches(r#"{"node":1,"#).count(),
        1,
        "the LOD nodes were reported as chains of their own: {json}"
    );

    // Naming one explicitly still resolves it, because nothing in either
    // convention points upwards.
    let alone = lod_json(temporary.path(), &["stats", arg(&file), "--node", "1"]);
    assert!(
        alone.contains(r#""node":1,"node_name":"car_LOD1""#),
        "{alone}"
    );
}

/// A level that did not halve is said to have not halved, in both renderings.
///
/// This is the finding the report exists to surface rather than to average away:
/// a group whose outer boundary is most of its edges keeps what it has, and the
/// level above it is barely coarser than the level below. It is a real shape —
/// `crates/crcbl-shaders/clusters/dunes.dag` does it at its top levels — and it
/// is invisible in a table of triangle counts nobody reads to the end.
///
/// **The fixture is chosen because it stalls.** A decimator good enough to halve
/// this mesh all the way up would fail the assertion below, and the fix then is
/// a fixture that still stalls, not a check that no longer looks.
#[test]
fn lod_stats_says_which_dag_levels_did_not_halve() {
    let temporary = TempDir::new("lod-stall");
    // Wide enough that the top of the DAG runs out of interior to simplify;
    // a fraction of a second even through the unoptimized binary. glam 0.33.8's
    // arithmetic lets a 56-wide grid halve at every level, so this is 64.
    let base = grid(64);
    let file = write_gltf(temporary.path(), "wide", &[node("car", &base)]);

    let json = lod_json(temporary.path(), &["stats", arg(&file)]);
    let kept = floats(&json, "kept");
    let stalled: Vec<bool> = field_values(&json, "stalled")
        .map(|value| value == "true")
        .collect();

    // Level 0 is below nothing and reports no share, so the flags outnumber the
    // shares by exactly the one level that has none.
    assert_eq!(
        stalled.len(),
        kept.len() + 1,
        "every level is flagged and every level but the first has a share: {json}"
    );
    for (level, &share) in kept.iter().enumerate() {
        assert_eq!(
            stalled[level + 1],
            share > 0.75,
            "level {} kept {share} and was flagged {}: {json}",
            level + 1,
            stalled[level + 1]
        );
    }
    let stalls = stalled.iter().filter(|&&flag| flag).count();
    assert!(stalls > 0, "the fixture stopped stalling: {json}");
    assert!(
        has_field(&json, "stalled_levels", &stalls.to_string()),
        "the summary counts what the levels reported: {json}"
    );

    // And a person reading the table sees it without counting anything.
    let human = stdout(&crcbl(temporary.path(), &["lod", "stats", arg(&file)]));
    assert_eq!(
        human.matches("STALLED").count(),
        stalls,
        "the table hides a stall the JSON reports:\n{human}"
    );
    assert!(
        human.contains(&format!("{stalls} stalled DAG level")),
        "and says so in one line at the top:\n{human}"
    );
}

/// The trap this command exists to avoid: a plausible table for a file that was
/// never read. A refused import is a refusal, and stdout carries no report.
#[test]
fn lod_stats_refuses_a_file_it_could_not_import() {
    let temporary = TempDir::new("lod-broken");
    let broken = temporary.path().join("broken.gltf");
    std::fs::write(&broken, b"this is not a glTF document").expect("the fixture");

    let output = crcbl(temporary.path(), &["lod", "stats", arg(&broken)]);
    assert_eq!(code(&output), 1);
    assert!(
        stdout(&output).is_empty(),
        "a refused import printed a report: {}",
        stdout(&output)
    );
    let message = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(message.contains("cannot import"), "{message}");
    assert!(
        message.contains("broken.gltf"),
        "it names the file: {message}"
    );

    // The same failure is machine-readable, and still carries no chain.
    let output = crcbl(temporary.path(), &["lod", "stats", arg(&broken), "--json"]);
    assert_eq!(code(&output), 1);
    let json = stdout(&output);
    assert!(json.starts_with(r#"{"ok":false,"command":"lod""#), "{json}");
    assert!(!json.contains(r#""chains""#), "{json}");

    // And a file that is not there at all is the same kind of answer.
    let output = crcbl(temporary.path(), &["lod", "stats", "absent.gltf"]);
    assert_eq!(code(&output), 1);
    assert!(stdout(&output).is_empty());
}

/// A level two nodes claim is refused by name, rather than ranked. The naming
/// convention and `MSFT_lod` are alternatives, not a precedence order.
#[test]
fn lod_stats_refuses_a_level_two_nodes_claim() {
    let temporary = TempDir::new("lod-conflict");
    let (base, coarse, other) = (grid(24), grid(12), grid(7));
    let file = write_gltf(
        temporary.path(),
        "conflict",
        &[
            LodNode {
                name: "car",
                mesh: Some(&base),
                lod_ids: Some(r#"{"ids":[2]}"#),
            },
            node("car_LOD1", &coarse),
            node("something_else", &other),
        ],
    );

    let output = crcbl(temporary.path(), &["lod", "stats", arg(&file)]);
    assert_eq!(code(&output), 1);
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
    let message = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(message.contains("LOD1"), "which level: {message}");
    assert!(
        message.contains("node 2") && message.contains("node 1"),
        "both claimants, by name: {message}"
    );
}

/// `gen` writes the cooked artifact, and it is the artifact the renderer's own
/// decoder reads — checked here by decoding it against the very positions the
/// fixture was built from, which is also what proves the levels survived the
/// trip through the importer.
#[test]
fn lod_gen_writes_a_dag_the_decoder_reads_back() {
    let temporary = TempDir::new("lod-gen");
    let base = grid(24);
    let file = write_gltf(temporary.path(), "plain", &[node("car", &base)]);
    let artifact = temporary.path().join("car.dag");

    let json = lod_json(temporary.path(), &["gen", arg(&file), "-o", arg(&artifact)]);
    assert!(has_field(&json, "action", r#""gen""#), "{json}");
    assert!(has_field(&json, "path", &json_string(&artifact)), "{json}");

    let bytes = std::fs::read(&artifact).expect("the artifact was written");
    assert!(
        has_field(&json, "bytes", &bytes.len().to_string()),
        "the reported size is the file's: {json}"
    );

    let dag = crcbl::shaders::cluster_dag::ClusterDag::from_bytes(&bytes, base.0.clone())
        .expect("the artifact decodes against the mesh it was cooked from");
    assert!(
        has_field(&json, "levels", &dag.levels.len().to_string()),
        "the reported level count is the artifact's: {json}"
    );
    assert!(dag.levels.len() > 2, "{} levels", dag.levels.len());
    assert_eq!(
        dag.levels[0].positions, base.0,
        "level 0 is the fixture's own vertices, through the importer unchanged"
    );

    // The per-level figures in the report are the artifact's, not a second
    // count: a report that measured something else would agree on the levels
    // and disagree here.
    for (depth, level) in dag.levels.iter().enumerate() {
        let triangles: u32 = level
            .clusters
            .clusters
            .iter()
            .map(|cluster| cluster.triangle_count)
            .sum();
        assert!(
            json.contains(&format!(
                r#"{{"level":{depth},"triangles":{triangles},"clusters":{},"groups":{}"#,
                level.clusters.clusters.len(),
                level.groups.len()
            )),
            "level {depth} of the artifact is not what was reported: {json}"
        );
    }
}

/// A chain the artist supplied whole has no DAG, and `gen` says so instead of
/// writing an artifact of the base mesh alone.
#[test]
fn lod_gen_refuses_a_fully_hand_authored_chain() {
    let temporary = TempDir::new("lod-gen-hand");
    let (base, coarse) = (grid(24), grid(12));
    let file = write_gltf(
        temporary.path(),
        "hand",
        &[node("car", &base), node("car_LOD1", &coarse)],
    );
    let artifact = temporary.path().join("car.dag");

    let output = crcbl(
        temporary.path(),
        &[
            "lod",
            "gen",
            arg(&file),
            "-o",
            arg(&artifact),
            "--node",
            "0",
        ],
    );
    assert_eq!(code(&output), 1);
    let message = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(message.contains("hand-authored"), "{message}");
    assert!(!artifact.exists(), "nothing should have been written");
}

/// The output is not touched when it exists and `--force` was not given — and
/// the check happens before the DAG is built, so a run that refuses cannot have
/// spent a bake first.
#[test]
fn lod_gen_leaves_an_existing_artifact_alone_without_force() {
    let temporary = TempDir::new("lod-gen-force");
    let base = grid(24);
    let file = write_gltf(temporary.path(), "plain", &[node("car", &base)]);
    let artifact = temporary.path().join("taken.dag");
    std::fs::write(&artifact, b"do not tread on me").expect("the file exists");

    let output = crcbl(
        temporary.path(),
        &["lod", "gen", arg(&file), "-o", arg(&artifact)],
    );
    assert_eq!(code(&output), 1);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("--force"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read(&artifact).expect("still there"),
        b"do not tread on me"
    );

    // And with `--force` it is replaced by a real artifact.
    let output = crcbl(
        temporary.path(),
        &["lod", "gen", arg(&file), "-o", arg(&artifact), "--force"],
    );
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        &std::fs::read(&artifact).expect("rewritten")[..8],
        b"CRCBLDAG"
    );
}

/// `preview` is in the LOD plan and is not implemented. It fails saying which
/// of the three is missing, rather than reading as a typo.
#[test]
fn lod_preview_is_refused_as_missing_and_not_as_unknown() {
    let temporary = TempDir::new("lod-preview");
    let output = crcbl(temporary.path(), &["lod", "preview", "any.gltf", "--json"]);
    assert_eq!(
        code(&output),
        1,
        "not implemented is a failed command, not a bad invocation"
    );
    let json = stdout(&output);
    assert!(json.starts_with(r#"{"ok":false,"command":"lod""#), "{json}");
    assert!(has_field(&json, "action", r#""preview""#), "{json}");
    assert!(json.contains("not implemented"), "{json}");
}

// ---------------------------------------------------------------------------
// `crcbl import`
// ---------------------------------------------------------------------------

/// The counts in the human report, `name:value` each, in the order they appear.
///
/// **The second line only.** The first names the file, and on Windows that path
/// starts `C:\`, which is a `name:value` pair to anything scanning the whole
/// report for colons — it read the drive letter as a count and the run failed
/// there and nowhere else.
///
/// Asserts it found the whole set: a probe that matched nothing would make
/// every comparison against it vacuously true.
fn human_counts(human: &str) -> Vec<(String, usize)> {
    let mut lines = human.lines();
    let named = lines.next().unwrap_or_default();
    assert!(named.starts_with("imported "), "{human}");
    let line = lines.next().unwrap_or_else(|| panic!("no counts: {human}"));
    assert_eq!(lines.next(), None, "two lines, not more: {human}");

    let counts: Vec<(String, usize)> = line
        .split_whitespace()
        .filter_map(|token| token.split_once(':'))
        .map(|(name, value)| {
            let count = value
                .parse()
                .unwrap_or_else(|_| panic!("`{name}` is not a count: {human}"));
            (name.to_owned(), count)
        })
        .collect();
    assert_eq!(counts.len(), 6, "six counts, not {counts:?}: {human}");
    counts
}

/// A real document with geometry in it: the counts are the file's own, and the
/// `--json` object carries exactly the numbers the human line does.
///
/// Two nodes draw a mesh each and a third draws nothing, so `nodes` and
/// `instances` differ — a report that read one field for the other would agree
/// with itself and disagree with this.
#[test]
fn import_reports_what_a_document_holds() {
    let temporary = TempDir::new("import");
    let base = grid(4);
    let file = write_gltf(
        temporary.path(),
        "parts",
        &[
            node("hull", &base),
            node("wing", &base),
            LodNode {
                name: "spare",
                mesh: None,
                lod_ids: None,
            },
        ],
    );

    let output = crcbl(temporary.path(), &["import", arg(&file)]);
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let human = stdout(&output);
    assert!(
        human.contains(&format!("imported {}", file.display())),
        "{human}"
    );
    assert_eq!(
        human_counts(&human),
        vec![
            ("meshes".to_owned(), 2),
            ("primitives".to_owned(), 2),
            ("materials".to_owned(), 0),
            ("images".to_owned(), 0),
            ("nodes".to_owned(), 3),
            ("instances".to_owned(), 2),
        ],
        "{human}"
    );

    let output = crcbl(temporary.path(), &["import", arg(&file), "--json"]);
    assert_eq!(code(&output), 0);
    let json = stdout(&output);
    assert_eq!(json.lines().count(), 1, "exactly one line: {json}");
    assert!(
        json.starts_with(r#"{"ok":true,"command":"import""#),
        "{json}"
    );
    assert!(has_field(&json, "path", &json_string(&file)), "{json}");
    for (name, value) in human_counts(&human) {
        assert!(
            has_field(&json, &name, &value.to_string()),
            "the JSON and the human line disagree about {name}: {json}"
        );
    }
}

/// What the importer skipped arrives as a warning on stderr, because `main`
/// installs the engine logger — the reporting half of `crcbl import` in the CLI
/// plan (`docs/tooling.md`). A skip is not a failure: the run exits 0 and the
/// image the file names is still counted.
///
/// Three different counts in one object, so the report cannot be reading one
/// field for another.
#[test]
fn import_warns_about_what_it_skipped_and_still_counts_it() {
    let temporary = TempDir::new("import-skip");
    let file = temporary.path().join("absent.gltf");
    std::fs::write(
        &file,
        r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
"nodes":[{"name":"spare"}],"materials":[{},{},{}],
"images":[{"name":"decal","uri":"decal.png"},{"name":"grime","uri":"grime.png"}]}"#,
    )
    .expect("the document is written");

    let output = crcbl(temporary.path(), &["import", arg(&file), "--json"]);
    assert_eq!(code(&output), 0, "a skip is not a failure");
    let json = stdout(&output);
    assert!(has_field(&json, "materials", "3"), "{json}");
    assert!(has_field(&json, "images", "2"), "{json}");
    assert!(has_field(&json, "nodes", "1"), "{json}");

    let stderr = String::from_utf8_lossy(&output.stderr);
    for image in ["decal", "grime"] {
        assert!(
            stderr.contains(image),
            "the importer's skip warning did not reach the terminal: {stderr}"
        );
    }
    assert!(stderr.contains("skipping image"), "{stderr}");
}

/// The same warnings reach `crcbl lod`, which drives the same importer.
///
/// The logger is installed by `main` rather than by a verb precisely so that
/// this holds for every verb that imports, not only the one someone remembered.
/// A refusal is the harder case and the one asserted here: this document has no
/// mesh, so `lod stats` exits 1 — and the two images it could not read are still
/// named, because the skip happened before the refusal and is what tells a user
/// their textures were never going to arrive either.
#[test]
fn lod_warns_about_what_the_importer_skipped() {
    let temporary = TempDir::new("lod-skip");
    let file = temporary.path().join("absent.gltf");
    std::fs::write(
        &file,
        r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
"nodes":[{"name":"spare"}],
"images":[{"name":"decal","uri":"decal.png"},{"name":"grime","uri":"grime.png"}]}"#,
    )
    .expect("the document is written");

    let output = crcbl(temporary.path(), &["lod", "stats", arg(&file)]);
    assert_eq!(code(&output), 1, "a document with no mesh has no LOD chain");

    let stderr = String::from_utf8_lossy(&output.stderr);
    for image in ["decal", "grime"] {
        assert!(
            stderr.contains(image),
            "the importer's skip warning did not reach the terminal: {stderr}"
        );
    }
    assert!(stderr.contains("skipping image"), "{stderr}");
}

/// A file that is not glTF is a failed command — exit 1, naming the file — and
/// not a bad invocation.
#[test]
fn import_refuses_a_file_that_is_not_gltf() {
    let temporary = TempDir::new("import-broken");
    let file = temporary.path().join("notes.gltf");
    std::fs::write(&file, "this is not a glTF document").expect("the file is written");

    let output = crcbl(temporary.path(), &["import", arg(&file), "--json"]);
    assert_eq!(code(&output), 1, "a bad document is a failed command");
    let json = stdout(&output);
    assert!(
        json.starts_with(r#"{"ok":false,"command":"import""#),
        "{json}"
    );
    assert!(json.contains("notes.gltf"), "{json}");

    // And a file that is not there at all fails the same way.
    let output = crcbl(temporary.path(), &["import", "nowhere.gltf"]);
    assert_eq!(code(&output), 1);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("nowhere.gltf"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
