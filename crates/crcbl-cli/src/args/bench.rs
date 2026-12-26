//! `crcbl bench`: its help text, scenarios, defaults, arguments and parser.

use super::*;

/// `crcbl bench --help`.
pub const BENCH_USAGE: &str = "\
crcbl bench — run a fixed benchmark scenario and report its distribution

USAGE:
    crcbl bench --scenario <NAME> [OPTIONS]

One scenario per invocation, run headless, with the warm-up excluded from the
statistics and the environment printed beside them — a number without the
machine it came from is not comparable to another number.

SCENARIOS:
    jobs    `crcbl_jobs::Pool::par_for` over a fixed synthetic workload, timed
            per call. `--workers 0` is the serial baseline the parallel numbers
            only mean something against.
    phys    `crcbl_phys`'s broadphase at scale, on one thread: building a tree
            over N spheres, refitting it after every one of them moves a tick's
            worth, and then N sphere overlaps, one per body. The three phases
            are timed and reported separately. `--ticks` repeats the movement
            so the queries run against a tree the crowd has walked away from.
    ecs     One `crcbl_ecs` schedule ticked over a fixed world, timed per tick:
            systems over N entities each, some touching nothing shared, some
            reading a shared resource and some writing one, so the conflict
            graph has independent systems between ordered writers.

OPTIONS (every scenario):
        --scenario <NAME>    Which scenario to run. Required.
        --iterations <N>     Timed iterations — a `par_for` call for `jobs`, one
                             build, refit and query pass for `phys`, one tick
                             for `ecs`.
                             Default: 200. Below 20 the run reports its maximum
                             and no percentile.
        --warmup <N>         Untimed iterations first, excluded from the
                             statistics. Default: 20.
        --json               Emit one JSON object instead of human output.
    -h, --help               Print this text.

OPTIONS (jobs):
        --workers <N>        Pool worker threads. Default: one fewer than the
                             machine's parallelism, which is what `Pool::new`
                             asks for. 0 runs every chunk on the calling thread.
        --items <N>          Items in the workload. Default: 10000.
        --chunk <N>          Items per `par_for` chunk, and the thing worth
                             sweeping. Default: 64.

OPTIONS (phys):
        --bodies <N>         Sphere colliders in the world, and therefore also
                             the number of overlap queries a pass runs.
                             Default: 2000.
        --extent <UNITS>     Side of the square arena they are placed in, in
                             whole world units. Default: 48. This is the density
                             control: the same body count in a smaller arena is
                             a denser crowd, more neighbours per query, and a
                             slower query phase — the run reports the neighbours
                             it actually found, so the two numbers can be read
                             together.
        --ticks <N>          Drift-and-refit steps run before the query phase,
                             each one tick's worth of movement. Default: 1. This
                             is the ageing control: a refit never re-picks a
                             leaf's place, so a crowd that has walked for N
                             ticks is queried through a tree still fitted to
                             where it started. The refit line times the last
                             step alone, so it is one tick's cost at every N;
                             the crowd also spreads as it walks, so read the
                             query line against the neighbour count beside it.

OPTIONS (ecs):
        --entities <N>       Rows every system owns and steps each tick.
                             Default: 10000.
        --workers <N>        Tick each stage of the schedule on a pool of N
                             worker threads and the calling one. Not given, the
                             schedule has no pool and ticks every system in
                             order on the calling thread: the serial baseline.
                             0 is a pool with no workers, which costs the stage
                             loop and nothing else.

A flag that belongs to one scenario is refused on the others rather than
ignored.";

/// Which fixed workload `crcbl bench` runs.
///
/// Topic 40 requires scenarios to be "named and fixed", so
/// this is an enum and not a free-form string: a name that answers to nothing is
/// refused at parse time, with the names that do listed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BenchScenario {
    /// `crcbl_jobs::Pool::par_for` over a synthetic integer workload.
    ///
    /// The first one because the job system is the first thing that needs
    /// proving — the plan's own note against this delivery row.
    #[default]
    Jobs,
    /// `crcbl_phys`'s broadphase — build, refit and overlap — on one thread.
    ///
    /// The second one because adopting that broadphase onto `crcbl-jobs` was
    /// proposed before anything had timed it
    /// (`docs/backlog/phys-world-plan-gaps.md`). See `crate::bench::phys` for
    /// what the fixture is and why density is a parameter of it rather than a
    /// detail.
    Phys,
    /// One `crcbl_ecs` schedule of systems with mixed access declarations,
    /// ticked over a fixed world.
    ///
    /// The third one because an ECS bench was decided ahead of any parallel
    /// schedule (`docs/simulation.md`): a tick of a realistic schedule is
    /// the number such a runner has to improve on. See `crate::bench::ecs`.
    Ecs,
}

impl BenchScenario {
    /// The `--scenario` name, and the name this run is reported under.
    ///
    /// Exhaustive on purpose — no wildcard arm — so adding a variant is a
    /// compile error here rather than a scenario the CLI silently cannot run.
    /// The same arrangement as [`scene_name`], and for the same reason.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Jobs => "jobs",
            Self::Phys => "phys",
            Self::Ecs => "ecs",
        }
    }
}

/// Every scenario, for the name lookup and the rejection message.
pub const SCENARIOS: &[BenchScenario] =
    &[BenchScenario::Jobs, BenchScenario::Phys, BenchScenario::Ecs];

/// Which scenarios each of `bench`'s per-scenario flags belongs to.
///
/// A table rather than a `match` in the parser so the refusal message can name
/// the owners, and so the two halves of the help text have one list behind
/// them. `--iterations`, `--warmup` and `--json` are absent because every
/// scenario reads them.
pub const SCENARIO_FLAGS: &[(&str, &[BenchScenario])] = &[
    ("--workers", &[BenchScenario::Jobs, BenchScenario::Ecs]),
    ("--items", &[BenchScenario::Jobs]),
    ("--chunk", &[BenchScenario::Jobs]),
    ("--bodies", &[BenchScenario::Phys]),
    ("--extent", &[BenchScenario::Phys]),
    ("--ticks", &[BenchScenario::Phys]),
    ("--entities", &[BenchScenario::Ecs]),
];

/// The scenarios in `owners`, by name, as a refusal names them.
fn owner_names(owners: &[BenchScenario]) -> String {
    owners
        .iter()
        .map(|&owner| format!("`{}`", owner.name()))
        .collect::<Vec<_>>()
        .join(" or ")
}

/// The scenario `name` selects, or `None` if no scenario answers to it.
fn scenario_from_name(name: &str) -> Option<BenchScenario> {
    SCENARIOS
        .iter()
        .copied()
        .find(|&scenario| scenario.name() == name)
}

/// Every name `--scenario` takes, for the rejection message.
///
/// Built from [`SCENARIOS`], so the list a user is shown after a typo cannot
/// name a scenario the parser does not accept.
fn scenario_names() -> String {
    SCENARIOS
        .iter()
        .map(|&scenario| scenario.name())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Items the workload holds when `--items` is not given.
///
/// The crowd size horde's plan set as its exit criterion,
/// because the pass this benchmark stands in for is horde's steering.
pub(super) const DEFAULT_BENCH_ITEMS: usize = 10_000;

/// Items per chunk when `--chunk` is not given.
///
/// horde's `STEER_CHUNK`, which `docs/backlog/jobs-unbuilt-topology.md` records
/// as chosen by argument rather than measurement — so it is the default a sweep
/// starts from, not a value this file is claiming is right.
pub(super) const DEFAULT_BENCH_CHUNK: usize = 64;

/// Timed calls when `--iterations` is not given.
///
/// Comfortably above [`crcbl::core::stats::MIN_PERCENTILE_SAMPLES`], so the
/// default invocation reports percentiles rather than explaining why it cannot.
pub(super) const DEFAULT_BENCH_ITERATIONS: usize = 200;

/// Untimed calls when `--warmup` is not given.
pub(super) const DEFAULT_BENCH_WARMUP: usize = 20;

/// Sphere colliders the `phys` scenario builds a tree over when `--bodies` is
/// not given.
///
/// Not [`DEFAULT_BENCH_ITEMS`]'s ten thousand, and the difference is the point:
/// one `phys` iteration is `bodies` inserts, `bodies` moves and `bodies` overlap
/// queries, and the run's answer guard is an `O(bodies²)` scan on top. Two
/// thousand is the largest round number whose default invocation still finishes
/// in a couple of seconds in a checked build — sweep upwards from it on an
/// optimised one.
pub const DEFAULT_BENCH_BODIES: usize = 2_000;

/// Side of the square arena, in whole world units, when `--extent` is not given.
///
/// Chosen so the default invocation reports a handful of neighbours per query —
/// the sparse end of what `apps/horde` sees, and the density its steering pass
/// was written against. A body count without a density is not a number anybody
/// can use, so this has a default only so that `--bodies` alone means
/// something; a run that cares sets both.
pub const DEFAULT_BENCH_EXTENT: usize = 48;

/// Drift-and-refit steps the `phys` scenario runs before its query phase when
/// `--ticks` is not given.
///
/// One, because that is the run the scenario reported before the flag existed
/// and a default that moved would silently reprice every number already
/// recorded against it. It is the *uninteresting* value: the tree a one-tick
/// run queries is as tight as the build left it, and
/// `docs/simulation.md`'s question — what a refit-only tree costs once
/// its elements have travelled — only has an answer above it.
pub const DEFAULT_BENCH_TICKS: usize = 1;

/// Rows each of the `ecs` scenario's systems owns when `--entities` is not
/// given.
///
/// [`DEFAULT_BENCH_ITEMS`]' crowd, the size `apps/horde`'s plan set as its exit
/// criterion, so the default run is a schedule over a world of the size the
/// engine is asked to carry.
pub const DEFAULT_BENCH_ENTITIES: usize = 10_000;

/// `crcbl bench`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BenchArgs {
    /// Which workload to run.
    pub scenario: BenchScenario,
    /// Pool workers. `None` is the count `Pool::new` would pick for `jobs`, and
    /// no pool at all for `ecs`.
    ///
    /// `Some(0)` is legal and is the serial baseline: every chunk runs on the
    /// calling thread.
    pub workers: Option<usize>,
    /// Items in the workload. Never zero; the parser refuses it.
    pub items: usize,
    /// Items per `par_for` chunk. Never zero, for the same reason.
    pub chunk: usize,
    /// Colliders the `phys` scenario builds, moves and queries. Never zero.
    pub bodies: usize,
    /// Side of the square arena those colliders are placed in, in whole world
    /// units. Never zero: an arena of no extent stacks the whole crowd on one
    /// point, which the parser refuses.
    pub extent: usize,
    /// Drift-and-refit steps the `phys` scenario ages its crowd through before
    /// querying it. Never zero, which would leave the refit phase timing a
    /// crowd that had not moved.
    pub ticks: usize,
    /// Rows each of the `ecs` scenario's systems owns. Never zero: a system
    /// over no rows has nothing to step, and its mean is undefined.
    pub entities: usize,
    /// Timed calls. Never zero, for the same reason.
    pub iterations: usize,
    /// Untimed calls first, excluded from everything reported.
    pub warmup: usize,
    /// Machine-readable output.
    pub json: bool,
}

pub(super) fn parse_bench(mut args: impl Iterator<Item = OsString>) -> Invocation {
    let mut parsed = BenchArgs {
        scenario: BenchScenario::default(),
        workers: None,
        items: DEFAULT_BENCH_ITEMS,
        chunk: DEFAULT_BENCH_CHUNK,
        bodies: DEFAULT_BENCH_BODIES,
        extent: DEFAULT_BENCH_EXTENT,
        ticks: DEFAULT_BENCH_TICKS,
        entities: DEFAULT_BENCH_ENTITIES,
        iterations: DEFAULT_BENCH_ITERATIONS,
        warmup: DEFAULT_BENCH_WARMUP,
        json: false,
    };
    // Separate from `parsed.scenario`'s default so that *omitting* `--scenario`
    // is refused rather than silently running whichever one happens to be first
    // in `SCENARIOS`. A benchmark that ran something other than what was asked
    // for would be the one output nobody could interpret.
    let mut scenario = None;
    // Which of the per-scenario flags were *given*, so that one belonging to the
    // other scenario is refused rather than ignored — `parse_lod`'s rule, for
    // its reason: a flag that silently does nothing teaches that it works, and
    // here it would teach that a density was applied when it was not.
    let mut given: Vec<&str> = Vec::new();

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Invocation::Help(BENCH_USAGE),
            Some("--json") => parsed.json = true,
            Some("--scenario") => {
                let Some(value) = args.next() else {
                    return bad("--scenario needs a value");
                };
                match value.to_str().and_then(scenario_from_name) {
                    Some(found) => scenario = Some(found),
                    None => {
                        return Invocation::BadUsage(format!(
                            "unknown scenario `{}` (known: {})",
                            value.to_string_lossy(),
                            scenario_names()
                        ));
                    }
                }
            }
            Some("--workers") => match count(&mut args, "--workers") {
                Ok(value) => {
                    parsed.workers = Some(value);
                    given.push("--workers");
                }
                Err(message) => return Invocation::BadUsage(message),
            },
            Some("--items") => match count(&mut args, "--items") {
                Ok(value) => {
                    parsed.items = value;
                    given.push("--items");
                }
                Err(message) => return Invocation::BadUsage(message),
            },
            Some("--chunk") => match count(&mut args, "--chunk") {
                Ok(value) => {
                    parsed.chunk = value;
                    given.push("--chunk");
                }
                Err(message) => return Invocation::BadUsage(message),
            },
            Some("--bodies") => match count(&mut args, "--bodies") {
                Ok(value) => {
                    parsed.bodies = value;
                    given.push("--bodies");
                }
                Err(message) => return Invocation::BadUsage(message),
            },
            Some("--extent") => match count(&mut args, "--extent") {
                Ok(value) => {
                    parsed.extent = value;
                    given.push("--extent");
                }
                Err(message) => return Invocation::BadUsage(message),
            },
            Some("--ticks") => match count(&mut args, "--ticks") {
                Ok(value) => {
                    parsed.ticks = value;
                    given.push("--ticks");
                }
                Err(message) => return Invocation::BadUsage(message),
            },
            Some("--entities") => match count(&mut args, "--entities") {
                Ok(value) => {
                    parsed.entities = value;
                    given.push("--entities");
                }
                Err(message) => return Invocation::BadUsage(message),
            },
            Some("--iterations") => match count(&mut args, "--iterations") {
                Ok(value) => parsed.iterations = value,
                Err(message) => return Invocation::BadUsage(message),
            },
            Some("--warmup") => match count(&mut args, "--warmup") {
                Ok(value) => parsed.warmup = value,
                Err(message) => return Invocation::BadUsage(message),
            },
            Some(other) => {
                return Invocation::BadUsage(format!("`bench` has no argument `{other}`"));
            }
            None => {
                return Invocation::BadUsage(format!(
                    "`bench` has no argument `{}`",
                    arg.to_string_lossy()
                ));
            }
        }
    }

    match check_bench_args(parsed, scenario, &given) {
        Ok(parsed) => Invocation::Command(Command::Bench(parsed)),
        Err(message) => Invocation::BadUsage(message),
    }
}

/// Checks `parsed` against the flags `given` once the loop has read them all:
/// a scenario is required, a flag of another scenario is refused, and a count
/// that cannot be zero is refused.
fn check_bench_args(
    mut parsed: BenchArgs,
    scenario: Option<BenchScenario>,
    given: &[&str],
) -> Result<BenchArgs, String> {
    let Some(scenario) = scenario else {
        return Err(format!(
            "`bench` needs a --scenario (known: {})",
            scenario_names()
        ));
    };
    parsed.scenario = scenario;

    // A flag that belongs to the scenario that was *not* asked for, refused by
    // name and pointed at the one that reads it. Driven from `SCENARIO_FLAGS`
    // rather than from `given`, so a flag the table forgot is a flag no arm
    // above can have pushed.
    for &(flag, owners) in SCENARIO_FLAGS {
        if !owners.contains(&scenario) && given.contains(&flag) {
            return Err(format!(
                "`{flag}` is a {} option and this run is `--scenario {}`",
                owner_names(owners),
                scenario.name()
            ));
        }
    }

    // The counts a zero makes meaningless, refused here rather than producing a
    // run whose every sample is the cost of doing nothing. Zero workers and zero
    // warm-up are both real answers and are not in this list. A zero on a flag
    // the chosen scenario does not read was already refused above, so every
    // entry here is reachable only for the scenario that owns it.
    for (value, flag, why) in [
        (
            parsed.items,
            "--items",
            "there would be nothing to run over",
        ),
        (
            parsed.iterations,
            "--iterations",
            "there would be nothing to time",
        ),
        (
            parsed.chunk,
            "--chunk",
            "`par_for` reads a chunk of zero as one, so ask for the length you mean",
        ),
        (
            parsed.bodies,
            "--bodies",
            "an empty world has no tree to build and nothing to query",
        ),
        (
            parsed.extent,
            "--extent",
            "an arena of no extent stacks the whole crowd on one point, so every query \
             answers with every body",
        ),
        (
            parsed.ticks,
            "--ticks",
            "a crowd that never moves gives the refit phase nothing to refit, so its \
             timing would be the cost of setting every body back where it already was",
        ),
        (
            parsed.entities,
            "--entities",
            "a system over no rows has nothing to step and no mean to write",
        ),
    ] {
        if value == 0 {
            return Err(format!("`{flag}` cannot be zero: {why}"));
        }
    }

    Ok(parsed)
}
