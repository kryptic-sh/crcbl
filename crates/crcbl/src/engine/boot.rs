//! Polled bring-up: the boot state machine and the macros around it.

use super::*;

// ---------------------------------------------------------------------------
// Polled bring-up
// ---------------------------------------------------------------------------

/// A game's GPU bundle, opened without blocking on the device.
///
/// [`PolledBoot`] drives start-up for a caller that may not block —
/// a browser main thread resolves both of the things a blocking bring-up waits
/// for from inside the very event loop the wait would be sitting in — and this
/// plus [`GpuSurface`] is what it needs from whatever a game calls its `Gpu`.
///
/// Deliberately **not** implemented for [`GpuContext`]. A sample's `Gpu` is its
/// renderers and its atlas as well as the context, and the thing that has to
/// arrive before a loop can be assembled is the whole bundle.
pub trait PolledGpu: GpuSurface + Sized {
    /// The in-flight device request.
    type Pending;

    /// What this bundle needs at open that the engine has no way to know.
    ///
    /// **`()` for most games, and that is the point of it being an associated
    /// type rather than a parameter on the trait.** A bundle whose renderers
    /// are built out of content the game already holds — `apps/viewer` opens
    /// with the glTF document it is there to show — cannot be constructed from
    /// the window and the options alone, and before this existed the only way
    /// through was a default the engine could invent for it. A document has no
    /// default, so that route ended at "open with nothing resident and swap the
    /// real scene in afterwards", which builds a renderer twice at every
    /// start-up to work around a signature.
    ///
    /// Moved rather than borrowed, because the value has to outlive `request`
    /// and live in [`Self::Pending`] until the device arrives.
    type Context;

    /// Asks for a device and returns immediately.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if no backend could be opened at the requested extent.
    fn request<S: Shell + ?Sized>(
        shell: &S,
        window: WindowId,
        extent: (u32, u32),
        gpu: GpuOptions,
        context: Self::Context,
    ) -> Result<Self::Pending, GpuError>;

    /// `Ok(None)` means "not yet, poll again next frame".
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the device request failed.
    fn poll_pending(pending: &mut Self::Pending) -> Result<Option<Self>, GpuError>;
}

/// How far a [`PolledBoot`] has got.
enum BootStage<G: PolledGpu> {
    /// The window has no size yet. On every platform this is the compositor's
    /// answer to `create_window`; in a browser it is the shim's first resize,
    /// from initial layout.
    Configure,
    /// A device has been requested and has not arrived.
    Device { pending: G::Pending },
    /// The parts have been handed over, or a step failed.
    Done,
}

/// Everything a loop needs, once start-up has finished.
///
/// The engine stops here rather than building the loop itself: assembling one is
/// the game's, and a `Loop` type parameter would drag its `Options` and its
/// error type in behind it for no gain.
///
/// # A long load before the first frame
///
/// Whatever a game loads between here and [`Loop::new`] runs on the thread
/// that owns the window, with nothing pumping it, and a desktop that hears
/// nothing from a window for a few seconds marks it hung — Windows ghosts it
/// as "Not Responding". Such a load calls [`Shell::keep_alive`] on
/// [`shell`](Self::shell) a few times a second. Nothing it sees is lost: input
/// and a close request made during the load are kept for the first frame's
/// pump.
#[derive(Debug)]
pub struct Booted<S: Shell + ?Sized, G> {
    /// The shell the window belongs to.
    pub shell: Box<S>,
    /// The one window.
    pub window: WindowId,
    /// The opened GPU bundle.
    pub gpu: G,
    /// The clock the caller handed to [`PolledBoot::request`].
    pub clock_source: Clock,
    /// Shell events observed during start-up, to be added to the loop's count.
    pub events: u64,
}

/// Start-up with the waits turned inside out, one poll per frame.
///
/// A blocking bring-up waits twice — once in [`wait_for_configure`] and once
/// inside the device request — and a browser main thread may do neither. This is
/// the same sequence driven by an outer loop that can be
/// `requestAnimationFrame`.
///
/// It is deliberately **not** the native path's implementation. A native loop
/// keeps its blocking waits because there they are the honest shape and their
/// timeouts are real diagnostics; what the two share is everything after the
/// waiting, which is the game's `assemble`.
pub struct PolledBoot<S: Shell + ?Sized, G: PolledGpu> {
    shell: Option<Box<S>>,
    window: WindowId,
    clock_source: Option<Clock>,
    gpu: GpuOptions,
    stage: BootStage<G>,
    /// The most recent size the shell reported, which is not necessarily the one
    /// the swapchain was requested at: the canvas can be resized while the
    /// device request is still in flight.
    extent: Option<(u32, u32)>,
    events: u64,
    /// What the bundle is handed at open — see [`PolledGpu::Context`].
    ///
    /// `Option` because it is moved into `G::request`, which happens exactly
    /// once: the `Configure` stage is left only for `Device`, and coming back
    /// to it is the `Done` arm's error rather than a second request.
    context: Option<G::Context>,
}

impl<S: Shell + ?Sized, G: PolledGpu> std::fmt::Debug for PolledBoot<S, G> {
    /// Hand-written because `G::Pending` is the game's and need not be `Debug`;
    /// what a reader wants from this is which stage it is in.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PolledBoot")
            .field("window", &self.window)
            .field(
                "stage",
                &match self.stage {
                    BootStage::Configure => "Configure",
                    BootStage::Device { .. } => "Device",
                    BootStage::Done => "Done",
                },
            )
            .field("extent", &self.extent)
            .field("events", &self.events)
            .finish()
    }
}

impl<S: Shell + ?Sized, G: PolledGpu> PolledBoot<S, G> {
    /// Starts the wait on an already-created window.
    ///
    /// The window is the caller's because its title and size are the game's;
    /// [`open_window`] is what makes one.
    #[must_use]
    pub fn request(
        shell: Box<S>,
        window: WindowId,
        clock_source: Clock,
        gpu: GpuOptions,
        context: G::Context,
    ) -> Self {
        Self {
            shell: Some(shell),
            window,
            clock_source: Some(clock_source),
            gpu,
            stage: BootStage::Configure,
            extent: None,
            events: 0,
            context: Some(context),
        }
    }

    /// Advances start-up. `Ok(None)` means "not yet, poll again next frame".
    ///
    /// Events are pumped on every poll, including while the device request is
    /// outstanding — a queue nobody drains is how a resize during start-up
    /// becomes a swapchain at the wrong size, and how a shim's own diagnostic
    /// ("the canvas never gets input") goes unexplained.
    ///
    /// `E` is the caller's error type, so a game's own error is what comes back
    /// out; both conversions it needs are on [`LoopError`].
    ///
    /// # Errors
    ///
    /// `E` if the window went away before it had a size, or if the device
    /// request failed. Polling after the parts were handed over is a caller bug
    /// and reports [`GpuError::Unusable`].
    pub fn poll<E>(&mut self) -> Result<Option<Booted<S, G>>, E>
    where
        E: From<ShellError> + From<GpuError>,
    {
        let Some(shell) = self.shell.as_mut() else {
            return Err(E::from(GpuError::Unusable("this loop was already started")));
        };

        let mut pending = Pending::default();
        shell.pump(&mut |event| {
            pending.observe(&event);
        });
        self.events += pending.count;
        if pending.destroyed {
            return Err(E::from(ShellError::invalid_window(self.window)));
        }
        if let Some(size) = pending.resized {
            self.extent = Some((size.width, size.height));
        }

        match core::mem::replace(&mut self.stage, BootStage::Done) {
            BootStage::Configure => {
                let Some(extent) = self.extent else {
                    self.stage = BootStage::Configure;
                    return Ok(None);
                };
                crcbl_app::window::log_first_configure(extent);
                // Left `Done` if this fails, so a failed start-up stays failed
                // rather than requesting a second device next frame.
                // Taken after the extent check, not before: the arm above
                // returns to `Configure` on a window that has no size yet, and
                // a context taken on that path would be gone by the poll that
                // finally had one.
                let context = self
                    .context
                    .take()
                    .expect("Configure is left exactly once, and only for Device");
                self.stage = BootStage::Device {
                    pending: G::request(shell.as_ref(), self.window, extent, self.gpu, context)?,
                };
                Ok(None)
            }
            BootStage::Device { mut pending } => {
                let Some(mut gpu) = G::poll_pending(&mut pending)? else {
                    self.stage = BootStage::Device { pending };
                    return Ok(None);
                };
                // The canvas may have been resized while the request was in
                // flight; the swapchain was created at the older size.
                if let Some(extent) = self.extent
                    && extent != gpu.extent()
                {
                    gpu.resize(extent)?;
                }
                Ok(Some(Booted {
                    shell: self.shell.take().expect("checked at the top"),
                    window: self.window,
                    gpu,
                    clock_source: self.clock_source.take().expect("taken with the shell"),
                    events: self.events,
                }))
            }
            BootStage::Done => Err(E::from(GpuError::Unusable("this loop was already started"))),
        }
    }
}

/// Arms `--screenshot` on a freshly booted bundle, before its first frame.
///
/// **Before the first frame because the frame it names is counted from here.**
/// [`crate::args::Common::screenshot_request`] resolves the flag against
/// [`frame_budget`](crate::args::Common::frame_budget) — the last frame the run
/// will present — and a run that armed the request one frame late would write
/// out a picture nobody asked for and call it the one they did. The flag forces
/// `--headless` on, so the context behind this is always an offscreen ring.
///
/// Called by every sample's `assemble` as its first statement. It was written
/// out there sixteen times, and a copy that armed after the loop was built is a
/// screenshot of a stale frame that no test compares against anything.
///
/// Takes and returns the [`Booted`] rather than borrowing it, so the call site
/// is one line with no `mut` binding — the `mut` is the part the browser build
/// has no use for.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn arm_screenshot<S: Shell + ?Sized, G: HoldsContext>(
    mut booted: Booted<S, G>,
    common: &crate::args::Common,
) -> Booted<S, G> {
    if let Some(request) = common.screenshot_request() {
        booted.gpu.context_mut().set_screenshot(request);
    }
    booted
}

/// The browser's half: nothing to arm.
///
/// A page has no filesystem to write a picture to, and
/// [`crate::args::Common`] does not carry `--screenshot` on this target at all.
/// Present so a sample's `assemble` is one line on both targets rather than a
/// `cfg` block per sample, which is what the sixteen copies were.
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn arm_screenshot<S: Shell + ?Sized, G>(
    booted: Booted<S, G>,
    common: &crate::args::Common,
) -> Booted<S, G> {
    let _ = common;
    booted
}

/// Implements [`PolledGpu`] for a bundle whose request is a plain forward.
///
/// Separate from [`impl_game_gpu!`](crate::impl_game_gpu) because it is the half
/// a sample can outgrow: `apps/lantern` threads its own defaults into
/// `request_open`, so it takes the other macro and writes this impl by hand.
/// Folding the two together behind a flag would put lantern's exception into
/// every other sample's invocation.
///
/// # Examples
///
/// ```ignore
/// crcbl::impl_polled_gpu!(gpu: Gpu, pending: PendingGpu);
/// ```
#[macro_export]
macro_rules! impl_polled_gpu {
    (gpu: $gpu:ty, pending: $pending:ty $(,)?) => {
        impl $crate::engine::PolledGpu for $gpu {
            type Pending = $pending;

            // A bundle built from the window and the options alone, which is
            // every one that does not open with content of its own.
            type Context = ();

            fn request<S: $crate::shell::Shell + ?::core::marker::Sized>(
                shell: &S,
                window: $crate::shell::WindowId,
                extent: (u32, u32),
                gpu: $crate::engine::GpuOptions,
                (): Self::Context,
            ) -> ::core::result::Result<Self::Pending, $crate::engine::GpuError> {
                Self::request_open(shell, window, extent, gpu)
            }

            fn poll_pending(
                pending: &mut Self::Pending,
            ) -> ::core::result::Result<::core::option::Option<Self>, $crate::engine::GpuError>
            {
                pending.poll()
            }
        }
    };
}

/// Declares a sample's `PendingLoop` — the polled half of start-up.
///
/// Every sample with a `web.rs` carried this type: the same struct, the same
/// `request` down to the paragraph explaining whose clock it takes, and the
/// same four-statement `poll`. Only four things were the sample's, and they are
/// this macro's clauses — the window it opens, what it hands the bundle at
/// open, its error type, and whether `assemble` can fail. Eighteen copies is
/// eighteen chances for one to stop pumping events during the wait, or to drop
/// the `options.clone()` and boot the browser against a default.
///
/// The state machine, the event pump and the resize-during-start-up race are
/// [`PolledBoot`]'s; what this adds is the sample's `Options` and the
/// `assemble` call the engine deliberately stops short of.
///
/// # The clauses read like closures and are not
///
/// `macro_rules!` hygiene means a local this macro introduces is invisible to
/// an expression written at the call site, so `window:` cannot simply be an
/// expression naming `shell`. Each clause therefore **binds** the names it is
/// written with: `window: |shell, clock, options| …` says "call this expression
/// with the window's shell, clock and options bound to those three names".
/// They are ordinary bindings, not closures — a closure could not be generic
/// over the shell type, which is the reason for the shape.
///
/// * **`window`** — `shell` is `&mut S`, `clock` is `&Clock` and `options` is
///   `&$options`; the expression is the sample's `open_the_window` call and
///   yields `Result<WindowId, $error>`.
/// * **`context`** — what [`PolledGpu::Context`] is filled from. `|_options|
///   ()` for a bundle that opens from the window alone; `apps/breach` and
///   `apps/puppet` thread their map through it.
/// * **`assemble`** — `booted` is the [`Booted`] this poll produced and
///   `options` the run's; the expression yields `Result<$running<S>, $error>`,
///   so a sample whose `assemble` cannot fail writes `Ok(assemble(booted,
///   options))` and one whose can writes the call alone. Explicit rather than
///   inferred: the two are different functions and the wrapper says which.
///
/// `options.common.gpu()` is spelled here, so this is for a sample whose
/// `Options` carries a [`crate::args::Common`] — which is every one of them.
///
/// # What writes it by hand instead
///
/// `apps/viewer`, whose pending state carries the document the page compiled in
/// as well as the options, and whose `request` therefore takes a fourth
/// argument. Adding a clause for one sample's extra field would put its
/// exception into seventeen other invocations.
///
/// # Examples
///
/// ```ignore
/// crcbl::impl_pending_loop!(
///     running: Loop,
///     gpu: Gpu,
///     options: Options,
///     error: HudError,
///     window: |shell, clock, options| open_the_window(
///         shell,
///         clock,
///         options.common.display_mode(),
///         options.common.size,
///     ),
///     context: |_options| (),
///     assemble: |booted, options| assemble(booted, options),
/// );
/// ```
///
/// The example is `ignore` because it needs the sample's own `Loop`, `Gpu` and
/// `Options`. Every sample under `apps/` with a browser build exercises it.
#[macro_export]
macro_rules! impl_pending_loop {
    (
        running: $running:ident,
        gpu: $gpu:ty,
        options: $options:ty,
        error: $error:ty,
        window: |$wshell:ident, $wclock:ident, $wopts:ident| $window:expr,
        context: |$copts:ident| $context:expr,
        assemble: |$booted:ident, $aopts:ident| $assemble:expr $(,)?
    ) => {
        /// A [`Loop`] being started one poll at a time, for a caller that may
        /// not block — which on a browser main thread is every caller.
        ///
        /// Written by [`crcbl::impl_pending_loop!`](crcbl::impl_pending_loop),
        /// which is where the shape and its reasons live.
        #[derive(Debug)]
        pub struct PendingLoop<
            S: $crate::shell::Shell + ?::core::marker::Sized = dyn $crate::shell::Shell,
        > {
            boot: $crate::engine::PolledBoot<S, $gpu>,
            options: $options,
        }

        impl<S: $crate::shell::Shell + ?::core::marker::Sized> PendingLoop<S> {
            /// Creates the window and starts the wait, without blocking on
            /// either half.
            ///
            /// `clock_source` is the caller's because the browser's cannot be
            /// `Clock::new`'s: `std::time::Instant::now` panics on
            /// `wasm32-unknown-unknown`, so a page drives the loop from
            /// `performance.now()` instead.
            ///
            /// # Errors
            ///
            /// The sample's error if the shell refused the window.
            pub fn request(
                mut shell: ::std::boxed::Box<S>,
                options: &$options,
                clock_source: $crate::engine::Clock,
            ) -> ::core::result::Result<Self, $error> {
                let window = {
                    let $wshell = shell.as_mut();
                    let $wclock = &clock_source;
                    let $wopts: &$options = options;
                    $window
                }?;
                let context = {
                    let $copts: &$options = options;
                    $context
                };
                ::core::result::Result::Ok(Self {
                    boot: $crate::engine::PolledBoot::request(
                        shell,
                        window,
                        clock_source,
                        options.common.gpu(),
                        context,
                    ),
                    options: ::core::clone::Clone::clone(options),
                })
            }

            /// Advances start-up. `Ok(None)` means "not yet, poll again next
            /// frame".
            ///
            /// # Errors
            ///
            /// The sample's error if the window went away before it had a size,
            /// if the device request failed, or if `assemble` refused what came
            /// back.
            pub fn poll(
                &mut self,
            ) -> ::core::result::Result<::core::option::Option<$running<S>>, $error> {
                let ::core::option::Option::Some(booted) = self.boot.poll::<$error>()? else {
                    return ::core::result::Result::Ok(::core::option::Option::None);
                };
                let assembled: ::core::result::Result<$running<S>, $error> = {
                    let $booted = booted;
                    let $aopts: &$options = &self.options;
                    $assemble
                };
                ::core::result::Result::map(assembled, ::core::option::Option::Some)
            }
        }
    };
}
