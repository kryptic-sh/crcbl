//! `crcbl sim`: its help text, defaults, arguments and parser.

use super::*;

use crcbl::args::MAX_TICK_HZ;

/// `crcbl sim --help`.
///
/// The defaults and the tick-rate range are written here as literals, because
/// a `const &str` cannot interpolate — `concat!` takes literals. They are
/// pinned to [`DEFAULT_SIM_TICKS`], [`DEFAULT_SIM_TICK_HZ`],
/// [`DEFAULT_SIM_SEED`], [`DEFAULT_SIM_THREADS`] and [`MAX_TICK_HZ`] by
/// `the_sim_help_names_the_real_defaults_and_the_tick_rate_cap`, which is the
/// only thing that can stop the two drifting — the same arrangement
/// [`BENCH_USAGE`] and [`SCREENSHOT_USAGE`] have.
pub const SIM_USAGE: &str = "\
crcbl sim — the determinism harness

USAGE:
    crcbl sim [OPTIONS]

Runs a headless server simulation for N ticks over a seed-generated world and
prints the world's state hash. Same input, same hash, and the tick loop is
provably deterministic; a hash that moves between two runs of one build is the
harness reporting exactly what it exists to catch.

The world comes from --seed and from nothing else.
`docs/backlog/phys-world-plan-gaps.md` sketches `crcbl sim <scene> --input script.ron`, and neither half is built:
`sim` loads no scene document and there is no input-script format, so there is
nothing for a scene argument to load and no script to replay. Both are refused
rather than ignored.
There is no --hash flag either — the hash is the output.

OPTIONS:
        --ticks <N>        Ticks to simulate. Default: 1000. Zero is a legal
                           run of length zero, not an error.
        --tick-hz <HZ>     Server tick rate, 1..=1000000000. Default: 60. It
                           sets the clock's period and never the tick count.
        --seed <SEED>      World-generation seed. Default: 0.
        --threads <N>      Threads the world may tick on, the calling one
                           included: a job pool of N - 1 workers. Default: 1.
                           Zero is refused. The hash must not depend on it —
                           a run whose hash moves with N is the determinism
                           failure this flag exists to catch.
        --json             Emit one JSON object instead of human output.
    -h, --help             Print this text.

OUTPUT:
    hash:<hex> ticks:<n> final_tick:<n>";

/// Ticks `crcbl sim` runs when `--ticks` is not given.
pub const DEFAULT_SIM_TICKS: u64 = 1_000;

/// The tick rate `crcbl sim` clocks at when `--tick-hz` is not given.
///
/// The server's own rate, so the default run is the loop a game actually has.
pub const DEFAULT_SIM_TICK_HZ: u32 = 60;

/// The world seed `crcbl sim` builds from when `--seed` is not given.
pub const DEFAULT_SIM_SEED: u64 = 0;

/// Threads `crcbl sim` ticks on when `--threads` is not given.
///
/// One — the calling thread and no pool workers — so the default run is the
/// serial one, and every other thread count is compared against it.
pub const DEFAULT_SIM_THREADS: usize = 1;

/// `crcbl sim`.
///
/// There is no scene and no input script: the CLI plan (`docs/tooling.md`)
/// sketched both, and neither is built
/// (`docs/backlog/phys-world-plan-gaps.md`), so the world is generated from
/// [`seed`](Self::seed) alone. [`SIM_USAGE`] says so where a user reads it,
/// with the older reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SimArgs {
    /// Ticks to run. Zero is a legal run of length zero.
    pub ticks: u64,
    /// Clock rate in hertz. Always in `1..=`[`MAX_TICK_HZ`]; the parser
    /// refuses everything else, because a zero period is an assert several
    /// layers down rather than a message.
    pub tick_hz: u32,
    /// World-generation seed.
    pub seed: u64,
    /// Threads the world may tick on, the calling thread included. Never zero;
    /// the parser refuses it, because a run with no thread runs nothing.
    pub threads: usize,
    /// Machine-readable output.
    pub json: bool,
}

pub(super) fn parse_sim(mut args: impl Iterator<Item = OsString>) -> Invocation {
    let mut parsed = SimArgs {
        ticks: DEFAULT_SIM_TICKS,
        tick_hz: DEFAULT_SIM_TICK_HZ,
        seed: DEFAULT_SIM_SEED,
        threads: DEFAULT_SIM_THREADS,
        json: false,
    };

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Invocation::Help(SIM_USAGE),
            Some("--json") => parsed.json = true,
            Some("--ticks") => match whole(&mut args, "--ticks") {
                Ok(value) => parsed.ticks = value,
                Err(message) => return Invocation::BadUsage(message),
            },
            // The range is enforced at parse time, at both ends: zero divides
            // by zero computing the period and anything above `MAX_TICK_HZ`
            // truncates the period to zero nanoseconds, and `FrameClock::
            // with_period` asserts on the result. Exit 2 with a message beats
            // exit 101 with a backtrace.
            Some("--tick-hz") => match whole(&mut args, "--tick-hz") {
                Ok(value) => {
                    let rate = u32::try_from(value)
                        .ok()
                        .filter(|rate| (1..=MAX_TICK_HZ).contains(rate));
                    match rate {
                        Some(rate) => parsed.tick_hz = rate,
                        None => {
                            return Invocation::BadUsage(format!(
                                "`--tick-hz` expects a rate in 1..={MAX_TICK_HZ}; got `{value}`"
                            ));
                        }
                    }
                }
                Err(message) => return Invocation::BadUsage(message),
            },
            Some("--seed") => match whole(&mut args, "--seed") {
                Ok(value) => parsed.seed = value,
                Err(message) => return Invocation::BadUsage(message),
            },
            Some("--threads") => match count(&mut args, "--threads") {
                Ok(0) => {
                    return Invocation::BadUsage(
                        "`--threads` cannot be zero: it counts the calling thread, and a run \
                         with no thread runs nothing"
                            .to_owned(),
                    );
                }
                Ok(value) => parsed.threads = value,
                Err(message) => return Invocation::BadUsage(message),
            },
            Some(other) if other.starts_with('-') => {
                return Invocation::BadUsage(format!("`sim` has no option `{other}`"));
            }
            // A positional, which the CLI plan sketches as the scene to
            // simulate. Refused with the reason rather than as an unknown
            // option: the difference between "not yet" and "typo", the same
            // distinction `Target::Wasm` and `LodAction::Preview` are parsed to
            // make.
            _ => {
                return Invocation::BadUsage(format!(
                    "`sim` takes no scene: the world is generated from --seed, and loading \
                     a scene document such as `{}` into it is not built",
                    arg.to_string_lossy()
                ));
            }
        }
    }

    Invocation::Command(Command::Sim(parsed))
}
