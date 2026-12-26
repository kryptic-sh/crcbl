//! The browser's log queue and the sink that fills it.

use super::*;

// ---------------------------------------------------------------------------
// Logging
// ---------------------------------------------------------------------------

/// The most log lines held for the shim before the oldest is dropped.
///
/// A page that never drains must not grow wasm memory without bound; a page that
/// drains once per frame will never see this.
pub(super) const MAX_LOG_LINES: usize = 512;

/// The longest log line handed to the shim, in bytes.
pub(super) const MAX_LOG_LINE: usize = 1024;

/// What a cut line ends with, so a truncated message cannot read as a whole
/// one.
///
/// The queue's other loss — a page that stops draining — already reports its
/// count rather than swallowing it, and a line cut in the middle is the same
/// kind of loss with the same reason to be loud: the messages that reach the
/// cap are the long diagnostic tables, which end at a plausible-looking row and
/// give a reader no way to tell the rest was ever there.
const TRUNCATION_MARKER: &str = " […{} bytes cut]";

/// The room [`TRUNCATION_MARKER`] needs once its count is filled in, so a cut
/// line plus its marker still fits inside [`MAX_LOG_LINE`].
///
/// Sized for the widest count a `usize` can produce, which is what makes the
/// bound hold for every input rather than for the ones tried.
const TRUNCATION_MARKER_MAX: usize = TRUNCATION_MARKER.len() + usize::MAX.ilog10() as usize + 1;

/// The queue [`log_take`] drains.
#[derive(Default)]
pub(super) struct LogQueue {
    pub(super) lines: std::collections::VecDeque<String>,
    /// The line the shim is currently reading. Kept at a fixed capacity so its
    /// address does not move between a `take` and the [`log_ptr`] that follows.
    pub(super) current: String,
    /// Lines dropped because the shim was not draining. Reported once, on the
    /// next line that fits, rather than silently.
    dropped: u64,
}

thread_local! {
    pub(super) static LOG: RefCell<LogQueue> = RefCell::new(LogQueue::default());
}

thread_local! {
    /// `performance.now()` at the first frame, and the most recent one.
    ///
    /// The browser's clock, kept here so a queued line can carry the same
    /// seconds-since-start prefix the native sink writes. [`std::time::Instant`]
    /// is not available on this target and `console.log` is not imported — but
    /// the shim already hands `performance.now()` to [`App::frame`] every
    /// `requestAnimationFrame`, so the number is in the module already and only
    /// had to be kept.
    static CLOCK: Cell<Option<(f64, f64)>> = const { Cell::new(None) };
}

/// Records `now_ms` as the browser's current time, and the run's start if this
/// is the first one seen.
pub(super) fn note_frame_time(now_ms: f64) {
    CLOCK.with(|clock| {
        let started = clock.get().map_or(now_ms, |(started, _)| started);
        clock.set(Some((started, now_ms)));
    });
}

/// Seconds since the first frame, or zero before there has been one.
///
/// Zero is honest rather than a placeholder: a line logged before the first
/// `requestAnimationFrame` — the whole of `prepare` and `boot` — really is at
/// the start of the run.
fn elapsed_seconds() -> f64 {
    CLOCK
        .with(Cell::get)
        .map_or(0.0, |(started, now)| (now - started).max(0.0) / 1000.0)
}

/// A [`log::Log`] that queues lines for the shim instead of writing them.
///
/// There is no `console.log` import: it would be the only one in the module.
/// The line is shaped exactly like the native sink's, so a browser log and a
/// terminal log read the same and the gate's matchers — which look at the
/// message, never the prefix — are indifferent to which produced them.
///
/// **It feeds the console's log ring as well**, through the one
/// [`crcbl_core::log::console::push`] the native sink also calls and before its
/// own filter, so the debug console draws the same lines in a browser as in a
/// terminal. The queue below stays the page's: that one is destructive — the
/// shim takes each line — and a panel reading it would take the lines away from
/// the browser console.
///
/// **No wall-clock banner here, unlike the native side.** `SystemTime::now`
/// panics on this target as surely as `Instant::now` does, and getting a date
/// would mean importing one from JS. The browser console stamps each line as
/// the shim prints it, which is the same information from a source that already
/// exists.
pub(super) struct WebLogger;

impl log::Log for WebLogger {
    /// The engine's live filter, per target, which is what
    /// [`install_logger`] registers this sink for.
    ///
    /// Not `metadata.level() <= log::max_level()`, which is what it was: that
    /// one reading is the facade's single global maximum, so
    /// `log warn,crcbl_vk=trace` typed at the console in a browser could only
    /// ever have meant "trace, everywhere". The directives are the terminal's
    /// now — `crcbl_core::log::sink_permits` is the same predicate
    /// `StderrLogger::permits` uses — and the maximum stays in front of it as
    /// the facade's cheap gate.
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        crcbl_core::log::sink_permits(metadata.level(), metadata.target())
    }

    fn log(&self, record: &log::Record<'_>) {
        // Before the filter, and the same push the native sink makes: the
        // console's ring holds what the browser console did not print, which is
        // debug-console decision 4 in `docs/tooling.md`.
        // `try_from_secs_f64` rather than `from_secs_f64` because that one
        // panics on a non-finite number, and a logger must not be the thing
        // that ends a frame.
        crcbl_core::log::console::push(
            record.level(),
            record.target(),
            core::time::Duration::try_from_secs_f64(elapsed_seconds())
                .unwrap_or(core::time::Duration::ZERO),
            *record.args(),
        );
        if !self.enabled(record.metadata()) {
            return;
        }
        LOG.with(|slot| {
            // `try_borrow_mut` because a `Drop` running inside `log_take` could
            // in principle log; dropping the line is better than a panic in a
            // logger.
            let Ok(mut queue) = slot.try_borrow_mut() else {
                return;
            };

            if queue.lines.len() >= MAX_LOG_LINES {
                queue.lines.pop_front();
                queue.dropped = queue.dropped.saturating_add(1);
            }
            let mut line = format!(
                "[{elapsed:9.4}s {level:<5} {target}] {args}",
                elapsed = elapsed_seconds(),
                level = record.level(),
                target = record.target(),
                args = record.args(),
            );
            // Byte truncation would split a UTF-8 sequence; `char_indices` finds
            // the last boundary at or before the limit. The limit is short of
            // the cap by the room the marker needs, so the cut line and its
            // marker together still fit.
            if line.len() > MAX_LOG_LINE {
                let budget = MAX_LOG_LINE - TRUNCATION_MARKER_MAX;
                let end = line
                    .char_indices()
                    .map(|(i, _)| i)
                    .take_while(|i| *i <= budget)
                    .last()
                    .unwrap_or(0);
                let dropped = line.len() - end;
                line.truncate(end);
                line.push_str(&TRUNCATION_MARKER.replace("{}", &dropped.to_string()));
            }
            queue.lines.push_back(line);
        });
    }

    fn flush(&self) {}
}

pub(super) static LOGGER: WebLogger = WebLogger;

/// Installs the queueing logger, unless a logger is already installed.
///
/// **The registration is what makes `log` answer on this tier.**
/// `crcbl_core::log`'s filter is the engine's rather than a sink's, and
/// [`crcbl_core::log::register_sink`] is how it learns that the sink applying
/// it is this one: without it `crcbl_core::log::filter` answers `None` and
/// `set_filter` refuses, because `StderrLogger` is never installed in a browser
/// — which is exactly what the console command reported here until this line
/// existed.
///
/// **Only on the winning branch**, because a sink that lost the slot honours
/// nothing: registering there would put a filter in force for a logger that is
/// not running.
///
/// [`Filter::from_env`](crcbl_core::log::Filter::from_env) rather than a level
/// written here, so a native caller of this gets `CRCBL_LOG` like every other
/// entry point. On `wasm32` there is no environment to read and it is
/// `crcbl_core::log::DEFAULT_FILTER`, which is the `Info` this used to set.
pub fn install_logger() {
    if log::set_logger(&LOGGER).is_ok() {
        crcbl_core::log::register_sink(crcbl_core::log::Filter::from_env());
    }
}

/// Sets the log filter: `0` off, `1` error, `2` warn, `3` info, `4` debug,
/// `5` trace.
///
/// Returns `1`, or `0` for a level outside that range — which leaves the filter
/// **unchanged**. Refusing rather than clamping is the point: a shim that sent
/// nonsense would otherwise get a quiet default and a log at a level nobody
/// asked for.
#[must_use]
pub fn set_log_level(level: u32) -> u32 {
    let directive = match level {
        0 => "off",
        1 => "error",
        2 => "warn",
        3 => "info",
        4 => "debug",
        5 => "trace",
        _ => return 0,
    };
    // Through the engine's filter rather than straight at the facade's maximum,
    // because that filter is what this page's sink now consults: a shim moving
    // only the maximum would leave the directives in force and change nothing a
    // record is actually decided by. A bare level has no per-target overrides,
    // so its `max_level` *is* the level — which is what the fallback needs on a
    // page whose logger somebody else installed and this sink never registered.
    let filter = crcbl_core::log::Filter::parse(directive);
    let maximum = filter.max_level();
    if !crcbl_core::log::set_filter(filter) {
        log::set_max_level(maximum);
    }
    1
}

/// Moves the next queued line into the scratch buffer and returns its length.
///
/// `0` means there was nothing to take. The line itself is read through
/// [`log_ptr`], which stays valid until the next call to this.
#[must_use]
pub fn log_take() -> u32 {
    LOG.with(|slot| {
        let Ok(mut queue) = slot.try_borrow_mut() else {
            return 0;
        };
        queue.current.clear();
        match queue.lines.pop_front() {
            Some(line) => queue.current.push_str(&line),
            // The overflow notice is emitted only once the queue has actually
            // drained — synthesising it while lines are still queued would
            // itself be a line, and the counter is cleared as it is reported so
            // a page that keeps up never sees it twice.
            None => {
                let dropped = core::mem::take(&mut queue.dropped);
                if dropped == 0 {
                    return 0;
                }
                use core::fmt::Write as _;
                let _ = write!(
                    queue.current,
                    "[WARN] crcbl::web: {dropped} log lines dropped; the shim is not draining"
                );
            }
        }
        u32::try_from(queue.current.len()).unwrap_or(u32::MAX)
    })
}

/// Address of the log scratch buffer, or null when nothing has been taken.
#[must_use]
pub fn log_ptr() -> *const u8 {
    LOG.with(|slot| match slot.try_borrow() {
        Ok(queue) if !queue.current.is_empty() => queue.current.as_ptr(),
        _ => core::ptr::null(),
    })
}
