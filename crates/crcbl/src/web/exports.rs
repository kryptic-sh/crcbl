//! The browser exports macro: a sample's page state and its ten `extern "C"`
//! symbols.

#[cfg(doc)]
use super::{App, WebPending, log_ptr, log_take, set_log_level};

// ---------------------------------------------------------------------------
// The exports
// ---------------------------------------------------------------------------

/// Writes a sample's browser entry point: the page's state, and the ten
/// `#[unsafe(no_mangle)] extern "C"` symbols the JS shim calls.
///
/// Invoke it at the top level of a sample's `web.rs`, beside that sample's
/// [`WebPending`] impl.
///
/// # Why the symbol names are arguments
///
/// Two demos can be open in one browser, so the exports carry the demo's name
/// or they would collide — and `concat_idents!` is not stable, so the macro
/// cannot build `__crcbl_asteroids_prepare` out of `asteroids`. Each name is
/// therefore spelled out at the call site, which is what
/// `web/tools/check-exports.mjs` wants anyway: it learns the contract by
/// scanning the JS shim for literal `__crcbl_…` names, and a symbol assembled
/// from pieces would be invisible to the same search on the Rust side.
///
/// The keys are named rather than positional because the failure mode is
/// silent. A symbol emitted under the wrong name still compiles and still
/// links; the shim's lookup returns `undefined` at run time, and the page shows
/// a blank canvas.
///
/// # What it expands to
///
/// * `APP`, this page's [`App`], and `STORAGE`, the two browser storage handles
///   held for the life of the page. Both crates' `install` keeps only a
///   [`std::rc::Weak`], so dropping the `Rc`s would silently turn every
///   `__crcbl_web_opfs_*` and `__crcbl_web_fetch_*` call into a `0`.
/// * `STORAGE` is left reachable from the invoking module, but **a game that
///   only wants to read its own save file back no longer needs it**: the `Rc`
///   it holds is what keeps the installed store alive, and
///   [`Backing::platform`](crate::store::record::Backing::platform) reaches
///   that store through `crcbl_store::web::opfs::installed` rather than through
///   this cell. The samples used to spell out a two-line `opfs_store` accessor
///   here for that and no longer do.
/// * The ten exports, each forwarding to [`App`], [`set_log_level`],
///   [`log_take`] or [`log_ptr`].
///
/// What it does **not** expand to is the [`WebPending`] impl: the options a game
/// boots with, and the error type it fails with, are the game's own.
///
/// # Examples
///
/// ```ignore
/// crcbl::web_exports! {
///     pending: PendingLoop<dyn crcbl::shell::Shell>,
///     prepare: __crcbl_asteroids_prepare,
///     log_level: __crcbl_asteroids_log_level,
///     boot: __crcbl_asteroids_boot,
///     frame: __crcbl_asteroids_frame,
///     status: __crcbl_asteroids_status,
///     shutdown: __crcbl_asteroids_shutdown,
///     error_ptr: __crcbl_asteroids_error_ptr,
///     error_len: __crcbl_asteroids_error_len,
///     log_take: __crcbl_asteroids_log_take,
///     log_ptr: __crcbl_asteroids_log_ptr,
/// }
/// ```
///
/// The example is `ignore` because two expansions in one binary would define
/// the same `APP`; the expansion is exercised instead by this module's own
/// tests, which invoke the macro over a fixture loop and drive the result.
#[macro_export]
macro_rules! web_exports {
    (
        pending: $pending:ty,
        prepare: $prepare:ident,
        log_level: $log_level:ident,
        boot: $boot:ident,
        frame: $frame:ident,
        status: $status:ident,
        shutdown: $shutdown:ident,
        error_ptr: $error_ptr:ident,
        error_len: $error_len:ident,
        log_take: $log_take:ident,
        log_ptr: $log_ptr:ident $(,)?
    ) => {
        ::std::thread_local! {
            /// Everything this demo owns for the life of the page.
            static APP: ::std::cell::RefCell<$crate::web::App<$pending>> =
                const { ::std::cell::RefCell::new($crate::web::App::new()) };

            /// The storage handles, held for the life of the page.
            ///
            /// Both crates' `install` keeps only a [`std::rc::Weak`]: dropping
            /// the `Rc` would silently turn every `__crcbl_web_opfs_*` and
            /// `__crcbl_web_fetch_*` call into a `0`, and the shim's boot
            /// sequence drives both ABIs before the demo starts.
            static STORAGE: ::std::cell::RefCell<Option<(
                ::std::rc::Rc<$crate::store::web::OpfsStorage>,
                ::std::rc::Rc<$crate::store::web::FetchSource>,
            )>> = const { ::std::cell::RefCell::new(None) };
        }

        /// Runs `f` against the page's state.
        ///
        /// `absent` is returned when the cell is already borrowed, which can
        /// only happen if an export were called re-entrantly from another
        /// export — the shim never does, and answering rather than panicking
        /// keeps a shim bug from aborting the wasm instance.
        fn with_app<R>(absent: R, f: impl FnOnce(&mut $crate::web::App<$pending>) -> R) -> R {
            APP.with(|slot| match slot.try_borrow_mut() {
                Ok(mut app) => f(&mut app),
                Err(_) => absent,
            })
        }

        /// Install the log sink and the browser storage backends.
        ///
        /// The first call the shim makes, and the one that has to happen before
        /// any `__crcbl_web_fetch_*` or `__crcbl_web_opfs_*` call — both of
        /// those answer `0` until something is installed, which is the
        /// documented "a shim that started before the engine did" case rather
        /// than a failure.
        ///
        /// Returns `1`, or `0` if it had already run.
        #[unsafe(no_mangle)]
        pub extern "C" fn $prepare() -> u32 {
            $crate::web::install_logger();
            with_app(0, |app| {
                if !app.is_idle() {
                    return 0;
                }

                let saves = ::std::rc::Rc::new($crate::store::web::OpfsStorage::new());
                if !$crate::store::web::opfs::install(&saves) {
                    app.fail("an OPFS store was already installed");
                    return 0;
                }

                let assets = match $crate::store::web::FetchSource::new($crate::web::ASSET_BASE) {
                    Ok(source) => ::std::rc::Rc::new(source),
                    Err(error) => {
                        app.fail(error);
                        return 0;
                    }
                };
                if !$crate::store::web::fetch::install(&assets) {
                    app.fail("a fetch source was already installed");
                    return 0;
                }
                STORAGE.with(|slot| *slot.borrow_mut() = Some((saves, assets)));

                // The name is `HostedGame::NAME`, reached through the loop this
                // page runs, rather than a string the call site repeats.
                $crate::log::info!(
                    "{}: prepared; assets from {}",
                    <<$pending as $crate::web::WebPending>::Loop as $crate::web::WebLoop>::NAME,
                    $crate::web::ASSET_BASE,
                );
                app.prepared();
                1
            })
        }

        /// Set the log filter: `0` off, `1` error, `2` warn, `3` info,
        /// `4` debug, `5` trace.
        ///
        /// Returns `1`, or `0` for a level outside that range.
        #[unsafe(no_mangle)]
        pub extern "C" fn $log_level(level: u32) -> u32 {
            $crate::web::set_log_level(level)
        }

        /// Open the shell and the window, and start the polled device request.
        ///
        /// The canvas is the one `__crcbl_web_canvas` announced, so that call
        /// must come first; there is deliberately no argument here, because a
        /// canvas id that entered wasm through two doors could disagree with
        /// itself and the shell's event routing would silently drop everything.
        ///
        /// Returns `1`, or `0` if the page had not prepared or the shell
        /// refused.
        #[unsafe(no_mangle)]
        pub extern "C" fn $boot() -> u32 {
            with_app(0, $crate::web::App::boot)
        }

        /// One `requestAnimationFrame`.
        ///
        /// `now_ms` is `performance.now()`. Call `__crcbl_web_frame(now_ms)`
        /// first, so the shell's event-clock reference is this frame's and not
        /// the previous one's.
        ///
        /// Returns the status afterwards; the shim keeps scheduling frames
        /// while it is `STATUS_BOOTING`, `STATUS_RUNNING` or `STATUS_PAUSED`.
        #[unsafe(no_mangle)]
        pub extern "C" fn $frame(now_ms: f64) -> u32 {
            with_app($crate::web::STATUS_FAILED, |app| app.frame(now_ms))
        }

        /// The status, without advancing anything.
        #[unsafe(no_mangle)]
        pub extern "C" fn $status() -> u32 {
            with_app($crate::web::STATUS_FAILED, |app| app.status())
        }

        /// Tear the loop down: release the swapchain, the device and the
        /// window.
        ///
        /// Returns `1` if there was something to tear down. Safe to call from
        /// `beforeunload`; a page's OPFS drain should happen *before* it,
        /// because a game's last write is queued during its last frame.
        #[unsafe(no_mangle)]
        pub extern "C" fn $shutdown() -> u32 {
            with_app(0, $crate::web::App::shutdown)
        }

        /// Address of the last error message (UTF-8, not NUL-terminated), or
        /// `0`.
        ///
        /// Valid until the next export call. Read the length first and decode
        /// immediately.
        #[unsafe(no_mangle)]
        pub extern "C" fn $error_ptr() -> *const u8 {
            with_app(::std::ptr::null(), |app| app.error_ptr())
        }

        /// The length of that message in bytes.
        #[unsafe(no_mangle)]
        pub extern "C" fn $error_len() -> u32 {
            with_app(0, |app| app.error_len())
        }

        /// Pop one log line into the scratch buffer and return its length in
        /// bytes.
        ///
        /// `0` means the queue is empty. Read the pointer **after** this, not
        /// before: the two together are one read, and the buffer's contents
        /// belong to the most recent take.
        #[unsafe(no_mangle)]
        pub extern "C" fn $log_take() -> u32 {
            $crate::web::log_take()
        }

        /// Address of the log scratch buffer, or `0` when nothing has been
        /// taken.
        #[unsafe(no_mangle)]
        pub extern "C" fn $log_ptr() -> *const u8 {
            $crate::web::log_ptr()
        }
    };
}
