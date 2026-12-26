//! `crcbl bench` end to end: scenarios, distributions and their counters.

use super::*;

/// `crcbl bench` end to end: the distribution, the environment block the plan
/// makes mandatory, and the pool counters that describe the timed calls alone.
///
/// `--workers 0` so the assertion about *which* thread ran the chunks is exact
/// on every runner, single-core CI included; the parallel arm is covered by the
/// subcommand's own tests, where a worker count can be demanded.
#[test]
fn bench_reports_a_distribution_an_environment_and_the_pools_counters() {
    let temporary = TempDir::new("bench");
    // Twenty iterations is exactly the count at which a nearest-rank p95 stops
    // being the maximum, so this is the invocation where all three percentiles
    // must appear. 512 items in chunks of 16 is 32 chunks a call.
    let output = crcbl(
        temporary.path(),
        &[
            "bench",
            "--scenario",
            "jobs",
            "--workers",
            "0",
            "--items",
            "512",
            "--chunk",
            "16",
            "--iterations",
            "20",
            "--warmup",
            "2",
            "--json",
        ],
    );
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json = stdout(&output);
    assert_eq!(json.lines().count(), 1, "exactly one line: {json}");
    assert!(
        json.starts_with(r#"{"ok":true,"command":"bench","scenario":"jobs""#),
        "{json}"
    );

    // The environment block: a number without the machine it came from is not
    // comparable to another number.
    assert!(json.contains(r#""environment":{"arch":"#), "{json}");
    for key in ["os", "family", "profile", "parallelism", "workers"] {
        assert!(json.contains(&format!(r#""{key}":"#)), "no {key} in {json}");
    }
    assert!(has_field(&json, "workers", "0"), "{json}");

    // p50 ≤ p95 ≤ p99 ≤ max, and no mean anywhere near them.
    let percentiles: Vec<usize> = ["p50", "p95", "p99", "max"]
        .iter()
        .map(|key| numbers(&json, key)[0])
        .collect();
    assert!(
        percentiles.windows(2).all(|pair| pair[0] <= pair[1]),
        "out of order: {percentiles:?} in {json}"
    );
    assert!(!json.contains("mean"), "{json}");

    // The warm-up ran and was excluded: two calls of 32 chunks warmed up, and
    // the counters that survived the reset cover the twenty timed calls only.
    assert_eq!(numbers(&json, "warmup_chunks"), vec![2 * 32]);
    assert_eq!(numbers(&json, "chunks_run_by_driver"), vec![20 * 32]);
    assert_eq!(numbers(&json, "chunks_run_by_workers"), vec![0]);
}

/// Human output is the default and `--json` is the opt-in, which is the CLI's
/// global rule rather than this subcommand's own — see `bench`'s module docs for
/// why it wins over the plan's "JSON by default".
#[test]
fn bench_prints_a_human_summary_unless_json_is_asked_for() {
    let temporary = TempDir::new("bench-human");
    let output = crcbl(
        temporary.path(),
        &[
            "bench",
            "--scenario",
            "jobs",
            "--workers",
            "0",
            "--items",
            "128",
            "--chunk",
            "16",
            "--iterations",
            "3",
            "--warmup",
            "1",
        ],
    );
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let human = stdout(&output);
    assert!(!human.starts_with('{'), "that is JSON: {human}");
    assert!(human.contains("environment:"), "{human}");
    assert!(human.contains("warm-up:"), "{human}");
    // Three iterations is far below the count a p95 needs, so the run reports
    // its maximum and says so rather than printing one number three times.
    assert!(human.contains("no percentile"), "{human}");
}

/// `crcbl bench --scenario phys` end to end: three distributions, the answer
/// size that explains the third of them, and the tree they all ran against.
///
/// The counts are the point of every assertion here. Nothing below asserts a
/// duration: what is pinned is that each phase produced a full percentile set,
/// that the query phase answered exactly as many results in the timed passes as
/// in the warm-up passes it excluded, and that the tree held the whole crowd.
#[test]
fn bench_phys_reports_three_distributions_and_the_answers_beside_them() {
    let temporary = TempDir::new("bench-phys");
    // Twenty iterations is exactly the count at which a nearest-rank p95 stops
    // being the maximum, so this is the invocation where all three percentiles
    // must appear — for each of the three phases.
    let bodies = 300;
    let iterations = 20;
    let warmup = 2;
    let output = crcbl(
        temporary.path(),
        &[
            "bench",
            "--scenario",
            "phys",
            "--bodies",
            &bodies.to_string(),
            "--extent",
            "16",
            "--iterations",
            &iterations.to_string(),
            "--warmup",
            &warmup.to_string(),
            "--json",
        ],
    );
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json = stdout(&output);
    assert_eq!(json.lines().count(), 1, "exactly one line: {json}");
    assert!(
        json.starts_with(r#"{"ok":true,"command":"bench","scenario":"phys""#),
        "{json}"
    );

    // The environment block: a number without the machine it came from is not
    // comparable to another number. No worker count, because this scenario runs
    // on the calling thread and a field describing a pool it never built would
    // be reporting something that was never measured.
    assert!(json.contains(r#""environment":{"arch":"#), "{json}");
    for key in ["os", "family", "profile"] {
        assert!(json.contains(&format!(r#""{key}":"#)), "no {key} in {json}");
    }
    assert!(!json.contains(r#""workers""#), "{json}");

    // Three phases, in build/refit/query order, each a full distribution.
    assert!(
        json.contains(r#""timing":{"build":{"#),
        "the phases are not in order: {json}"
    );
    for key in ["p50", "p95", "p99", "max"] {
        assert_eq!(
            numbers(&json, key).len(),
            3,
            "{key} should appear once per phase: {json}"
        );
    }
    for phase in ["build", "refit", "query"] {
        assert!(json.contains(&format!(r#""{phase}":{{"#)), "{json}");
    }
    // p50 <= p95 <= p99 <= max, within each phase, and no mean beside them.
    for phase in 0..3 {
        let ladder: Vec<usize> = ["p50", "p95", "p99", "max"]
            .iter()
            .map(|key| numbers(&json, key)[phase])
            .collect();
        assert!(
            ladder.windows(2).all(|pair| pair[0] <= pair[1]),
            "phase {phase} is out of order: {ladder:?} in {json}"
        );
    }
    assert!(!json.contains("mean"), "{json}");

    // The answer size, which is what makes the query timing readable. One query
    // per body, and more results than queries — a crowd where every query found
    // only itself would be a fixture with no neighbourhood in it.
    assert_eq!(numbers(&json, "queries"), vec![bodies]);
    let results = numbers(&json, "results")[0];
    assert!(results > bodies, "{results} results over {bodies} queries");
    assert!(floats(&json, "results_per_query")[0] > 1.0, "{json}");

    // The tree held the whole crowd, so the queries answered for the crowd that
    // was placed rather than for part of it.
    assert_eq!(numbers(&json, "elements"), vec![bodies]);

    // The warm-up ran and was excluded: every pass answers the same results, so
    // both totals are that number times the passes each half ran.
    assert_eq!(numbers(&json, "warmup_results"), vec![warmup * results]);
    assert_eq!(numbers(&json, "timed_results"), vec![iterations * results]);

    // A full 64-bit fold, carried as a *string* so a consumer reading JSON
    // numbers as doubles cannot round the low bits off the one field whose whole
    // job is to compare exactly.
    let checksum = field_values(&json, "checksum").next().expect("a checksum");
    assert!(
        checksum.starts_with('"') && checksum.ends_with('"'),
        "the checksum is a JSON number and will be rounded: {checksum}"
    );
    assert!(
        checksum.trim_matches('"').parse::<u64>().is_ok(),
        "{checksum}"
    );
}

/// `crcbl bench --scenario ecs` end to end: one per-tick distribution, the
/// schedule's shape beside it, and the world's hash as the checksum.
///
/// Nothing below asserts a duration: what is pinned is that a full percentile
/// set came out, that the schedule had the conflicts its declarations make,
/// and that the checksum is the hex string `crcbl sim` prints a hash as.
#[test]
fn bench_ecs_reports_a_per_tick_distribution_and_the_schedule_beside_it() {
    let temporary = TempDir::new("bench-ecs");
    let output = crcbl(
        temporary.path(),
        &[
            "bench",
            "--scenario",
            "ecs",
            "--entities",
            "200",
            "--iterations",
            "20",
            "--warmup",
            "2",
            "--json",
        ],
    );
    assert_eq!(
        code(&output),
        0,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json = stdout(&output);
    assert_eq!(json.lines().count(), 1, "exactly one line: {json}");
    assert!(
        json.starts_with(r#"{"ok":true,"command":"bench","scenario":"ecs""#),
        "{json}"
    );
    assert!(json.contains(r#""environment":{"arch":"#), "{json}");
    assert_eq!(numbers(&json, "entities"), vec![200]);
    assert_eq!(numbers(&json, "systems"), vec![8]);
    assert_eq!(numbers(&json, "conflicts"), vec![5]);

    let ladder: Vec<usize> = ["p50", "p95", "p99", "max"]
        .iter()
        .map(|key| numbers(&json, key)[0])
        .collect();
    assert!(
        ladder.windows(2).all(|pair| pair[0] <= pair[1]),
        "out of order: {ladder:?} in {json}"
    );
    assert!(!json.contains("mean"), "{json}");

    let checksum = field_values(&json, "checksum").next().expect("a checksum");
    let hex = checksum.trim_matches('"');
    assert!(
        checksum.starts_with('"') && hex.len() == 16 && u64::from_str_radix(hex, 16).is_ok(),
        "the checksum is not a sixteen-digit hex string: {checksum}"
    );
}

/// `crcbl bench --scenario ecs --workers N` ticks the schedule on a pool and
/// prints the checksum the serial run prints, with the workers it got.
#[test]
fn bench_ecs_on_a_pool_prints_the_serial_checksum() {
    let temporary = TempDir::new("bench-ecs-workers");
    let run = |extra: &[&str]| {
        let mut args = vec![
            "bench",
            "--scenario",
            "ecs",
            "--entities",
            "100",
            "--iterations",
            "20",
            "--json",
        ];
        args.extend_from_slice(extra);
        let output = crcbl(temporary.path(), &args);
        assert_eq!(code(&output), 0, "{extra:?}");
        stdout(&output)
    };
    let serial = run(&[]);
    let pooled = run(&["--workers", "3"]);
    let checksum = |json: &str| field_values(json, "checksum").next().map(str::to_owned);
    assert_eq!(checksum(&pooled), checksum(&serial));
    assert_eq!(numbers(&pooled, "workers"), vec![3]);
    assert!(serial.contains(r#""workers":null"#), "{serial}");
}

/// **The same crowd in a smaller arena answers more per query**, which is the
/// fact a scale number is meaningless without.
///
/// Two runs at one body count, and the assertions are on the *answers*: a
/// timing assertion is not a test, and the reason this scenario reports its
/// answer size is precisely so the two query numbers can be read against
/// something that is not the body count.
#[test]
fn bench_phys_answers_more_per_query_in_a_denser_arena() {
    let temporary = TempDir::new("bench-phys-density");
    let bodies = "300";
    let run = |extent: &str| {
        let output = crcbl(
            temporary.path(),
            &[
                "bench",
                "--scenario",
                "phys",
                "--bodies",
                bodies,
                "--extent",
                extent,
                "--iterations",
                "3",
                "--warmup",
                "1",
                "--json",
            ],
        );
        assert_eq!(
            code(&output),
            0,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        stdout(&output)
    };

    let dense = run("12");
    let sparse = run("96");
    let neighbours = |json: &str| floats(json, "results_per_query")[0];
    assert!(
        neighbours(&dense) > neighbours(&sparse),
        "{} per query at extent 12 is not more than {} at extent 96",
        neighbours(&dense),
        neighbours(&sparse)
    );
    // Both are real passes: every body answers its own query at any density.
    assert!(neighbours(&sparse) >= 1.0, "{sparse}");
    // The same crowd either way — the extent moves where the bodies are, never
    // how many there are.
    assert_eq!(numbers(&dense, "elements"), numbers(&sparse, "elements"));

    // And two densities that folded one checksum would not be two densities.
    let checksum = |json: &str| {
        field_values(json, "checksum")
            .next()
            .expect("a checksum")
            .to_string()
    };
    assert_ne!(checksum(&dense), checksum(&sparse));
}

/// **`--ticks` ages the crowd, and the tree it is queried through keeps the
/// shape the build gave it** — `docs/simulation.md`'s finding, end to
/// end.
///
/// Two runs of one invocation apart from the tick count. What the flag changes
/// is the crowd: the aged run folds a different checksum and reports one refit
/// per body *per tick*, which is a count no run that parsed the flag and then
/// ignored it can reach. What it does not change is the tree: `nodes` and
/// `depth` are identical, because a refit rewrites boxes and never topology,
/// and `rebuilds` stays at the build phase's one — the crowd walked away and
/// nothing re-fitted it to where it went.
///
/// Nothing here asserts a duration. Whether the looser tree is *slower* is what
/// a sweep answers, and a timing assertion is not a test.
#[test]
fn bench_phys_ticks_age_the_crowd_without_reshaping_the_tree() {
    let temporary = TempDir::new("bench-phys-ticks");
    let bodies = 300;
    let run = |ticks: &str| {
        let output = crcbl(
            temporary.path(),
            &[
                "bench",
                "--scenario",
                "phys",
                "--bodies",
                &bodies.to_string(),
                "--extent",
                "16",
                "--ticks",
                ticks,
                "--iterations",
                "3",
                "--warmup",
                "1",
                "--json",
            ],
        );
        assert_eq!(
            code(&output),
            0,
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        stdout(&output)
    };

    let ticks = 64;
    let fresh = run("1");
    let aged = run(&ticks.to_string());

    // The run says what it was asked for, so a reader of the JSON alone can
    // tell the two apart.
    assert_eq!(numbers(&fresh, "ticks"), vec![1]);
    assert_eq!(numbers(&aged, "ticks"), vec![ticks]);

    // Every tick refits every body: the observable that says the ageing steps
    // ran rather than being parsed and dropped.
    assert_eq!(numbers(&fresh, "refits"), vec![bodies]);
    assert_eq!(numbers(&aged, "refits"), vec![bodies * ticks]);

    // And the crowd really is somewhere else, which the checksum is the only
    // field that can say.
    let checksum = |json: &str| {
        field_values(json, "checksum")
            .next()
            .expect("a checksum")
            .to_string()
    };
    assert_ne!(checksum(&fresh), checksum(&aged));

    // The tree kept the shape `Bvh::build` gave it for where the crowd
    // started: same nodes, same depth, and no second build.
    for key in ["elements", "nodes", "depth"] {
        assert_eq!(
            numbers(&fresh, key),
            numbers(&aged, key),
            "{key} moved, so something re-picked a leaf's place"
        );
    }
    assert_eq!(numbers(&aged, "rebuilds"), vec![1]);
    assert_eq!(numbers(&aged, "updates_without_refit"), vec![0]);
}

/// An unknown scenario is a bad invocation, and it names the ones that exist —
/// exit 2 with nothing on stdout, like every other malformed invocation.
#[test]
fn bench_refuses_an_unknown_scenario_by_name() {
    let temporary = TempDir::new("bench-scenario");
    let output = crcbl(temporary.path(), &["bench", "--scenario", "frobnicate"]);
    assert_eq!(code(&output), 2);
    assert!(output.stdout.is_empty(), "{}", stdout(&output));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("frobnicate"), "{stderr}");
    for scenario in ["jobs", "phys"] {
        assert!(stderr.contains(scenario), "{stderr}");
    }
}
