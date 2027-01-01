//! The window class this backend builds at runtime, window creation, the
//! `CAMetalLayer`, and the borderless round trip.
//!
//! # Decision: an `NSWindow` subclass, because a borderless one cannot take the
//! keyboard
//!
//! `-[NSWindow canBecomeKeyWindow]` returns `NO` for a window whose style mask
//! has neither `NSWindowStyleMaskTitled` nor `NSWindowStyleMaskResizable` — and
//! `NSWindowStyleMaskBorderless` is zero, so a borderless window is exactly that
//! case. A game that went borderless would stop receiving keystrokes, with
//! nothing anywhere reporting why.
//!
//! Overriding it is the documented answer and needs a subclass, which on this
//! runtime means a second `objc_allocateClassPair` beside
//! [`app`](super::app)'s. `canBecomeMainWindow` is overridden with it: *main* is
//! what the menu bar acts on, and a borderless window that is key but not main
//! leaves the previous application's menus on screen.
//!
//! # Decision: borderless is a style swap, and the way back has to be exact
//!
//! The windowing rules (`docs/backends.md`) keep two display modes and drop exclusive
//! fullscreen, and — separately — this backend does **not** use
//! `toggleFullScreen:`. Spaces fullscreen is a third mode with its own
//! animation, its own space, its own `NSWindowDelegate` callbacks and its own
//! ways to fail; what the plan asks for is a frameless window at screen size,
//! which is what this does.
//!
//! So: remember the style mask and the **frame** rectangle, drop to borderless,
//! and `setFrame:` the target screen's own rectangle. The way back restores both,
//! in that order — mask first, because `setFrame:` positions the window for the
//! mask it has and restoring the rectangle under a borderless mask would put a
//! titled window where a frameless one fitted. The desktop's display mode is
//! never touched, which is the whole reason the mode exists.
//!
//! # The ordering rule: style mask, then presentation options, then frame
//!
//! **Changing an application's `NSApplicationPresentationOptions` repositions
//! every window of that application back to its creation frame.** Not the
//! window it is called about — there is no such window, the property is on
//! `NSApplication` — and not "constrains it to the screen": it puts windows back
//! where they were created, origin on the way in and origin *and size* on the
//! way out.
//!
//! That is a fact about AppKit rather than about this codebase, it is documented
//! nowhere Apple publishes, and it cost eight CI round trips to corner. It was
//! measured, on a real runner, by bracketing
//! [`apply_mode`](AppKitShell::apply_mode) statement by statement:
//!
//! ```text
//! after the Borderless arm                 [0,0,1024,768]
//! after size_layer                         [0,0,1024,768]
//! after refresh_presentation (options 0x5) [192,160,1024,768]   ← moved
//!
//! after the Windowed arm                   [192,256,512,416]
//! after size_layer                         [192,256,512,416]
//! after refresh_presentation (options 0x0) [192,160,640,512]    ← moved and resized
//! ```
//!
//! `[192,160,640,512]` is exactly the frame the window was created at. One
//! mechanism, both directions.
//!
//! **There are three positions, not two, and the middle one was paid for
//! separately.** The obvious repair — hoist the options to the very front — put
//! `setPresentationOptions:` before the style mask ever changed, and AppKit
//! raised `NSInvalidArgumentException`. An Objective-C exception unwinding
//! through a Rust frame is undefined behaviour: the process aborted, `SIGTRAP`,
//! with the whole injected-input suite already green behind it and nothing
//! logged after the statement before. **The options are not accepted while the
//! window is still in the style it is leaving.**
//!
//! So the sequence is: **`setStyleMask:`, then `refresh_presentation`, then
//! `setFrame:`.** Both of the first two reposition the window and the third has
//! to survive, which is why the frame is last; the mask is first because the
//! options will not take before it. `apply_mode` hoists both the target mask and
//! the target frame out of what used to be two `match` arms so that this reads
//! as one ordered block — buried in a `match`, the rule was expressible twice
//! and enforceable neither time. The `apply_mode:` readings around each step
//! exist to keep it that way: anything that repositions the window after the
//! frame shows up immediately as a frame that changed after it was set.
//!
//! The value being sent is **not** the thing that raised, and this is provable
//! rather than assumed: [`geometry::presentation_options`] is a `const fn` whose
//! only input is a two-variant enum and whose only outputs are
//! `PRESENTATION_DEFAULT` (`0x0`) and `PRESENTATION_BORDERLESS`
//! (`AutoHideDock | AutoHideMenuBar`, `0x5`). The illegal lone-menu-bar
//! combination this crate warns about cannot be constructed by it at any call
//! site, at any time.
//!
//! Three things follow that are worth knowing before reordering anything else.
//!
//! * The borderless frame is computed from `-[NSScreen frame]` rather than
//!   `visibleFrame`, so it does not depend on what the options do — the ordering
//!   is free.
//! * The effective mode has to be settled before the options, because
//!   `refresh_presentation` decides from it. That is why the target screen is
//!   resolved up front by
//!   [`borderless_target`](AppKitShell::borderless_target) instead of being read
//!   back off the window afterwards.
//! * **The windowed placement has to be captured before all three**, and this is
//!   the trap the fix nearly fell into. The saved mask and frame used to be read
//!   inside the borderless arm, which was safe only because the options were
//!   applied later; moving the options up without moving the capture would have
//!   saved the *creation* frame as the way back and swapped one silent
//!   corruption for another. **Anything that reads the window's current geometry
//!   in this function belongs above the sequence**, not inside it — the mask
//!   changes the frame too, so "before the options" is not far enough.
//!
//! # Decision: `constrainFrameRect:toScreen:` is overridden, because a game says where its window goes
//!
//! `-[NSWindow setFrame:display:]` does not simply apply the rectangle it is
//! given: it passes it through `constrainFrameRect:toScreen:` first, whose
//! default implementation keeps a window's title bar clear of the menu bar and
//! the window itself on a screen. That is right for a document window a person
//! dragged and **wrong for every frame this backend sets**, all of which are
//! computed from an `NSScreen` rectangle that is by construction on that screen:
//! a borderless window is meant to cover the menu bar, and a restored windowed
//! one is meant to land exactly where it was.
//!
//! The default is not merely unhelpful, it is silent — it preserves the size it
//! was given and moves the origin. Overriding it to answer the proposed
//! rectangle unchanged is the documented way out, and the subclass to do it in
//! already exists for `canBecomeKeyWindow`. What that gives up is AppKit's safety
//! net for a frame this backend computed wrongly; what it buys is that a frame
//! this backend computed *correctly* is the frame the window gets.
//!
//! **It was not, however, the cause of the borderless-origin defect** — it was
//! the first of six mechanisms proposed for it and eliminated by measurement,
//! and it is kept because it is right on its own terms rather than because it
//! fixed anything. The others were a corrupted `NSRect` argument, the event
//! pump, a delegate callback, macOS state restoration, and an illegal
//! presentation-options combination. The answer was the ordering rule above, and
//! the `crcbl_core::log::debug!` trail through [`AppKitShell::apply_mode`] and
//! `mode::set_frame` is what eliminated every one of them.
//!
//! Unlike the Win32 backend there is no `WINDOWPLACEMENT` to save: AppKit's
//! zoomed state is a property of the window rather than a rectangle to restore,
//! and `-[NSWindow setFrame:display:]` on a zoomed window un-zooms it in the way
//! the user's next click on the zoom button expects.
//!
//! # Decision: the shell owns the `CAMetalLayer`
//!
//! [`SurfaceTarget::AppKit`](crcbl_core::SurfaceTarget::AppKit) carries a
//! `CAMetalLayer *` and not an `NSView *`, and `crcbl_core::surface` says why in
//! as many words: Metal takes the layer directly and `VK_EXT_metal_surface`
//! takes it through MoltenVK, so **no HAL backend ever has to touch AppKit**.
//! That only works if somebody creates the layer, and that somebody is here.
//!
//! The view is made *layer-hosting* rather than layer-backed, and the two calls
//! go in the order `setLayer:` then `setWantsLayer:YES`. Backwards, AppKit
//! creates its own `CALayer` first and the `CAMetalLayer` set afterwards is
//! replaced — a window that renders nothing, with no error anywhere.

mod class;
mod mode;

pub(super) use class::panel_class;

use class::window_class;
use core::ptr;

use crate::{
    DisplayMode,
    PhysicalSize,
    ShellBackend,
    ShellError,
    SizeConstraints,
    WindowDesc,
};

use super::ffi::{
    self,
    Class,
    Id,
    NSRect,
    NSSize,
    ObjcBool,
    Sel,
};
use super::geometry;
use super::monitors::Screen;
use super::panel::Panel;
use super::shell::{
    AppKitShell,
    AppWindow,
};
use super::view;
use crate::{
    PanelKeyboard,
    PopupInput,
};

/// Lets the desktop show through a window where its frame's alpha is below
/// one: no opaque fill behind the content, no shadow drawn from the opaque
/// outline, and a layer AppKit composites by its alpha.
///
/// # Safety
///
/// `window` must be a live `NSWindow` and `layer` its live `CAMetalLayer`, on
/// the main thread.
unsafe fn make_transparent(window: Id, layer: Id) {
    let Some(color) = ffi::class(c"NSColor") else {
        return;
    };
    // SAFETY: the caller guarantees both objects; `clearColor` is a class
    // accessor answering an autoreleased colour the window retains.
    unsafe {
        ffi::msg_set_bool(window, ffi::sel(c"setOpaque:"), false);
        let clear = ffi::msg(color.cast(), ffi::sel(c"clearColor"));
        ffi::msg1_void(window, ffi::sel(c"setBackgroundColor:"), clear);
        ffi::msg_set_bool(window, ffi::sel(c"setHasShadow:"), false);
        ffi::msg_set_bool(layer, ffi::sel(c"setOpaque:"), false);
    }
}

/// What [`create_native_window`](AppKitShell::create_native_window) builds:
/// an ordinary window, a panel, or a popup at a frame its parent decided.
#[derive(Clone, Copy, Debug)]
pub(super) enum Kind<'a> {
    Window,
    Panel(&'a Panel),
    Popup { frame: NSRect, input: PopupInput },
}

/// The objects one window is made of, and its geometry at creation.
#[derive(Clone, Copy, Debug)]
pub(super) struct Created {
    /// The `NSWindow`.
    pub window: Id,
    /// Its content view, which owns the layer.
    pub view: Id,
    /// The `CAMetalLayer`, which is the whole of
    /// [`SurfaceTarget::AppKit`](crcbl_core::SurfaceTarget::AppKit).
    pub layer: Id,
    /// `backingScaleFactor`, read back rather than assumed.
    pub scale: f64,
    /// The content area in backing pixels, which AppKit already knows.
    pub size: PhysicalSize,
    /// `false` when an exclusive panel shown at creation did not become key;
    /// see [`show_panel`](super::AppKitShell::show_panel).
    pub focus_granted: bool,
}

/// A window's content area, in backing pixels.
///
/// `convertRectToBacking:` rather than the arithmetic in
/// [`geometry::physical_size`], deliberately: it is the API that is correct by
/// construction, and the arithmetic exists beside it so that the *relation* is
/// falsifiable on a machine with no Retina display. The macOS suite asserts the
/// two agree, which is a real cross-check at 2× and a tautology at 1× — see
/// [`AppKitShell`]'s tests, which say so.
///
/// # Safety
///
/// `view` must be a live `NSView`, on the main thread.
pub(super) unsafe fn backing_size(view: Id) -> PhysicalSize {
    // SAFETY: both are `NSView` accessors on a live view; `convertRectToBacking:`
    // takes and returns an `NSRect`.
    let backing = unsafe {
        let bounds = ffi::msg_rect(view, ffi::sel(c"bounds"));
        let convert: unsafe extern "C" fn(Id, Sel, NSRect) -> NSRect = ffi::msg_send_stret();
        convert(view, ffi::sel(c"convertRectToBacking:"), bounds)
    };
    geometry::physical_size(backing.size, 1.0)
}

/// A window's `backingScaleFactor`, or 1.0 if it is not on a screen yet.
///
/// # Safety
///
/// `window` must be a live `NSWindow`, on the main thread.
pub(super) unsafe fn backing_scale(window: Id) -> f64 {
    // SAFETY: an `NSWindow` accessor on a live window.
    geometry::usable_scale(unsafe { ffi::msg_f64(window, ffi::sel(c"backingScaleFactor")) })
}

/// Points the layer at the window's current backing store.
///
/// Called at creation and on every resize and scale change. `contentsScale` is
/// what makes Core Animation treat the drawable as high-resolution; without it a
/// Retina window presents a quarter-resolution image scaled up, which looks like
/// a renderer bug and is not one.
///
/// # Safety
///
/// `layer` must be a live `CAMetalLayer` and `view` its live host, on the main
/// thread.
pub(super) unsafe fn size_layer(layer: Id, view: Id, scale: f64) {
    // SAFETY: a live layer; both are `CAMetalLayer`/`CALayer` setters.
    unsafe {
        ffi::msg_send::<unsafe extern "C" fn(Id, Sel, f64)>()(
            layer,
            ffi::sel(c"setContentsScale:"),
            scale,
        );
        let size = backing_size(view);
        ffi::msg_set_size(
            layer,
            ffi::sel(c"setDrawableSize:"),
            NSSize::new(f64::from(size.width), f64::from(size.height)),
        );
    }
}

/// Applies the seam's size constraints to a window.
///
/// All three go straight across: AppKit's limits are on the **content**
/// rectangle and are in points, which is the seam's own request space. See
/// [`geometry::content_limits`].
///
/// # Safety
///
/// `window` must be a live `NSWindow`, on the main thread.
pub(super) unsafe fn apply_constraints(window: Id, constraints: SizeConstraints) {
    let (min, max) = geometry::content_limits(constraints);
    // SAFETY: three `NSWindow` setters, each taking an `NSSize`.
    unsafe {
        ffi::msg_set_size(window, ffi::sel(c"setContentMinSize:"), min);
        ffi::msg_set_size(window, ffi::sel(c"setContentMaxSize:"), max);
        ffi::msg_set_size(
            window,
            ffi::sel(c"setContentAspectRatio:"),
            geometry::aspect_size(constraints.aspect),
        );
    }
}

/// What [`alloc_window`](AppKitShell::alloc_window) made, and what the view
/// and layer are made from.
struct Framed {
    /// The `NSWindow`.
    window: Id,
    /// `CrcblView`.
    view_class: Class,
    /// `CAMetalLayer`.
    layer_class: Class,
    /// The content rectangle the window was made with.
    content: NSRect,
}

impl AppKitShell {
    /// Creates the window, its layer-hosting view and its `CAMetalLayer`.
    ///
    /// # Errors
    ///
    /// [`ShellError::Connect`] if a class is missing, or
    /// [`ShellError::WindowCreation`] if AppKit refused to make the window or
    /// the view.
    pub(super) fn create_native_window(
        &self,
        desc: &WindowDesc<'_>,
        target: Option<&Screen>,
        kind: Kind<'_>,
    ) -> Result<Created, ShellError> {
        let panel = match kind {
            Kind::Panel(panel) => Some(panel),
            Kind::Window | Kind::Popup { .. } => None,
        };
        let Framed {
            window,
            view_class,
            layer_class,
            content,
        } = Self::alloc_window(desc, target, kind)?;
        // SAFETY: the window `alloc_window` just made, which nothing else holds
        // yet, with the classes it resolved; on the main thread, the only one a
        // shell exists on.
        let (view, layer) = unsafe { Self::host_layer(window, view_class, layer_class, content) }?;
        // SAFETY: that window, which `alloc_window` made of a panel class for a
        // panel or a popup, its content view and the view's layer, on the main
        // thread.
        let scale = unsafe { Self::apply_desc(window, view, layer, desc, panel, kind) }?;
        // SAFETY: a live window of this shell, of the panel class if `panel` is
        // `Some`, on the main thread.
        let focus_granted = unsafe { Self::show_new_window(window, desc, kind, panel) };

        Ok(Created {
            window,
            view,
            layer,
            scale,
            // SAFETY: a live view whose window device exists — `defer: NO`.
            size: unsafe { backing_size(view) },
            focus_granted,
        })
    }

    /// Resolves the classes and the frame, and makes the `NSWindow`.
    fn alloc_window(
        desc: &WindowDesc<'_>,
        target: Option<&Screen>,
        kind: Kind<'_>,
    ) -> Result<Framed, ShellError> {
        let class = match kind {
            Kind::Panel(panel) => panel_class(panel.keyboard != PanelKeyboard::None)?,
            Kind::Popup { input, .. } => panel_class(input == PopupInput::Grab)?,
            Kind::Window => window_class()?,
        };
        // **`CrcblView`, not `NSView`.** A plain view answers `NO` to
        // `acceptsFirstResponder`, implements none of the responder methods
        // input arrives through, and conforms to no text-input protocol — so a
        // window built on one is a window that receives nothing. See
        // [`view`](super::view).
        let view_class = view::view_class()?;
        let Some(layer_class) = ffi::class(c"CAMetalLayer") else {
            return Err(ShellError::Connect {
                backend: ShellBackend::AppKit,
                detail: "the Objective-C runtime has no CAMetalLayer, so this image has no \
                         QuartzCore in it"
                    .to_string(),
            });
        };

        let mask = match kind {
            Kind::Panel(_) | Kind::Popup { .. } => geometry::PANEL_STYLE_MASK,
            Kind::Window => geometry::style_mask(desc.mode, desc.resizable),
        };
        // A borderless window is the screen's size, not the requested one:
        // `WindowDesc::size` is the *windowed* size and is remembered for the
        // trip back. In points, because that is the space `initWithContentRect:`
        // is in — and, on this platform, the seam's logical space too.
        let content = match (kind, desc.mode, target) {
            (Kind::Popup { frame, .. }, _, _) => frame,
            (Kind::Panel(panel), _, Some(screen)) => panel.frame_on(screen),
            (Kind::Window, DisplayMode::Borderless { .. }, Some(screen)) => screen.frame,
            (_, _, Some(screen)) => geometry::centred(screen.visible, geometry::points(desc.size)),
            // No screen to place against — a Mac with no display attached.
            // AppKit puts the window where it likes rather than this backend
            // inventing a desktop layout.
            (_, _, None) => NSRect::new(0.0, 0.0, desc.size.width, desc.size.height),
        };

        // SAFETY: `alloc` then the designated initialiser. `defer: NO` creates
        // the window device now rather than at first display, which is what
        // makes `backingScaleFactor` and the content view's bounds readable
        // before `create_native_window` returns.
        let window = unsafe {
            let allocated = ffi::msg(class, ffi::sel(c"alloc"));
            let init: unsafe extern "C" fn(Id, Sel, NSRect, usize, usize, ObjcBool) -> Id =
                ffi::msg_send();
            init(
                allocated,
                ffi::sel(c"initWithContentRect:styleMask:backing:defer:"),
                content,
                mask,
                ffi::value::BACKING_BUFFERED,
                ffi::NO,
            )
        };
        if window.is_null() {
            return Err(ShellError::WindowCreation(
                "-[NSWindow initWithContentRect:styleMask:backing:defer:] returned nil".to_string(),
            ));
        }

        // **Before anything else that could close it.** `releasedWhenClosed`
        // defaults to `YES` on a programmatically created `NSWindow`, which
        // means `close` releases the object — and this backend holds the pointer
        // afterwards, in `destroy_window` and in `Drop`. Leaving it on is a
        // use-after-free that only fires on the close path.
        // SAFETY: a live window; the setter takes a `BOOL`.
        unsafe { ffi::msg_set_bool(window, ffi::sel(c"setReleasedWhenClosed:"), false) };

        // **A game window has no business in macOS state restoration**, and this
        // is a correctness decision rather than a workaround — it would be right
        // with no bug anywhere near it, on the same footing as overriding
        // `constrainFrameRect:toScreen:` above.
        //
        // `isRestorable` defaults to `YES`, which enrols the window in a feature
        // this backend cannot honour and does not want:
        //
        // * **It promises something the process cannot deliver.** Restoration
        //   works by AppKit re-creating windows at launch through a class named
        //   in `restorationClass`, or by an application delegate answering
        //   `restoreWindowWithIdentifier:state:completionHandler:`. This backend
        //   implements neither, and deliberately does not take the application's
        //   delegate slot at all — see [`app`](super::app). A restorable window
        //   with nothing able to restore it is a flag set to no purpose.
        // * **The placement is the game's, or the player's.** Where a window
        //   opens is a decision the seam hands to
        //   [`WindowDesc`](crate::WindowDesc) and, above that, to a settings
        //   screen. An operating-system feature that silently reinstates a
        //   position from a previous run is a second, invisible source of truth
        //   for the same value, and the two disagree the moment a game remembers
        //   its own.
        // * **It writes saved state to disk**, keyed by the application's
        //   identity, for a process that may be an unbundled binary with no
        //   stable one. Neither the writing nor the identity is something an
        //   engine should acquire as a side effect of opening a window.
        //
        // Whether it is also implicated in the borderless-origin defect is a
        // separate question the next run answers; it is turned off here because
        // it should be off, not because that answer is known.
        //
        // SAFETY: a live window; the setter takes a `BOOL`.
        unsafe { ffi::msg_set_bool(window, ffi::sel(c"setRestorable:"), false) };

        // **Evidence for the open borderless-origin defect**, and the creation
        // half of it. It has already earned its place: with the creation-time
        // `visibleFrame` of `[0, 63, 1024, 674]` in hand,
        // `centred(visible, 640×480)` is x = 192 and y = 63 + (674 − 480)/2 =
        // **160**, which is exactly where a borderless window keeps ending up. So
        // the origin a flip reverts to is precisely this rectangle's, there is no
        // second formula and no rounding, and the arithmetic here is right.
        // Reading the flip-time visible frame instead gives 158.5 and would have
        // sent the next reader looking for a bug in `centred` that is not there.
        //
        // The two properties beside it now **verify the setters above** rather
        // than discovering a default: `isRestorable` should read `false`, and a
        // `frameAutosaveName` of `Some("")` is autosave already off. A
        // `isRestorable true` here would mean `setRestorable:` did not take.
        //
        // SAFETY: a live window; `frame` returns an `NSRect`, `isRestorable`
        // answers `BOOL`, and `frameAutosaveName` an `NSString` the window owns.
        unsafe {
            crcbl_core::log::debug!(
                "create: mode {:?} asked {:?} -> content {content:?}, mask {mask:#x}; screen \
                 frame {:?} visible {:?}; window frame {:?}, isRestorable {}, \
                 frameAutosaveName {:?}",
                desc.mode,
                desc.size,
                target.map(|screen| screen.frame),
                target.map(|screen| screen.visible),
                ffi::msg_rect(window, ffi::sel(c"frame")),
                ffi::msg_bool(window, ffi::sel(c"isRestorable")),
                ffi::string_from_nsstring(ffi::msg(window, ffi::sel(c"frameAutosaveName"))),
            );
        }

        Ok(Framed {
            window,
            view_class,
            layer_class,
            content,
        })
    }

    /// Makes the content view and the layer it hosts, and hands both to the
    /// window.
    ///
    /// # Safety
    ///
    /// `window` must be a live `NSWindow` nothing else holds, which this
    /// releases if it fails; `view_class` an `NSView` subclass and
    /// `layer_class` `CAMetalLayer`; on the main thread.
    unsafe fn host_layer(
        window: Id,
        view_class: Class,
        layer_class: Class,
        content: NSRect,
    ) -> Result<(Id, Id), ShellError> {
        // SAFETY: `alloc` then `initWithFrame:` on `NSView`; the frame is in the
        // window's own coordinates, so the origin is zero whatever the window's
        // screen position is.
        let view = unsafe {
            let allocated = ffi::msg(view_class, ffi::sel(c"alloc"));
            let init: unsafe extern "C" fn(Id, Sel, NSRect) -> Id = ffi::msg_send();
            init(
                allocated,
                ffi::sel(c"initWithFrame:"),
                NSRect::new(0.0, 0.0, content.size.width, content.size.height),
            )
        };
        if view.is_null() {
            // SAFETY: releasing the window the caller handed over, which nothing
            // else holds.
            unsafe { ffi::msg_void(window, ffi::sel(c"release")) };
            return Err(ShellError::WindowCreation(
                "-[NSView initWithFrame:] returned nil".to_string(),
            ));
        }

        // SAFETY: `layer` is a class method returning an autoreleased
        // `CAMetalLayer`; it is retained below because this shell hands the
        // pointer out in `SurfaceTarget::AppKit` and must outlive the pool.
        let layer = unsafe { ffi::msg(layer_class, ffi::sel(c"layer")) };
        if layer.is_null() {
            // SAFETY: releasing the view allocated here and the window the
            // caller handed over.
            unsafe {
                ffi::msg_void(view, ffi::sel(c"release"));
                ffi::msg_void(window, ffi::sel(c"release"));
            }
            return Err(ShellError::WindowCreation(
                "+[CAMetalLayer layer] returned nil".to_string(),
            ));
        }
        // SAFETY: a live autoreleased object; the retain is balanced by the
        // release in `AppKitShell::release_window`.
        unsafe { ffi::msg_void(layer, ffi::sel(c"retain")) };

        // **`setLayer:` then `setWantsLayer:`**, in that order, which is what
        // makes the view layer-*hosting*. Backwards, AppKit creates its own
        // `CALayer` first and replaces ours; see the module docs.
        //
        // SAFETY: a live view and a live layer; both setters take what they are
        // given here.
        unsafe {
            ffi::msg1_void(view, ffi::sel(c"setLayer:"), layer);
            ffi::msg_set_bool(view, ffi::sel(c"setWantsLayer:"), true);
            ffi::msg1_void(window, ffi::sel(c"setContentView:"), view);
            // The window retains the content view, so this shell's own
            // reference from `alloc` is handed over.
            ffi::msg_void(view, ffi::sel(c"release"));
        }

        Ok((view, layer))
    }

    /// Applies the descriptor, and the panel or popup settings, to a new window,
    /// and answers its backing scale.
    ///
    /// # Safety
    ///
    /// `window` must be a live `NSWindow`, of a panel class for a panel or a
    /// popup, `view` its content view and `layer` that view's `CAMetalLayer`,
    /// on the main thread.
    unsafe fn apply_desc(
        window: Id,
        view: Id,
        layer: Id,
        desc: &WindowDesc<'_>,
        panel: Option<&Panel>,
        kind: Kind<'_>,
    ) -> Result<f64, ShellError> {
        // **The switches without which input and drops do not exist**, and none
        // of them is visible to a test that calls a responder method itself —
        // see [`view`](super::view), which is where all five gaps are written
        // out.
        //
        // SAFETY: a live window and its live content view.
        unsafe {
            // Nothing generates `NSEventTypeMouseMoved` for a window that has
            // not asked. Without this, pointer motion with no button held simply
            // does not happen, and `mouseDragged:` covers up the absence for
            // exactly as long as somebody is holding a button.
            ffi::msg_set_bool(window, ffi::sel(c"setAcceptsMouseMovedEvents:"), true);
            // `sendEvent:` delivers key events to the first responder, which is
            // the *window* until something else claims it. Shared with
            // `apply_mode`, which has to do it again after every
            // `setStyleMask:` — see [`focus_content_view`].
            focus_content_view(window);
            // Enter, exit and cursor updates, none of which any other mechanism
            // produces.
            view::add_tracking_area(view);
            // The input method stays out until a text field asks for it, as
            // `Shell::set_text_input` says of every window: keyboard layouts
            // only, so typing and dead keys still commit and a candidate list
            // never opens over a game's keys.
            view::allow_input_methods(view, false);
            // And the drop gate, which is the same shape: **AppKit sends no
            // dragging message at all to a view that has not registered**, so
            // `accept_drops` being off is enforced by the system rather than by
            // this backend refusing an offer it was given. The shell checks the
            // flag again when it translates a drop, because registration is a
            // property of the view and anything in the process could set it.
            if desc.accept_drops {
                view::register_dragged_types(view);
            }
        }

        // SAFETY: an autoreleased `NSString`, valid for this pool.
        if let Some(title) = unsafe { ffi::nsstring(desc.title) } {
            // SAFETY: a live window and a live string, which the window copies.
            unsafe { ffi::msg1_void(window, ffi::sel(c"setTitle:"), title) };
        } else {
            return Err(ShellError::InvalidDescriptor(
                "title contains a NUL byte".to_string(),
            ));
        }

        // SAFETY: a live window.
        unsafe { apply_constraints(window, desc.constraints) };

        if let Some(panel) = panel {
            // SAFETY: a live window of a panel class, on the main thread.
            unsafe { Self::configure_panel(window, panel) };
        }
        if let Kind::Popup { input, .. } = kind {
            // SAFETY: a live window of a panel class, on the main thread.
            unsafe { Self::configure_popup(window, input) };
        }
        if desc.transparent {
            // SAFETY: a live window and its live layer; see `make_transparent`.
            unsafe { make_transparent(window, layer) };
        }

        // SAFETY: a live window; both read.
        let scale = unsafe { backing_scale(window) };
        // SAFETY: a live layer and its live host view.
        unsafe { size_layer(layer, view, scale) };

        Ok(scale)
    }

    /// Shows a new window if the descriptor asks, and answers whether the focus
    /// it asked for was granted.
    ///
    /// # Safety
    ///
    /// `window` must be a live `NSWindow`, a panel of this shell if `panel` is
    /// `Some`, on the main thread.
    unsafe fn show_new_window(
        window: Id,
        desc: &WindowDesc<'_>,
        kind: Kind<'_>,
        panel: Option<&Panel>,
    ) -> bool {
        // A popup is shown by the shell, which makes it its parent's child
        // window as it does.
        let mut focus_granted = true;
        if desc.visible && !matches!(kind, Kind::Popup { .. }) {
            match panel {
                // SAFETY: a live panel of this shell, on the main thread.
                Some(panel) => focus_granted = unsafe { Self::show_panel(window, panel.keyboard) },
                // SAFETY: a live window; `nil` is the documented sender.
                None => unsafe {
                    ffi::msg1_void(window, ffi::sel(c"makeKeyAndOrderFront:"), ptr::null_mut());
                },
            }
        }

        focus_granted
    }
}

/// Gives the window's content view the first responder, and says so if AppKit
/// refuses.
///
/// # Why this is called more than once
///
/// `sendEvent:` delivers key events to the first responder, which is the
/// *window* until something claims it — so a window that is its own first
/// responder swallows every keystroke and hands the view none, with nothing
/// anywhere reporting it. `CrcblView` answers `YES` to `acceptsFirstResponder`
/// precisely so this can succeed.
///
/// Setting it once at creation is not enough: **`setStyleMask:` takes the
/// responder back.** It rebuilds the window's frame view and the content view
/// stops being first responder, which was measured on a runner — `true` before
/// the call and `false` one statement after, on both legs of a mode round trip.
/// A game that pressed F11 therefore went permanently deaf, and it is the exact
/// failure this call is on [`view`]'s list of five switches to prevent.
///
/// # Safety
///
/// `window` must be a live `NSWindow` whose content view is set, on the main
/// thread.
unsafe fn focus_content_view(window: Id) -> bool {
    // SAFETY: a live window; `contentView` answers the view the window owns.
    let view = unsafe { ffi::msg(window, ffi::sel(c"contentView")) };
    // SAFETY: `makeFirstResponder:` takes a responder and answers `BOOL`.
    let taken = unsafe {
        let make: unsafe extern "C" fn(Id, Sel, Id) -> ObjcBool = ffi::msg_send();
        make(window, ffi::sel(c"makeFirstResponder:"), view) != ffi::NO
    };
    if !taken {
        crcbl_core::log::warn!(
            "-[NSWindow makeFirstResponder:] refused the content view; this window will receive \
             no key events"
        );
    }
    taken
}

/// The `AppWindow` fields a configuration is read out of, in one place so the
/// two callers cannot drift.
///
/// # Safety
///
/// The window and view must be live, on the main thread.
pub(super) unsafe fn configuration_of(state: &AppWindow) -> crate::WindowConfiguration {
    crate::WindowConfiguration {
        // SAFETY: a live view of a live window.
        size: unsafe { backing_size(state.view) },
        scale_factor: state.scale,
        mode: state.effective_mode,
    }
}
