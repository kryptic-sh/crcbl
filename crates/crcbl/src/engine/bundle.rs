//! A game's GPU bundle: the surface and frame traits, and the macros that forward to them.

use super::*;

/// The two questions anything holding a swapchain has to answer.
///
/// Split out because both halves of the engine ask them and neither is about
/// the other: [`PolledBoot`] resizes a swapchain that arrived at a stale extent,
/// and [`Loop`] resizes one the compositor just moved. Declaring them twice
/// would be two copies of the same contract on one type, which is where the two
/// drift apart.
pub trait GpuSurface {
    /// The extent the swapchain was actually created at.
    fn extent(&self) -> (u32, u32);

    /// Rebuilds the swapchain at a new size.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the swapchain could not be recreated.
    fn resize(&mut self, extent: (u32, u32)) -> Result<(), GpuError>;
}

/// The rest of what a hosted game's GPU bundle does, once per frame.
///
/// [`GpuSurface`] is the half [`PolledBoot`] shares; this is the half only a
/// running [`Loop`] needs. Every sample's `Gpu` already had all six of these as
/// inherent methods with these exact signatures — the trait is what lets the
/// loop above call them.
pub trait GameGpu: GpuSurface + Sized {
    /// The glyph atlas the UI pass renders text from.
    ///
    /// The menu lays itself out with it and the debug overlay measures its own
    /// panel with it, and both must use the *same* atlas the pass draws with or
    /// the background rect is the wrong size for the text inside it.
    fn atlas(&self) -> &crcbl_ui::FontAtlas;

    /// The art the loop draws menus with — the scrim, the window frame and the
    /// button frames, registered in the UI pass's image atlas.
    ///
    /// [`UiRenderer::menu_skin`](crcbl_render::UiRenderer::menu_skin) for a
    /// bundle that holds one: the images are only valid on the renderer whose
    /// atlas they were registered in, so the skin has to come from the bundle
    /// that draws the list.
    fn menu_skin(&self) -> &crcbl_ui::menu::MenuSkin;

    /// Takes this frame's UI geometry, handing the previous frame's allocation
    /// back so the loop can refill it instead of building a new one.
    ///
    /// The list arrives already cut in two: the game's own HUD below the cut,
    /// and the menu's labels, the debug overlay and the console above it. A
    /// bundle passes the whole list to
    /// [`UiRenderer::begin_frame`](crcbl_render::UiRenderer::begin_frame) and
    /// the cut travels with it.
    fn take_draw_list(&mut self, list: &mut crcbl_ui::draw_list::DrawList);

    /// The most recent pass timings, or `None` on a device without timestamp
    /// queries.
    fn timings(&self) -> Option<&crcbl_render::FrameTimings>;

    /// What the last [`frame`](Self::frame) recorded: draws, instances and
    /// triangles, summed over this bundle's renderers.
    ///
    /// **No default**, deliberately. A default returning
    /// [`FrameCounters::default`](crcbl_render::FrameCounters::default) would
    /// put `draws: 0` on the panel for every bundle that forgot to implement it
    /// — "not counted" arriving as "nothing was drawn", which is the failure
    /// the profiling plan (`docs/tooling.md`) names for counters. Every
    /// renderer in `crcbl-render` answers this, so an implementation is
    /// [`plus`](crcbl_render::FrameCounters::plus)ing the ones this bundle
    /// holds.
    ///
    /// The loop reads it *after* the frame, and shows it on the *next* one — the
    /// panel is gathered before [`frame`](Self::frame) runs. So every row of that
    /// section is one frame behind, uniformly; see
    /// [`crcbl_render::counters`].
    fn counters(&self) -> crcbl_render::FrameCounters;

    /// The `[engine.video]` section the player's settings file asked for.
    ///
    /// Whatever [`GpuContext::video`] answered when the bundle opened, which
    /// for a bundle built on [`SettingsSource::None`] is
    /// [`VideoSettings::unrestricted`]. **A bundle answers with what it read,
    /// never with a default it made up**: the loop applies these as ceilings,
    /// so a bundle inventing an unrestricted answer would silently drop every
    /// setting the player wrote.
    ///
    /// Here rather than an accessor for the context itself because a bundle
    /// need not have one — the loop's own fixture opens no device — and
    /// because what the loop wants is the settings rather than the device that
    /// read them. [`Loop::new`] takes the frame-rate ceiling off it and hands
    /// the whole section to [`apply_video`](Self::apply_video).
    fn video(&self) -> &crate::settings::VideoSettings;

    /// Put a `[engine.video]` section into force on this bundle's renderers.
    ///
    /// The seam debug-console decision 3 (`docs/tooling.md`) adds so that
    /// [`crcbl::settings::apply`](crate::settings::apply) has somewhere to send
    /// a write: the render scale, the page's anisotropy and the player's half of
    /// the effect resolution all live on a
    /// [`ForwardRenderer`](crcbl_render::ForwardRenderer), which nothing at
    /// engine level could reach before. [`Loop::new`] calls it once with the
    /// section the bundle opened with, and every live write calls it again
    /// through [`GpuStage`](crate::settings::GpuStage), which moves the
    /// process-global half of the section beside it. This is the renderer half
    /// only.
    ///
    /// **The default answers [`Unsupported`](crate::settings::Unsupported)**,
    /// because a bundle that draws no scene has nothing to put the section into
    /// force on and saying so is the honest answer — `apps/options` and
    /// `apps/hud` are that bundle. A default that returned `Ok(())` would be
    /// "not implemented" arriving as "applied", which is the failure
    /// [`counters`](Self::counters) refuses a default for.
    ///
    /// # Errors
    ///
    /// [`Unsupported`](crate::settings::Unsupported) where this bundle has no
    /// renderer.
    fn apply_video(
        &mut self,
        video: &crate::settings::VideoSettings,
    ) -> Result<(), crate::settings::Unsupported> {
        let _ = video;
        Err(crate::settings::Unsupported)
    }

    /// Draw `view` instead of the shaded picture, on every renderer this bundle
    /// holds.
    ///
    /// [`apply_video`](Self::apply_video)'s sibling and
    /// debug-console decision 8's whole mechanism (`docs/tooling.md`):
    /// the debug views are the engine's, not one sample's, so `r_debug_view`
    /// needs one forwarder per bundle rather than a key binding in each game.
    /// [`ForwardRenderer::debug_view`](crcbl_render::ForwardRenderer::debug_view)
    /// is the precedence this has to compose the renderer's independent switches
    /// into, and an implementation sets **every** one of them so that no earlier
    /// view is left standing under a later one.
    ///
    /// **The default answers [`Unsupported`](crate::settings::Unsupported)**,
    /// on [`apply_video`](Self::apply_video)'s terms exactly.
    ///
    /// # Errors
    ///
    /// [`Unsupported`](crate::settings::Unsupported) where this bundle has no
    /// renderer.
    fn set_debug_view(
        &mut self,
        view: crcbl_render::DebugView,
    ) -> Result<(), crate::settings::Unsupported> {
        let _ = view;
        Err(crate::settings::Unsupported)
    }

    /// Rebuild this bundle's swapchain on `pacing`, **now**, answering the
    /// pacing it presented with and the one it presents with after.
    ///
    /// The live seam of `[engine.video] present_mode`, which a settings screen
    /// holds for the player to keep — see [`crate::settings::confirm`].
    /// [`impl_game_gpu!`](crate::impl_game_gpu) forwards it to
    /// [`GpuContext::switch_pacing`] for every bundle that holds a context, so
    /// no sample writes it.
    ///
    /// **The default answers [`Unsupported`](crate::settings::Unsupported)**,
    /// on [`apply_video`](Self::apply_video)'s terms: the loop's own test
    /// doubles hold no swapchain, and a bundle that cannot reach one says so.
    ///
    /// # Errors
    ///
    /// [`Unsupported`](crate::settings::Unsupported) where this bundle holds no
    /// context.
    fn set_pacing(
        &mut self,
        pacing: Pacing,
    ) -> Result<crate::settings::Landed<Pacing>, crate::settings::Unsupported> {
        let _ = pacing;
        Err(crate::settings::Unsupported)
    }

    /// The context this bundle presents through, so the loop can present
    /// only when the window system asks.
    ///
    /// [`Loop`] feeds it every shell event it pumps
    /// ([`GpuContext::observe`]), asks it for the next frame before calling
    /// [`frame`](Self::frame) ([`GpuContext::request_frame`], on a shell with
    /// [`ShellCaps::FRAME_CALLBACK`](crcbl_shell::ShellCaps::FRAME_CALLBACK)),
    /// and while the answer is outstanding ([`GpuContext::frame_due`] is
    /// `false`) does not call [`frame`](Self::frame) at all: the frame is
    /// [`FrameOutcome::Held`], the simulation keeps ticking, and the loop
    /// sleeps in [`Shell::wait_events`] until the answer or the next tick. A
    /// window on an output the compositor turned off is never asked for a
    /// frame, and a FIFO present to it can block the loop for as long as the
    /// output stays off.
    ///
    /// [`impl_game_gpu!`](crate::impl_game_gpu) answers with the bundle's own
    /// `context_mut`, so no sample writes this.
    ///
    /// **The default answers `None`**, and the loop then presents every frame
    /// as it did before frame requests existed. Unlike
    /// [`apply_video`](Self::apply_video)'s default this one is not a refusal
    /// to report: the loop's own test doubles hold no context to gate, and a
    /// bundle without one presents unpaced rather than wrongly.
    fn presenting_context(&mut self) -> Option<&mut GpuContext> {
        None
    }

    /// Records, submits and presents one frame.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if the frame could not be recorded or presented.
    fn frame(&mut self) -> Result<FrameOutcome, GpuError>;

    /// Releases everything, in dependency order.
    ///
    /// # Errors
    ///
    /// [`GpuError`] if waiting for outstanding work failed.
    fn destroy(self) -> Result<(), GpuError>;
}

/// A bundle that owns the engine's [`GpuContext`], so a run-level knob can
/// reach it.
///
/// Separate from [`GameGpu`] rather than a method on it: the loop's own test
/// doubles hold no context at all — they answer what a check asks and open no
/// device — and a required method they could only answer by lying is worse than
/// a trait they simply do not implement.
/// [`impl_game_gpu!`](crate::impl_game_gpu) writes the impl for
/// every sample, forwarding to the bundle's own `context_mut`.
///
/// [`arm_screenshot`] is the only caller. The trait is declared on every target
/// even though a browser build arms nothing, so that one `impl_game_gpu!`
/// expansion serves both and a sample carries no `cfg` of its own for it.
pub trait HoldsContext {
    /// The context this bundle presents its frames through.
    fn context_mut(&mut self) -> &mut GpuContext;
}

/// Implements [`GameGpu`] and [`GpuSurface`] for a bundle that already has
/// every method as an inherent one.
///
/// # Why this is a macro and not a blanket impl
///
/// Every method here is `Self::method(self)` — the trait exists so the loop can
/// call methods a sample had already written for itself, not to give them
/// behaviour. There is nothing to put in a default body and nothing to abstract
/// over: a blanket impl would need a second trait naming the same methods, which
/// is the duplication moved rather than removed.
///
/// What it buys is that the block cannot **drift**: every sample wrote it out
/// byte for byte, and a forward copied once per sample is a chance per copy for
/// one to be wired to the wrong method.
///
/// # The recursion this had to be made safe against first
///
/// Each forward is `Self::method(self)`, and if the bundle has no inherent
/// method of that name the call resolves to the **trait** method — so it calls
/// itself forever instead of failing to compile. Written out by hand that is
/// caught by rustc's `unconditional_recursion`, which this workspace runs as a
/// denial; but **rustc suppresses its lints inside an external macro's
/// expansion**, so collapsing the blocks into a macro would have removed the
/// only thing catching it. Verified by removing an inherent `counters` from a
/// sample: hand-written it warns, macro-expanded it compiles clean.
///
/// So the expansion opens with a `const _` block coercing each inherent method
/// to a function pointer. Path syntax only considers a trait's methods when the
/// trait is *in scope*, and neither trait is imported there, so each coercion
/// can only resolve to the inherent method — a bundle missing one gets `E0599`
/// naming it. That block is load-bearing, not decoration.
///
/// **It is the workspace's convention, the _coercion guard_, not a trick local
/// to this macro.** Any macro written here that expands to a
/// `Self::method(self)` forward opens with the same `const _` block, one
/// coercion per forwarded method, because nothing else will catch the missing
/// method inside an external expansion. It stands in for a compile-fail harness
/// such as `trybuild`, which would be a dependency taken for this one lint hole.
///
/// Nothing here is optional: a bundle that wants a different `frame` writes the
/// impl by hand rather than reaching for a macro flag, because at that point the
/// block is no longer the shared one.
///
/// [`HoldsContext`] comes with it, forwarded to the bundle's own `context_mut`,
/// so [`arm_screenshot`] reaches the context the frames are presented through.
/// It is a second trait rather than a `GameGpu` method because the loop's test
/// doubles hold no context — see [`HoldsContext`].
///
/// # The one clause, and why it is not a flag
///
/// [`GameGpu::apply_video`] and [`GameGpu::set_debug_view`] are the methods with
/// a **default**, and the default is the right answer for a bundle that
/// holds no [`ForwardRenderer`](crcbl_render::ForwardRenderer): it says
/// [`Unsupported`](crate::settings::Unsupported) rather than pretending.
/// `crcbl::impl_game_gpu!(Gpu, with_renderer)` is what a bundle that *does* hold
/// one writes, and it forwards the pair to inherent methods of the same names —
/// so the choice is which of two true statements the bundle is making, not which
/// parts of the shared block it would like. A bundle cannot add the pair after
/// the macro has run, because two `impl GameGpu` blocks for one type is not a
/// thing Rust allows; that is the whole reason the clause exists here rather
/// than beside the invocation.
///
/// # Examples
///
/// ```ignore
/// crcbl::impl_game_gpu!(Gpu);                 // no renderer: the defaults answer
/// crcbl::impl_game_gpu!(Gpu, with_renderer);  // plus the `[engine.video]` pair
/// ```
///
/// The example is `ignore` because it needs a `Gpu` with every inherent method. The expansion is exercised by every sample in `apps/`, and its
/// guard by the experiment described above.
#[macro_export]
macro_rules! impl_game_gpu {
    ($gpu:ty) => {
        $crate::__impl_game_gpu!($gpu, {}, {});
    };
    ($gpu:ty, with_renderer $(,)?) => {
        $crate::__impl_game_gpu!(
            $gpu,
            {
                let _: fn(
                    &mut $gpu,
                    &$crate::settings::VideoSettings,
                ) -> ::core::result::Result<(), $crate::settings::Unsupported> =
                    <$gpu>::apply_video;
                let _: fn(
                    &mut $gpu,
                    $crate::render::DebugView,
                ) -> ::core::result::Result<(), $crate::settings::Unsupported> =
                    <$gpu>::set_debug_view;
            },
            {
                fn apply_video(
                    &mut self,
                    video: &$crate::settings::VideoSettings,
                ) -> ::core::result::Result<(), $crate::settings::Unsupported> {
                    Self::apply_video(self, video)
                }

                fn set_debug_view(
                    &mut self,
                    view: $crate::render::DebugView,
                ) -> ::core::result::Result<(), $crate::settings::Unsupported> {
                    Self::set_debug_view(self, view)
                }
            }
        );
    };
}

/// [`impl_game_gpu!`]'s body, with the optional pair's guard coercions and
/// methods handed in as token trees.
///
/// Not called directly. It exists because both of that macro's arms expand to
/// **one** `impl GameGpu` block — Rust allows no second one for a type — so the
/// arms cannot each add a piece; they hand this one the piece to include.
#[doc(hidden)]
#[macro_export]
macro_rules! __impl_game_gpu {
    ($gpu:ty, { $($guard:tt)* }, { $($extra:tt)* }) => {
        // Every forward below is `Self::method(self)`, and if the bundle has no
        // inherent method of that name it resolves to the *trait* method — an
        // infinite recursion rather than a compile error. Written by hand that
        // is caught by `unconditional_recursion`, but **rustc suppresses its
        // lints inside an external macro's expansion**, so moving these blocks
        // into a macro would have removed the only thing catching it.
        //
        // This block is what puts it back. Path syntax only considers a trait's
        // methods when the trait is in scope, and neither trait is imported
        // here, so each coercion resolves to the inherent method alone — a
        // bundle missing one fails to compile, naming it.
        const _: () = {
            $($guard)*
            let _: fn(&$gpu) -> (u32, u32) = <$gpu>::extent;
            let _: fn(
                &mut $gpu,
                (u32, u32),
            ) -> ::core::result::Result<(), $crate::engine::GpuError> = <$gpu>::resize;
            let _: fn(&$gpu) -> &$crate::ui::FontAtlas = <$gpu>::atlas;
            let _: fn(&$gpu) -> &$crate::ui::menu::MenuSkin = <$gpu>::menu_skin;
            let _: fn(&mut $gpu, &mut $crate::ui::draw_list::DrawList) = <$gpu>::take_draw_list;
            let _: fn(&$gpu) -> ::core::option::Option<&$crate::render::FrameTimings> =
                <$gpu>::timings;
            let _: fn(&$gpu) -> $crate::render::FrameCounters = <$gpu>::counters;
            let _: fn(&$gpu) -> &$crate::settings::VideoSettings = <$gpu>::video;
            let _: fn(
                &mut $gpu,
            ) -> ::core::result::Result<
                $crate::engine::FrameOutcome,
                $crate::engine::GpuError,
            > = <$gpu>::frame;
            let _: fn($gpu) -> ::core::result::Result<(), $crate::engine::GpuError> =
                <$gpu>::destroy;
            let _: fn(&mut $gpu) -> &mut $crate::engine::GpuContext = <$gpu>::context_mut;
        };

        impl $crate::engine::HoldsContext for $gpu {
            fn context_mut(&mut self) -> &mut $crate::engine::GpuContext {
                Self::context_mut(self)
            }
        }

        impl $crate::engine::GpuSurface for $gpu {
            fn extent(&self) -> (u32, u32) {
                Self::extent(self)
            }

            fn resize(
                &mut self,
                extent: (u32, u32),
            ) -> ::core::result::Result<(), $crate::engine::GpuError> {
                Self::resize(self, extent)
            }
        }

        impl $crate::engine::GameGpu for $gpu {
            fn atlas(&self) -> &$crate::ui::FontAtlas {
                Self::atlas(self)
            }

            fn menu_skin(&self) -> &$crate::ui::menu::MenuSkin {
                Self::menu_skin(self)
            }

            fn take_draw_list(&mut self, list: &mut $crate::ui::draw_list::DrawList) {
                Self::take_draw_list(self, list);
            }

            fn timings(&self) -> ::core::option::Option<&$crate::render::FrameTimings> {
                Self::timings(self)
            }

            fn counters(&self) -> $crate::render::FrameCounters {
                Self::counters(self)
            }

            fn video(&self) -> &$crate::settings::VideoSettings {
                Self::video(self)
            }

            fn frame(
                &mut self,
            ) -> ::core::result::Result<$crate::engine::FrameOutcome, $crate::engine::GpuError>
            {
                Self::frame(self)
            }

            fn destroy(self) -> ::core::result::Result<(), $crate::engine::GpuError> {
                Self::destroy(self)
            }

            // The same context, for the loop's frame requests: see
            // `GameGpu::presenting_context`.
            fn presenting_context(
                &mut self,
            ) -> ::core::option::Option<&mut $crate::engine::GpuContext> {
                ::core::option::Option::Some(Self::context_mut(self))
            }

            // Every bundle this macro serves holds a context — the guard above
            // insists on `context_mut` — so the swapchain is reachable from
            // here and no sample writes this forward.
            fn set_pacing(
                &mut self,
                pacing: $crate::engine::Pacing,
            ) -> ::core::result::Result<
                $crate::settings::Landed<$crate::engine::Pacing>,
                $crate::settings::Unsupported,
            > {
                ::core::result::Result::Ok(Self::context_mut(self).switch_pacing(pacing))
            }

            $($extra)*
        }
    };
}

/// Declares a bundle's `Pending` type and its two bring-up entry points.
///
/// Expands to the `$pending` struct wrapping a
/// [`PendingGpuContext`], its `poll`, and `open`/`request_open` on `$gpu` — the
/// blocking and non-blocking halves of start-up, both routed through the *same*
/// `$desc`. That last part is the point: the two paths must ask for the same
/// device, or a feature only one of them requested is a bug that appears when
/// the other path runs, which on this project means "in a browser".
///
/// The bundle supplies the two things that are its own:
///
/// * **`$desc`** — a `fn(GpuOptions) -> GpuContextDesc<'static>`, named rather
///   than generated. Generating it would make the label the only knob and would
///   render every sample's "the features I ask for are the engine's own" test
///   vacuous — a check that cannot fail is not a check, so those tests would
///   have to go, and what replaced them would be harder to write than what it
///   replaced. `apps/lantern` could not use a generated one at all: overriding
///   `optional_features` is how it forces a lesser path.
/// * **`from_context`** — an inherent `fn(GpuContext) -> Result<Self,
///   GpuError>` building this game's renderers. Not a trait method, so a bundle
///   without one fails to compile rather than recursing; see
///   [`impl_game_gpu!`] for why that distinction matters here.
///
/// A bundle whose pending state carries more than the context — `apps/lantern`
/// again, which holds its forced path and effect set across the request —
/// writes these out by hand.
///
/// # Examples
///
/// ```ignore
/// crcbl::impl_polled_bundle!(gpu: Gpu, pending: PendingGpu, desc: desc);
/// ```
#[macro_export]
macro_rules! impl_polled_bundle {
    (gpu: $gpu:ty, pending: $pending:ident, desc: $desc:ident $(,)?) => {
        /// A bundle being opened one poll at a time.
        ///
        /// The browser's half of start-up: `requestDevice` is a promise and the
        /// page's own event loop is what resolves it, so a browser that blocked
        /// waiting for a device would deadlock against itself. Poll this once
        /// per `requestAnimationFrame` until it yields.
        #[derive(Debug)]
        pub struct $pending {
            pending: $crate::engine::PendingGpuContext,
        }

        impl $pending {
            /// Advances the open. `Ok(None)` means "not yet, poll again next
            /// frame".
            ///
            /// # Errors
            ///
            /// [`GpuError`](crate::gpu::GpuError) if the device request failed
            /// or a renderer refused the device it produced.
            pub fn poll(
                &mut self,
            ) -> ::core::result::Result<::core::option::Option<$gpu>, $crate::engine::GpuError>
            {
                match self.pending.poll()? {
                    ::core::option::Option::Some(ctx) => {
                        <$gpu>::from_context(ctx).map(::core::option::Option::Some)
                    }
                    ::core::option::Option::None => {
                        ::core::result::Result::Ok(::core::option::Option::None)
                    }
                }
            }
        }

        impl $gpu {
            /// Opens a backend, a surface, a device and a swapchain, and builds
            /// this game's renderers.
            ///
            /// **Blocks**, so this is the native path only; a browser calls
            /// [`request_open`](Self::request_open).
            ///
            /// # Errors
            ///
            /// [`GpuError`](crate::gpu::GpuError) if no backend opened or any
            /// HAL call failed.
            pub fn open<S: $crate::shell::Shell + ?::core::marker::Sized>(
                shell: &S,
                window: $crate::shell::WindowId,
                extent: (u32, u32),
                gpu: $crate::engine::GpuOptions,
            ) -> ::core::result::Result<Self, $crate::engine::GpuError> {
                Self::from_context($crate::engine::GpuContext::open(
                    shell,
                    window,
                    extent,
                    &$desc(gpu),
                )?)
            }

            /// Starts opening the same thing without blocking.
            ///
            /// # Errors
            ///
            /// [`GpuError`](crate::gpu::GpuError) if the registry has no such
            /// backend or the window went away before its surface could be
            /// described. Everything else is reported from `poll`.
            pub fn request_open<S: $crate::shell::Shell + ?::core::marker::Sized>(
                shell: &S,
                window: $crate::shell::WindowId,
                extent: (u32, u32),
                gpu: $crate::engine::GpuOptions,
            ) -> ::core::result::Result<$pending, $crate::engine::GpuError> {
                ::core::result::Result::Ok($pending {
                    pending: $crate::engine::GpuContext::request_open(
                        shell,
                        window,
                        extent,
                        &$desc(gpu),
                    )?,
                })
            }
        }
    };
}
