//! The window, the device, the camera and the loop that drives the
//! [`Document`].
//!
//! **A hand-written loop, like `apps/bare`'s**, rather than the engine's
//! [`GameLoop`](crcbl::engine::GameLoop): while editing nothing ticks, and the
//! editor has no menu and no HUD, so what the hosted loop would bring is a
//! schedule for things this tool does not have. Play mode is the one thing
//! that ticks, and it is the document's: each frame hands
//! [`Document::advance`] the frame's time, which runs the scene's modules on a
//! fixed step at the world's own rate and does nothing while editing or
//! paused. See [`crate::document`]'s `play` module.
//!
//! # Everything here is a call into [`Document`]
//!
//! A click becomes a ray, the ray becomes [`Document::pick_ray`]; a key becomes
//! an [`EditCommand`], the command becomes [`Document::apply`]; a frame of the
//! panels is [`Panels::frame`]. Nothing in this file writes a component field
//! or lays out a widget, so a scene edit made here is one the CLI and a joined
//! editor have the same command for (`docs/notes/editor.md`, _Shape_) — the
//! headless tests in [`crate::document`] and [`crate::panel`] exercise the same
//! calls with no device at all.
//!
//! # The picture
//!
//! A scene's meshes as their glTF assets, and one
//! [`crcbl::greybox::GREYBOX_CUBE`] per other entity, scaled to its own
//! extents, over [`ForwardRenderer::set_ground_grid`]'s screen-space floor. A
//! renderer holds the geometry it was built with, so a mesh naming an asset it
//! lacks rebuilds it — `meshes`' module docs say why and how. Each selected
//! entity is a [`DebugDraw`](crcbl::render::debug_draw::DebugDraw) box, the
//! primary's in a colour of its own, and the layer is forced on at start-up:
//! `r_debug_draw` is off by default, so an editor that did not switch it on
//! would draw no selection and report nothing wrong.
//!
//! **The picture is drawn into the viewport pane, not the window.** The
//! renderer's camera draws into a graph transient sized to the pane
//! ([`Panels::viewport_extent`]), and the panels' draw list carries a
//! rectangle naming that picture ([`crate::panel::VIEWPORT_TEXTURE`]), which
//! [`UiRenderer::add_passes_with_textures`] samples in the same graph, added
//! after the scene's passes — so the graph draws the scene first and puts the
//! barrier between the two. The window itself is cleared and then covered by
//! the panels and the pane.
//!
//! **The primary camera, not a second view** (`docs/notes/editor.md`, _The
//! viewport, picking and gizmos_). [`ForwardRenderer::create_view`] can render
//! a secondary view to a texture. A renderer always draws its primary camera,
//! though, so a view of its own would leave the primary drawing a picture
//! nobody sees; the editor has one camera, and drawing that camera into a
//! target of the pane's size is the same picture without the wasted frame — a
//! default view draws the primary camera's picture byte for byte, which
//! `forward_e2e`'s `views` suite holds. A second pane would be a `create_view`
//! target sampled the same way.
//!
//! A click is picked through that same camera: the ray goes through the
//! click's position **inside the pane**, against the pane's extent, which is
//! the matrix the picture was drawn with. A click outside the pane's rectangle
//! picks nothing.
//!
//! # Dragging an asset into the scene
//!
//! A press on a mesh asset's row in the asset browser
//! ([`Panels::asset_at`]) starts a drag, and a release over the viewport drops
//! it: the ray through the release pixel — the pick's ray — lands on the first
//! surface it strikes, or else on the ground plane, and
//! [`Document::spawn_mesh`] stands the mesh there as one undoable entry and
//! the editor selects it. A release anywhere else drops nothing. Enter on a
//! focused row ([`crate::panel::PanelFrame::spawn`]) places the asset where the
//! ray through the view's centre meets the ground, which is the same command
//! from the keyboard. Both are refused in play mode, on the status line.
//!
//! # The keyboard is not read here
//!
//! [`crate::keys`] holds it, as an [`ActionMap`] whose reserved `ui` and `text`
//! contexts are pushed from what the panels say about themselves — so the
//! arrows nudge the selection until an outliner row takes focus, and nothing
//! here fires while a field is being typed into.
//!
//! # Unsaved edits are asked about
//!
//! A new scene, an open and the window closing put the unsaved bar up for a
//! dirty document, and nothing else is done until it is answered; a window
//! that goes without asking leaves a recovery copy. `unsaved`'s module docs
//! say which backends hold a close request open and which recover.
//!
//! # A served scene can be joined
//!
//! `--join <IP:PORT>`, or an address typed on Ctrl+O's line, follows a scene
//! `crcbl edit --serve` serves, every edit going to the server rather than
//! into the document; `join`'s module docs say what a joined editor does and
//! does not do.
//!
//! # The scene's files are watched
//!
//! A chunk file another program changes is reloaded into a clean scene as
//! one undoable entry, and asked about on the unsaved bar when the scene has
//! unsaved edits; `watch`'s module docs say when it is held instead.
//!
//! # Recovery copies are offered back
//!
//! At start-up the copies an earlier run left are pruned and the newest
//! offered back on a bar, and a dirty scene is autosaved into the same
//! directory on a timer; `recovery`'s module docs say how.

use std::path::PathBuf;
use std::time::Duration;

use crcbl::core::input::{Modifiers, PointerButton, ScrollDelta};
use crcbl::engine::{
    Clock, ExitReason, Flow, FrameBudget, FrameOutcome, GpuContext, GpuContextDesc, GpuError,
    Handled, LoopError, ModeRequest, PAUSE_KEY, Pending, PointerCapture, RunSummary,
    SettingsSource, open_window, wait_for_configure,
};
use crcbl::hal::{CommandEncoderDesc, ImageUsage};
use crcbl::input::ActionMap;
use crcbl::math::{Vec2, Vec3};
use crcbl::ragdoll::RagdollDesc;
use crcbl::reflect::Value;
use crcbl::render::grid::GridStyle;
use crcbl::render::{
    Aabb, DirectionalLight, ForwardRenderer, OrbitCamera, Projection, RenderGraph,
    TransientImageDesc, TransientPool, UiRenderer, UiTexture, ViewRay,
};
use crcbl::scene::scn::SceneEntityId;
use crcbl::shell::{
    ButtonState, ClipboardContent, ClipboardOffer, DisplayMode, Shell, ShellEvent, WindowDesc,
    WindowId, open,
};
use crcbl::store::settings::SettingsStack;
use crcbl::text_input::TextPump;
use crcbl::ui::tree::{DockLayout, SelectMode};

use crate::args::Options;
use crate::clipboard::{Paste, PasteTarget};
use crate::command::EditCommand;
use crate::document::{
    Document, EditError, HISTORY, HistoryError, Hit, PlayState, RecoveryCopy, lock_scene,
};
use crate::gizmo;
use crate::keys::Action;
use crate::layout;
use crate::panel::{FieldTarget, PanelInput, Panels, RigEdit, Tone, VIEWPORT_TEXTURE};

mod assets;
mod drop;
mod files;
mod gizmos;
mod instances;
mod join;
mod meshes;
mod recovery;
mod rig_history;
mod rig_hold;
mod skins;
mod unsaved;
mod watch;

use instances::Placed;
use meshes::Shelf;
use skins::Skins;

/// How far one arrow key moves the selection, in metres.
///
/// A centimetre, which is the `#[reflect(step)]` [`crate::scene::Block`] carries
/// on its half extents — the step a component says a drag should take. Holding
/// the key repeats, so a coarse move is a held key rather than a second
/// constant.
pub const NUDGE_M: f64 = 0.01;

/// How far one pixel of a right-drag turns the camera, in radians.
///
/// A full turn across about 900 pixels, which is the sensitivity `apps/viewer`
/// settled on for the same gesture.
const ORBIT_RADIANS_PER_PIXEL: f32 = 0.007;

/// How far one wheel detent zooms, in [`OrbitCamera::zoom`]'s units.
const ZOOM_PER_DETENT: f32 = 0.12;

/// How far one pixel of a high-resolution scroll zooms.
const ZOOM_PER_PIXEL: f32 = 0.004;

/// How much air the ground grid is drawn around the scene, as a multiple of its
/// own extent.
const GRID_MARGIN: f32 = 4.0;

/// How far one wheel detent scrolls a panel, in pixels.
///
/// Three rows of `crcbl_ui`'s outliner, which is what a detent moves a list
/// everywhere else and what `crcbl::debug_console::WHEEL_LINES` moves the
/// console's log — the conversion `crcbl_core::input::ScrollDelta` says is the
/// application's, made once here rather than at each reader.
const WHEEL_LINE_PIXELS: f32 = 3.0 * crcbl::ui::tree::OUTLINER_ROW_HEIGHT;

/// What stops a run: the loop's own failures, and — as
/// [`LoopError::Game`] — the one document failure that can end one.
///
/// Only *opening* a document is fatal. An edit the document refuses while the
/// editor is running is logged and the loop continues, because a command
/// naming a field that is not there is a mistake in the editing rather than a
/// failure of the tool.
pub type EditorError = LoopError<EditError>;

/// What a completed run did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    /// The half every binary in this workspace shares.
    pub run: RunSummary,
    /// How many entities the document held.
    pub entities: usize,
    /// How many commands were applied and still stood at exit — the log's
    /// position, not its length, so a run that undid everything reports none.
    pub commands: usize,
}

/// The window, the device, the document, the panels and the camera.
#[derive(Debug)]
pub struct Editor<S: Shell + ?Sized = dyn Shell> {
    shell: Box<S>,
    window: WindowId,
    gpu: GpuContext,
    renderer: ForwardRenderer,
    pool: TransientPool,
    /// One instance per entity, retaining its last published description so
    /// unchanged draws let the renderer settle motion history and reuse shadows.
    instances: Placed,
    /// The assets the renderer was built with — see `meshes`.
    shelf: Shelf,
    /// The posed regions of the shelf's rigs and their pass, built against the
    /// renderer's vertex pool and replaced with it — see `skins`.
    skins: Skins,
    /// The ragdoll falling in the drop preview, if one is — see `drop`.
    dropping: Option<drop::DropPreview>,
    /// The document's [`Document::membership`] and [`Document::measures`] the
    /// shelf was last checked against: a mesh can only want a new asset when
    /// one of them moves.
    shelved: (u64, u64),
    /// How far the ground grid reaches, which a rebuilt renderer is given
    /// again.
    grid_extent: f32,
    document: Document,
    /// The docked outliner and inspector, and the join between what they show
    /// and what the document holds.
    panels: Panels,
    /// The compositor that draws [`Panels::draw_list`] over the scene.
    ui: UiRenderer,
    /// The editor's keyboard; see [`crate::keys`].
    actions: ActionMap,
    /// The typing and the clipboard, for the inspector's text fields.
    text_pump: TextPump,
    /// A paste waiting on the clipboard's answer, and what it is for.
    paste: Paste,
    /// Where the pointer is and whether its button is held.
    ///
    /// **Both halves of what the loop needs**: it carries the position into the
    /// next batch, so a frame whose pump delivers no motion does not forget the
    /// cursor, and it turns the batch's press and release *edges* into the
    /// `down` level a tree wants.
    pointer_state: PointerCapture,
    /// What the shell last stamped on a key event: the chord half
    /// [`crate::keys::actions`] reads, and the modifier an outliner click
    /// selects with.
    modifiers: Modifiers,
    /// The player's settings, and where they came from: what the dock layout is
    /// written to on the way out.
    settings: SettingsStack,
    settings_source: SettingsSource<'static>,
    /// The layout the run opened with, so a run that moved nothing writes
    /// nothing.
    opened_layout: DockLayout,
    /// The clock's total elapsed at the last frame, for this frame's `dt`.
    elapsed: Duration,
    /// How many ticks play mode has run this run, across every play.
    ticks: u64,
    camera: OrbitCamera,
    /// Which drag, if any, the pointer is in the middle of.
    drag: Option<Drag>,
    /// Where a gizmo drag was pressed, while the pointer has been nowhere else:
    /// let go there, it was a click on what the handle stands over — see
    /// `rig_hold`.
    pressed_still: Option<Vec2>,
    /// The mesh asset a press on the asset browser took hold of, dropped
    /// where the button comes up — see the module docs.
    dragged: Option<String>,
    /// Which handles the selection shows: W, E and R choose.
    gizmo_mode: gizmo::Mode,
    gizmo_space: gizmo::Space,
    /// The absolute grid a drag lands on while Ctrl is held, from the player's
    /// settings.
    snap: gizmo::Snap,
    clock_source: Clock,
    budget: FrameBudget,
    events: u64,
    windowed: bool,
    /// What the window title was last set to, so it is only written when it
    /// changes — a title set every frame is a round trip to the window system
    /// for nothing.
    title: String,
    /// The extent the last recorded frame drew the scene at: the viewport
    /// pane's, in window pixels, and the size of the target the pane samples.
    drawn_viewport: Option<(u32, u32)>,
    mode: ModeRequest,
    /// What the unsaved bar is asking about, while it is up — see `unsaved`.
    unsaved: Option<unsaved::Guarded>,
    /// What a Save on the bar goes on with once the save-as it asked for
    /// lands.
    after_save: Option<unsaved::Guarded>,
    /// The asset root `--assets` named, which a scene opened in the run reads
    /// its meshes from too.
    assets: Option<PathBuf>,
    /// Where recovery copies are written, offered back from and pruned in, or
    /// [`None`] for a run that keeps none — see `unsaved` and `recovery`.
    recovery: Option<PathBuf>,
    /// The copies the recovery bar offers, as it lists them — see `recovery`.
    offered: Vec<RecoveryCopy>,
    /// What was offered when Open copy took the bar down to ask about
    /// unsaved edits, until that question ends — see `recovery`.
    held_offer: Vec<RecoveryCopy>,
    /// The autosave into [`recovery`](Self::recovery) — see `recovery`.
    autosave: recovery::Autosave,
    /// Whether the window is to close: set by an answer that lets it, and
    /// carried out before the frame draws.
    closing: bool,
    /// Whether the renderer is to be rebuilt from the document's assets on
    /// the next draw: a document put in place by an open reads them from
    /// another root.
    rebuild_due: bool,
    /// The asset whose ragdoll rig the inspector changed and whose file has
    /// not been written since: written once the pointer lets go, so a drag
    /// writes the file once and not every frame it moves.
    rig_unwritten: Option<String>,
    /// Each rig's edits, stepped by its inspector section's Undo and Redo
    /// apart from the scene's history.
    rig_history: rig_history::RigHistory,
    /// The body or joint of the selected rigged mesh's rig a click took
    /// hold of, which the handles move — see `rig_hold`.
    held: Option<rig_hold::Held>,
    /// The served scene this editor has joined, whose copy is the document,
    /// or [`None`] for a document of its own — see `join`.
    joined: Option<Box<join::Joined>>,
    /// The document's chunk files, watched — see `watch`.
    disk: watch::Disk,
}

/// What a held pointer button is doing: to the camera, or to a gizmo handle.
#[derive(Clone, Debug, PartialEq)]
enum Drag {
    /// Right button: turn the camera around the pivot.
    Orbit,
    /// Middle button: slide the pivot across the view plane.
    Pan,
    /// Left button on a gizmo handle: move, resize or turn the selection
    /// through it — every entity of the group for a translate, which an
    /// empty group never is, and the drag's own entity otherwise.
    Gizmo(gizmo::Drag, gizmo::Group),
    /// Left button on a held rig part's handle: move or resize it in the
    /// rig — see `rig_hold`.
    Rig(gizmo::Drag, rig_hold::RigDrag),
}

impl Editor<dyn Shell> {
    /// Opens the document, a shell, a window and a device.
    ///
    /// # Errors
    ///
    /// [`EditorError`] if any of them refused. A document that will not open is
    /// [`LoopError::Game`] carrying the key it is about, because a scene
    /// directory naming a file that is not there is an ordinary mistake and
    /// wants the message rather than a backtrace.
    pub fn start(options: &Options) -> Result<Self, EditorError> {
        let shell = if options.common.headless {
            open_backend_headless()?
        } else {
            open().map_err(LoopError::NoWindowSystem)?
        };
        Self::with_shell(shell, options)
    }
}

/// The headless shell, opened the way `apps/bare` opens it.
fn open_backend_headless() -> Result<Box<dyn Shell>, EditorError> {
    crcbl::shell::open_backend(crcbl::shell::ShellBackend::Headless).map_err(LoopError::Shell)
}

impl<S: Shell + ?Sized> Editor<S> {
    /// Builds the editor on an already-open shell.
    ///
    /// # Errors
    ///
    /// [`EditorError`] if the document would not open, the window never
    /// configured, or the device would not open.
    ///
    /// # Panics
    ///
    /// If `options` holds a `--set` that [`crate::args::parse`] would have
    /// refused — an `Options` built by hand rather than parsed.
    pub fn with_shell(mut shell: Box<S>, options: &Options) -> Result<Self, EditorError> {
        let mut document = open_document(options)?;
        log_outline(&mut document);
        let refusal = history_refusal(&mut document);

        let mut clock_source = Clock::new(options.common.headless);
        clock_source.set_limit(options.common.limit);
        let window = open_window(
            shell.as_mut(),
            &clock_source,
            &WindowDesc {
                title: &document.title(),
                app_id: APP_ID,
                size: crcbl::engine::requested_window_size(options.common.size),
                mode: options.common.display_mode(),
                ..WindowDesc::default()
            },
        )?;

        let mut events = 0;
        let extent = wait_for_configure(shell.as_mut(), window, &mut |_| events += 1)?;
        let gpu = GpuContext::open(
            shell.as_ref(),
            window,
            extent,
            &GpuContextDesc {
                label: "editor",
                ..GpuContextDesc::from(options.common.gpu())
            },
        )?;

        // **The selection is drawn through the debug-draw layer, which is off
        // by default.** `r_debug_draw` is a console variable a person can turn
        // back off; forcing it on here is what makes an editor that has just
        // started show the box around what was clicked.
        crcbl::render::debug_draw::r_debug_draw
            .set(&crcbl::console::Value::Bool(true))
            .expect("`r_debug_draw` is a writable bool");

        let settings_source = SettingsSource::for_run(options.common.headless);
        // The command line's own launch layers rather than the process's, so
        // an editor built from `Options` — every test here — reads its
        // defaults and its `--set` the way the binary does.
        let launch = options
            .common
            .launch_layers()
            .expect("`parse` checked every --set, and `defaults.toml` is TOML");
        let settings = settings_source.open_editable_with(layout::APP_NAME, &launch);
        let dock = layout::load(&settings).unwrap_or_else(layout::default_layout);

        let mut editor = Self::build(
            shell,
            window,
            gpu,
            document,
            options,
            events,
            clock_source,
            dock,
            settings,
            settings_source,
        )?;
        editor.frame_scene();
        editor.offer_recovery(options.scene.as_deref());
        if let Some(addr) = options.join
            && let Err(error) = editor.join(addr)
        {
            crcbl::log::warn!("editor: {error}");
            editor.panels.set_status(error.to_string(), Tone::Warning);
        }
        if let Some(refusal) = refusal {
            crcbl::log::warn!("editor: {refusal}");
            let opened = editor
                .document
                .origin()
                .map_or_else(String::new, |dir| format!("Opened {}; ", dir.display()));
            editor
                .panels
                .set_status(format!("{opened}{refusal}"), Tone::Warning);
        }
        Ok(editor)
    }

    /// The device-side half of [`with_shell`](Self::with_shell), split out so
    /// the rollback below is written once.
    #[allow(clippy::too_many_arguments)]
    fn build(
        shell: Box<S>,
        window: WindowId,
        gpu: GpuContext,
        mut document: Document,
        options: &Options,
        events: u64,
        clock_source: Clock,
        dock: DockLayout,
        settings: SettingsStack,
        settings_source: SettingsSource<'static>,
    ) -> Result<Self, EditorError> {
        let bounds = scene_bounds(&mut document);
        let grid_extent = grid_extent(&bounds);
        let wanted = document.mesh_assets();
        let (shelf, scene) = Shelf::build(document.assets(), &wanted);
        let (renderer, skins, instances) =
            renderer_for(&gpu, &scene, grid_extent, &mut document, &shelf)?;
        let shelved = (document.membership(), document.measures());
        // Rolled back by hand: this type has no `Drop`, so a `?` would leak
        // the renderer's pipelines rather than release them — `apps/towers`
        // carries the same note.
        let ui = match UiRenderer::new(gpu.device(), gpu.queue(), gpu.format()) {
            Ok(ui) => ui,
            Err(error) => {
                skins.destroy(gpu.device());
                renderer.destroy(gpu.device());
                return Err(GpuError::Hal(error).into());
            }
        };

        let panels = Panels::new(&mut document, dock.clone(), gpu.extent());
        // The clock starts at zero, as `elapsed` does.
        let disk = watch::Disk::new(&document, Duration::ZERO);
        let title = document.title();
        let snap = gizmo::Snap::load(&settings);
        let autosave = recovery::Autosave::load(&settings);
        Ok(Self {
            windowed: !options.common.headless,
            shell,
            window,
            gpu,
            renderer,
            pool: TransientPool::new(),
            instances,
            shelf,
            skins,
            dropping: None,
            shelved,
            grid_extent,
            document,
            panels,
            ui,
            actions: crate::keys::map(),
            text_pump: TextPump::new(),
            paste: Paste::default(),
            pointer_state: PointerCapture::new(),
            modifiers: Modifiers::empty(),
            settings,
            settings_source,
            opened_layout: dock,
            elapsed: Duration::ZERO,
            ticks: 0,
            camera: OrbitCamera::new(bounds.center(), 1.0, Projection::default()),
            drag: None,
            pressed_still: None,
            dragged: None,
            gizmo_mode: gizmo::Mode::default(),
            gizmo_space: gizmo::Space::default(),
            snap,
            clock_source,
            budget: FrameBudget::new(options.common.frame_budget()),
            events,
            title,
            drawn_viewport: None,
            mode: ModeRequest::new(),
            unsaved: None,
            after_save: None,
            assets: options.assets.clone(),
            recovery: unsaved::recovery_base(options),
            offered: Vec::new(),
            held_offer: Vec::new(),
            autosave,
            closing: false,
            rebuild_due: false,
            rig_unwritten: None,
            held: None,
            rig_history: rig_history::RigHistory::default(),
            joined: None,
            disk,
        })
    }

    /// The swapchain's current size.
    #[must_use]
    pub fn extent(&self) -> (u32, u32) {
        self.gpu.extent()
    }

    /// The document being edited.
    #[must_use]
    pub const fn document(&self) -> &Document {
        &self.document
    }

    /// The document being edited, to drive from a test the way the loop drives
    /// it from events.
    pub const fn document_mut(&mut self) -> &mut Document {
        &mut self.document
    }

    /// One turn: pump, read the input, draw, present.
    ///
    /// # Errors
    ///
    /// [`EditorError`] if the shell or the device refused something. An edit
    /// that the document refused is **not** one of them: a command naming a
    /// field that is not there is a mistake in the editing, not a failure of
    /// the run, so it is logged and the loop continues.
    pub fn frame(&mut self) -> Result<Flow, EditorError> {
        if self.budget.is_spent() {
            return Ok(Flow::Stop(ExitReason::FrameBudget));
        }
        // Only up to the frame limiter's next deadline, and not at all without
        // one, as `crcbl::engine::Loop::frame` does: this loop draws every
        // frame, so a fixed idle was paid in full on each of them, because
        // nothing but input ends a Win32 or X11 wait early.
        if self.windowed
            && let Some(idle) = self.clock_source.idle()
        {
            self.shell.wait_events(Some(idle));
        }

        // **Read at the top of the frame, which is last frame's answer**, as
        // the engine loop reads the console's: the panel a person is typing at
        // is the one that was on screen when they typed, and the map's stack
        // was synced from the same answer at the end of the frame before.
        let editing = self.panels.text_editing();
        // An open list reads typed text for its typeahead, as a field does.
        let typing = editing || self.panels.popup_list_open();
        // The clock is advanced although nothing ticks, because it is what
        // paces the loop — see `crate::args::DEFAULT_TICK_HZ`. Its difference
        // is the frame the map and the caret are driven by, so the tick begins
        // once a frame exactly as `crcbl::nav`'s docs ask.
        let elapsed = self.clock_source.advance();
        let dt = elapsed.saturating_sub(self.elapsed);
        self.elapsed = elapsed;
        self.actions.begin_tick(dt.as_secs_f32());

        let mut pending = self.pointer_state.pending();
        let Self {
            shell,
            actions,
            text_pump,
            paste,
            modifiers,
            ..
        } = self;
        shell.pump(&mut |event| {
            // Escape is the engine loop's pause key, which `observe` claims
            // for the hosted loop's pause panel. This loop has none, so the
            // key is the editor's: what backs out of a text field and
            // cancels the unsaved bar.
            let escape = matches!(
                event,
                ShellEvent::Key {
                    key_code: Some(PAUSE_KEY),
                    ..
                }
            );
            if pending.observe(&event) == Handled::Game || escape {
                if let ShellEvent::Key {
                    key_code: Some(key),
                    state,
                    repeat: false,
                    modifiers: held,
                    ..
                } = event
                {
                    *modifiers = held;
                    actions.key_event(key, state == ButtonState::Pressed);
                }
                text_pump.observe(&event, typing);
                paste.observe(&event);
            }
        });
        self.events += pending.count;
        self.mode.check(&*self.shell, self.window);

        if pending.destroyed {
            // Gone without a request, so nothing could be asked.
            self.recover_unsaved();
            return Ok(Flow::Stop(ExitReason::WindowDestroyed));
        }
        if pending.close_requested
            && let Some(flow) = self.close_requested()?
        {
            return Ok(flow);
        }
        if let Some(size) = pending.resized {
            self.gpu.resize((size.width, size.height))?;
        }
        if pending.focus_lost {
            // No platform sends the releases for what was held when focus left,
            // and a map that was never told would nudge for ever.
            crate::keys::release_keys(&mut self.actions);
        }

        // The pointer and the camera are decided against the rectangles the
        // panels were **last** laid out with, which is the same layout the tree
        // resolves this frame's click against — so exactly one of them claims
        // a press. Nothing in the viewport is the pointer's while the unsaved
        // bar asks.
        let in_viewport = self.unsaved.is_none()
            && pending
                .pointer
                .is_some_and(|at| self.panels.in_viewport(at));
        self.drive_camera(&pending, in_viewport);
        if pending.pointer_pressed && in_viewport {
            self.panels.release_keyboard();
            if self.grab_handle(&pending) {
                self.pressed_still = pending.pointer;
            } else {
                self.pick(&pending);
            }
        }
        self.drag_asset(&pending, in_viewport);
        if pending.pointer.is_some() && pending.pointer != self.pressed_still {
            self.pressed_still = None;
        }
        // Taken out while it writes, which borrows the editor whole, and put
        // back unless the button came up.
        match self.drag.take() {
            Some(Drag::Gizmo(drag, group)) => {
                if pending.motion.is_some()
                    && let Some(at) = pending.pointer
                {
                    self.move_handle(&drag, &group, at);
                }
                if pending.pointer_released {
                    self.click_through_handle();
                } else {
                    self.drag = Some(Drag::Gizmo(drag, group));
                }
            }
            Some(Drag::Rig(drag, part)) => {
                if pending.motion.is_some()
                    && let Some(at) = pending.pointer
                {
                    self.move_rig(&drag, &part, at);
                }
                if pending.pointer_released {
                    self.click_through_handle();
                } else {
                    self.drag = Some(Drag::Rig(drag, part));
                }
            }
            other => self.drag = other,
        }

        let mut asked = if self.unsaved.is_some() {
            crate::keys::unsaved(&self.actions)
                .map(Action::Unsaved)
                .into_iter()
                .collect()
        } else {
            crate::keys::actions(&self.actions, self.modifiers, editing)
        };
        // The recovery bar's keys only while it is up and nothing asks over
        // it: under the unsaved bar, Escape is that bar's Cancel.
        let keyed_recovery = if self.unsaved.is_none() && self.panels.recovery().is_some() {
            crate::keys::recovery(&self.actions, editing)
        } else {
            None
        };
        let pointer = self.pointer_state.resolve(&pending);
        let input = PanelInput {
            pointer,
            nav: crcbl::ui_nav::nav_input(&self.actions),
            text: self.text_pump.frame(dt),
            extent: self.extent(),
            select: select_mode(self.modifiers),
            scroll: if in_viewport {
                0.0
            } else {
                wheel_pixels(&pending)
            },
        };
        // The selection's rig, which the inspector edits in place, and the
        // rig going into the frame, which an edit's step back starts from.
        let rigged = self.rigged_selection();
        let (can_undo, can_redo) = rigged.as_deref().map_or((false, false), |asset| {
            (
                self.rig_history.can_undo(asset),
                self.rig_history.can_redo(asset),
            )
        });
        let touching = rigged
            .as_deref()
            .and_then(|asset| self.shelf.rig(asset))
            .map(meshes::Rig::rest_overlaps)
            .unwrap_or_default();
        let desc = rigged
            .as_deref()
            .and_then(|asset| self.shelf.rig_mut(asset))
            .and_then(|rig| rig.desc.as_mut());
        let before = desc.as_deref().cloned();
        let rig = desc.map(|desc| RigEdit {
            desc,
            can_undo,
            can_redo,
            touching,
        });
        let panels = self.panels.frame_with_rig(&mut self.document, input, rig);
        if let (Some(asset), Some(before)) = (rigged, before) {
            if panels.rig_edited {
                self.rig_history.edited(&asset, &before);
                self.rig_edited(asset);
            } else if panels.rig_undo || panels.rig_redo {
                self.step_rig(&asset, &before, panels.rig_undo);
            }
        }
        if !pointer.down {
            self.write_edited_rig();
        }
        asked.extend(panels.unsaved.map(Action::Unsaved));
        asked.extend(panels.toolbar);
        asked.extend(panels.menu);
        let accepted = panels.spawn;
        let added = panels.add;
        self.draw_gizmo(pointer.pos);

        let requests = self.panels.take_clipboard_requests();
        self.text_pump
            .serve(requests, self.shell.as_mut(), self.window);
        self.text_pump.engage(
            self.panels.text_editing_purpose(),
            self.shell.as_mut(),
            self.window,
        );
        // The panels are laid out in the window's device pixels.
        self.text_pump.place(
            self.panels.text_input_area(),
            1.0,
            self.shell.as_mut(),
            self.window,
        );
        self.sync_contexts();

        // Before this frame's actions: the time the frame covers passed before
        // any key in it was read, so the frame that starts play does not tick
        // for time spent editing, and the one that pauses ticks what it played.
        self.ticks += u64::from(self.document.advance(dt));
        // What the game turned down in those ticks: a command sent from the
        // play strip is told here, a frame after it was sent.
        let refusals = self.document.take_play_refusals();
        if !refusals.is_empty() {
            for refusal in &refusals {
                crcbl::log::warn!("editor: the game refused a command — {refusal}");
            }
            self.panels
                .set_status(refused_status(&refusals), Tone::Warning);
        }
        // Before this frame's actions: a click on a toolbar button is what
        // committed a save-as being typed, and the scene it was typed for is
        // the one to save — not the new scene or the played one the button
        // asks for.
        if let Some(text) = panels.save_as {
            self.save_as(&text)?;
        }
        if let Some(text) = panels.open {
            self.open(&text);
        }
        if let Some(answer) = panels.recovery.or(keyed_recovery)
            && let Err(error) = self.answer_recovery(answer)
        {
            crcbl::log::warn!("editor: {error}");
            self.panels.set_status(error.to_string(), Tone::Warning);
        }
        for action in asked {
            self.act(&action);
        }
        self.follow_after_save();
        if let Some(flow) = self.close_if_asked()? {
            return Ok(flow);
        }
        self.tick_autosave();
        if let Some(asset) = accepted {
            self.place_at_centre(&asset);
        }
        if let Some(system) = added {
            self.add_entity(&system);
        }
        if let Some((target, content)) = self.paste.take() {
            self.paste_content(&target, &content);
        }
        // After every action, so a stop of play this frame lets a change
        // held for it in.
        self.follow_disk();
        // After every action, so what they routed goes out this frame.
        self.step_join(pointer.down);
        self.update_title();

        let outcome = self.draw()?;
        self.budget.record(outcome)?;
        Ok(Flow::Continue)
    }

    /// Puts the reserved contexts where this frame's panels say they belong.
    ///
    /// `ui` first and `text` or `list` over it, which is the order the stack
    /// wants, and `ui` comes off only once both have — see
    /// [`crate::keys::push_ui`]. The two are never on together, so whichever
    /// is coming off goes before the other goes on.
    fn sync_contexts(&mut self) {
        let holds = self.panels.holds_keyboard();
        if holds {
            crate::keys::push_ui(&mut self.actions);
        }
        let (editing, listing) = (self.panels.text_editing(), self.panels.popup_list_open());
        let synced = "the editor's map declares both contexts and nothing pushes over them";
        if !editing {
            crcbl::input::text::sync(&mut self.actions, false).expect(synced);
        }
        crcbl::input::list::sync(&mut self.actions, listing).expect(synced);
        if editing {
            crcbl::input::text::sync(&mut self.actions, true).expect(synced);
        }
        if !holds {
            crate::keys::pop_ui(&mut self.actions);
        }
    }

    /// Turns, slides and zooms the camera from this batch's pointer input.
    ///
    /// **A drag only begins inside the viewport**, and the wheel only zooms
    /// there: a right-drag over the inspector is not an orbit, and a wheel over
    /// the outliner scrolls it instead. A drag already under way keeps going
    /// wherever the pointer goes, which is what every turntable does and what
    /// stops an orbit dying at the panel's edge.
    fn drive_camera(&mut self, pending: &Pending, in_viewport: bool) {
        for (button, pressed) in &pending.buttons {
            let drag = match button {
                PointerButton::Right => Some(Drag::Orbit),
                PointerButton::Middle => Some(Drag::Pan),
                _ => None,
            };
            if let Some(drag) = drag {
                self.drag = (*pressed && in_viewport).then_some(drag);
            }
        }

        if let (Some(drag), Some(motion)) = (&self.drag, pending.motion) {
            match drag {
                // Negated on both axes: dragging right turns the scene right,
                // which means swinging the eye left — the grab-and-drag
                // direction `OrbitCamera::pan` documents and the one every
                // turntable in every tool uses.
                Drag::Orbit => self.camera.orbit(
                    -motion.x * ORBIT_RADIANS_PER_PIXEL,
                    -motion.y * ORBIT_RADIANS_PER_PIXEL,
                ),
                Drag::Pan => {
                    // The pane's height, which is what the picture spans.
                    let height = self.panels.viewport_extent().1 as f32;
                    self.camera.pan(-motion.x / height, motion.y / height);
                }
                // Moved by `move_handle` or `move_rig`, which read where the
                // pointer is rather than how far it went.
                Drag::Gizmo(..) | Drag::Rig(..) => {}
            }
        }

        if !in_viewport {
            return;
        }
        for scroll in &pending.scrolls {
            self.camera.zoom(match *scroll {
                ScrollDelta::Lines { y, .. } => y * ZOOM_PER_DETENT,
                #[allow(clippy::cast_possible_truncation)]
                ScrollDelta::Pixels { y, .. } => y as f32 * ZOOM_PER_PIXEL,
            });
        }
    }

    /// Puts a new entity in `system` at its component's `Default` and selects
    /// it, saying on the status line what was added — or why nothing was.
    fn add_entity(&mut self, system: &str) {
        match self.document.add_entity(system) {
            Ok(id) => {
                self.document.select(Some(id));
                self.panels
                    .set_status(format!("Added #{id} in `{system}`"), Tone::Info);
            }
            Err(error) => {
                crcbl::log::warn!("editor: {error}");
                self.panels.set_status(error.to_string(), Tone::Warning);
            }
        }
    }

    /// Selects whatever the left button landed on, alone — or, with Ctrl
    /// held, adds it to the selection or takes it out.
    ///
    /// A Ctrl click on nothing keeps the selection, so a slip between two
    /// entities does not throw away the ones gathered so far. Called only for
    /// a press inside the viewport pane — see [`Editor::frame`]. The ray is
    /// [`ray_at`](Self::ray_at)'s.
    ///
    /// While a scene plays, a click on a spawned entity a play action picks
    /// from — towers' built towers — makes it the runtime pick
    /// ([`Document::set_runtime_pick`]) and selects nothing, and a plain
    /// click on anything else clears that pick: one click, one thing picked.
    ///
    /// A plain click on a drawn joint or body of the lone selected rigged
    /// mesh holds it and selects nothing else, and Shift+click with a body
    /// held pairs another with it — see `rig_hold`.
    fn pick(&mut self, pending: &Pending) {
        let Some(at) = pending.pointer else {
            return;
        };
        let ray = self.ray_at(at);
        if self.modifiers.contains(Modifiers::SHIFT) && self.pair_at(&ray) {
            return;
        }
        if !self.modifiers.contains(Modifiers::CTRL) && self.hold_rig_at(&ray) {
            return;
        }
        let hit = self.document.hit_ray(&ray);
        let spawned = match hit {
            Some(Hit::Spawned(entity)) => Some(entity),
            _ => None,
        };
        let scene = hit.and_then(Hit::scene);
        if self.modifiers.contains(Modifiers::CTRL) {
            if let Some(id) = scene {
                self.document.toggle_selected(id);
            }
            if spawned.is_some() {
                self.document.set_runtime_pick(spawned);
            }
        } else {
            self.document.select(scene);
            self.document.set_runtime_pick(spawned);
        }
    }

    /// The ray through the scene under `at`, a point in window pixels.
    ///
    /// **Through the pane, not the window**: the scene is drawn into a target
    /// of the pane's extent, so the pixel under the cursor is `at` less the
    /// pane's top-left, unprojected against that extent — the matrix the
    /// picture was drawn with. Half a pixel is added, because
    /// [`Camera::ray_through`](crcbl::render::Camera::ray_through) takes a
    /// pixel's top-left corner and a click is about the pixel's middle.
    fn ray_at(&self, at: Vec2) -> ViewRay {
        let (min, _) = self.panels.viewport_pixels();
        self.camera
            .camera()
            .ray_through(at - min + Vec2::splat(0.5), self.panels.viewport_extent())
    }

    /// The pointer at `at`, a point in window pixels, as a gizmo drag reads it:
    /// [`ray_at`](Self::ray_at)'s ray, and the point from the pane's corner.
    fn pointer_at(&self, at: Vec2) -> gizmo::Pointer {
        let (min, _) = self.panels.viewport_pixels();
        gizmo::Pointer {
            ray: self.ray_at(at),
            at: at - min,
        }
    }

    /// Carries out one keyboard action.
    ///
    /// A refusal is logged rather than propagated: nudging with nothing
    /// selected, or saving a document with no directory, are things a person
    /// does and then does differently — not conditions that should end the run.
    ///
    /// **While the unsaved bar asks, only its answer is carried out** — see
    /// `unsaved`. The keyboard asks for nothing else then, and the panels take
    /// no click but the bar's; this is the rule both stand on.
    fn act(&mut self, action: &Action) {
        if self.unsaved.is_some() && !matches!(action, Action::Unsaved(_)) {
            crcbl::log::info!("editor: {action:?} waits for the unsaved bar's answer");
            return;
        }
        if let Some(refusal) = self.refused_while_joined(action) {
            crcbl::log::info!("editor: {refusal}");
            self.panels.set_status(refusal, Tone::Info);
            return;
        }
        let outcome = match action {
            Action::Nudge { axis, sign } => self.nudge(*axis, sign * NUDGE_M),
            Action::Undo => self.document.undo().map(|_| ()),
            Action::Redo => self.document.redo().map(|_| ()),
            Action::Save => self.save(),
            Action::SaveAs => self.begin_save_as(),
            Action::NewScene => self.ask_new_scene(),
            Action::Open => self.begin_open(),
            Action::Unsaved(answer) => self.answer(*answer),
            Action::Frame => {
                self.frame_scene();
                Ok(())
            }
            Action::Delete => self.on_selection(|document, ids| document.delete(ids)),
            Action::Duplicate => self.on_selection(|document, ids| {
                let copies = document.duplicate(ids)?;
                document.set_selection(copies);
                Ok(())
            }),
            Action::Copy => self.copy(),
            Action::Paste => {
                // Decided now, from where the keyboard is as the key goes
                // down: the answer arrives frames later.
                let target = self
                    .panels
                    .field_target()
                    .cloned()
                    .map_or(PasteTarget::Entities, PasteTarget::Field);
                if let Err(error) = self.paste.ask(self.shell.as_mut(), self.window, target) {
                    crcbl::log::warn!("editor: the clipboard refused the paste — {error}");
                }
                Ok(())
            }
            Action::Rename => match self.document.primary() {
                Some(id) => self.panels.begin_rename(&self.document, id),
                None => {
                    self.panels.set_status(RENAME_NOTHING, Tone::Info);
                    Ok(())
                }
            },
            Action::Translate => {
                self.choose_mode(gizmo::Mode::Translate);
                Ok(())
            }
            Action::Scale => {
                self.choose_mode(gizmo::Mode::Scale);
                Ok(())
            }
            Action::Rotate => {
                self.choose_mode(gizmo::Mode::Rotate);
                Ok(())
            }
            Action::ToggleSpace => {
                if matches!(self.drag, Some(Drag::Gizmo(..) | Drag::Rig(..))) {
                    self.drag = None;
                }
                self.gizmo_space = match self.gizmo_space {
                    gizmo::Space::World => gizmo::Space::Local,
                    gizmo::Space::Local => gizmo::Space::World,
                };
                self.choose_mode(self.gizmo_mode);
                Ok(())
            }
            Action::DropRagdoll => {
                self.toggle_drop();
                Ok(())
            }
            Action::WriteRig => {
                self.write_rig();
                Ok(())
            }
            Action::PlayStop => self.play_or_stop(),
            Action::Pause => {
                self.pause_or_resume();
                Ok(())
            }
            Action::PlayAction(index) => {
                self.panels.send_numbered_play(&mut self.document, *index);
                Ok(())
            }
        };
        if let Err(error) = outcome {
            crcbl::log::warn!("editor: {error}");
            self.panels.set_status(error.to_string(), Tone::Warning);
        }
    }

    /// Starts play mode from editing, or stops it and puts the scene back, and
    /// says on the status line which it did.
    fn play_or_stop(&mut self) -> Result<(), EditError> {
        // A drop belongs to the world it fell in, which play and stop swap.
        self.end_drop();
        if self.document.play_state() == PlayState::Editing {
            self.document.play()?;
            let status = self.playing_status();
            self.panels.set_status(status, Tone::Info);
        } else {
            self.document.stop()?;
            self.panels.set_status(STOPPED, Tone::Info);
        }
        Ok(())
    }

    /// Pauses a playing scene or resumes a paused one, and says so — or says
    /// there is nothing to pause while editing.
    fn pause_or_resume(&mut self) {
        match self.document.play_state() {
            PlayState::Editing => self.panels.set_status(NOT_PLAYING, Tone::Info),
            PlayState::Playing => {
                self.document.pause();
                self.panels.set_status(PAUSED, Tone::Info);
            }
            PlayState::Paused => {
                // Resuming takes no snapshot and builds no module, so there is
                // nothing for it to refuse.
                if let Err(error) = self.document.play() {
                    crcbl::log::warn!("editor: {error}");
                    self.panels.set_status(error.to_string(), Tone::Warning);
                    return;
                }
                let status = self.playing_status();
                self.panels.set_status(status, Tone::Info);
            }
        }
    }

    /// What the status line says while the scene plays: which modules run it,
    /// or that none does and only the world's own schedule ticks.
    fn playing_status(&self) -> String {
        let modules = self.document.playing_modules();
        if modules.is_empty() {
            "Playing: no game registers a module for this scene's systems, so only the world \
             ticks. Edits are refused until F5 stops play mode"
                .to_owned()
        } else {
            format!(
                "Playing {}: edits are refused until F5 stops play mode (F6 pauses)",
                modules.join(", ")
            )
        }
    }

    /// Saves the document with its history beside it, then says what the
    /// games it is made for would refuse in it — reported, not refused: see
    /// [`Document::problems`]. A document with no directory to save back to
    /// asks for one instead, as save-as does, and one whose files changed on
    /// disk asks whether to overwrite them (`unsaved`'s module docs).
    fn save(&mut self) -> Result<(), EditError> {
        match self.save_in_place() {
            Err(EditError::NoOrigin) => self.begin_save_as(),
            Err(error) => self.refused_save(error, unsaved::Saving::InPlace),
            Ok(unwritten) => self.report_saved("Saved", unwritten.as_ref()),
        }
    }

    /// [`Document::save_with_history`]: the scene saved into its own
    /// directory with the history beside it, so the `crcbl scene` CLI's undo
    /// walks back what was done here. Hands back why the history was not
    /// written when the scene landed and only the history did not — the
    /// history there is then the one before, bound to bytes the directory no
    /// longer holds, which the next open refuses rather than replays.
    ///
    /// # Errors
    ///
    /// As [`Document::save`], for a scene that did not land.
    fn save_in_place(&mut self) -> Result<Option<HistoryError>, EditError> {
        match self.document.save_with_history() {
            Ok(()) => Ok(None),
            Err(EditError::History(unwritten)) => Ok(Some(unwritten)),
            Err(error) => Err(error),
        }
    }

    /// Says on the status line that the document was saved, opening with
    /// `saved` — then that the history beside it was not written, if
    /// `unwritten` says why, and what the games it is made for would refuse
    /// in it, reported rather than refused: see [`Document::problems`].
    fn report_saved(
        &mut self,
        saved: &str,
        unwritten: Option<&HistoryError>,
    ) -> Result<(), EditError> {
        let saved = match unwritten {
            None => saved.to_owned(),
            Some(error) => {
                crcbl::log::warn!("editor: saved, but its history `{HISTORY}` was not: {error}");
                format!("{saved}, but its undo history `{HISTORY}` was not written: {error}")
            }
        };
        let problems = self.document.problems()?;
        for problem in &problems {
            crcbl::log::warn!("editor: saved, but its game will refuse it: {problem}");
        }
        match problems.as_slice() {
            [] if unwritten.is_some() => self.panels.set_status(saved, Tone::Warning),
            [] => self.panels.set_status(saved, Tone::Info),
            [only] => self.panels.set_status(
                format!("{saved}, but its game will refuse it: {only}"),
                Tone::Warning,
            ),
            [first, rest @ ..] => self.panels.set_status(
                format!(
                    "{saved}, but its game will refuse it: {first}{}",
                    more_in_the_log(rest.len())
                ),
                Tone::Warning,
            ),
        }
        Ok(())
    }

    /// Offers the inspector field the keyboard means to the clipboard, as
    /// plain text — or, with no such field, every selected entity, as the
    /// engine's RON and as text. See [`Panels::field_target`].
    ///
    /// A clipboard that refuses is logged: a backend with none, or a window
    /// system that wants a recent input event first.
    fn copy(&mut self) -> Result<(), EditError> {
        if let Some(field) = self.panels.field_target().cloned() {
            let text = match &field {
                FieldTarget::Component {
                    entity,
                    system,
                    path,
                } => self.document.copy_field(*entity, system, path)?,
                FieldTarget::Environment { path } => self.document.copy_environment_field(path)?,
            };
            self.offer(&[ClipboardOffer::text(&text)]);
            self.panels
                .set_status(format!("Copied `{}`: {text}", field.path()), Tone::Info);
            return Ok(());
        }
        let ids = self.document.selection().to_vec();
        if ids.is_empty() {
            crcbl::log::info!("editor: nothing is selected");
            return Ok(());
        }
        let text = self.document.copy(&ids)?;
        self.offer(&[ClipboardOffer::ron(&text), ClipboardOffer::text(&text)]);
        Ok(())
    }

    /// Hands `offers` to the shell's clipboard, logging a refusal.
    fn offer(&mut self, offers: &[ClipboardOffer<'_>]) {
        if let Err(error) = self.shell.clipboard_offer(self.window, offers) {
            crcbl::log::warn!("editor: the clipboard refused the copy — {error}");
        }
    }

    /// Carries out a paste whose answer arrived: spawns the entities it names
    /// and selects them — the last pasted the primary — or writes its value
    /// into the field it was asked for. A refusal is on the status line, and
    /// changes nothing.
    fn paste_content(&mut self, target: &PasteTarget, content: &ClipboardContent) {
        let Some(text) = content.text() else {
            crcbl::log::info!("editor: the clipboard holds no text to paste");
            return;
        };
        let outcome = match target {
            PasteTarget::Entities => self.document.paste(text).map(|pasted| {
                // A paste of nothing leaves the selection where it was.
                if !pasted.is_empty() {
                    self.document.set_selection(pasted);
                }
            }),
            PasteTarget::Field(FieldTarget::Component {
                entity,
                system,
                path,
            }) => self.document.paste_field(*entity, system, path, text),
            PasteTarget::Field(FieldTarget::Environment { path }) => {
                self.document.paste_environment_field(path, text)
            }
        };
        if let Err(error) = outcome {
            crcbl::log::warn!("editor: {error}");
            self.panels.set_status(error.to_string(), Tone::Warning);
        }
    }

    /// Runs `edit` on every selected entity, or says nothing is selected.
    fn on_selection(
        &mut self,
        edit: impl FnOnce(&mut Document, &[SceneEntityId]) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        let ids = self.document.selection().to_vec();
        if ids.is_empty() {
            crcbl::log::info!("editor: nothing is selected");
            return Ok(());
        }
        edit(&mut self.document, &ids)
    }

    /// Builds and applies the [`EditCommand`] one arrow key means: every
    /// selected entity moved by `delta` along `axis`, as one entry.
    ///
    /// **The command is an offset** ([`EditCommand::OffsetProperty`]), added
    /// to whatever the field holds when it applies, and recorded as the set
    /// of the sum — so the inverse is exact, and two nudges made while
    /// joined before the first comes back move by both (`crcbl::scene_edit`'s
    /// `route` module). It moves the component placing each entity
    /// ([`Document::placing_system`]), as the gizmo does, and passes over one
    /// nothing places, or whose field holds no float.
    fn nudge(&mut self, axis: usize, delta: f64) -> Result<(), EditError> {
        let selection = self.document.selection().to_vec();
        let Some(&primary) = selection.last() else {
            crcbl::log::info!("editor: nothing is selected");
            return Ok(());
        };
        let path = format!("position.{axis}");
        let mut commands = Vec::with_capacity(selection.len());
        for entity in selection {
            let Some(system) = self.document.placing_system(entity) else {
                continue;
            };
            let Value::Float(_) = self.document.read(entity, &system, &path)? else {
                crcbl::log::warn!("editor: {path} of #{entity} is not a number");
                continue;
            };
            commands.push(EditCommand::OffsetProperty {
                entity,
                system,
                path: path.clone(),
                by: Value::Float(delta),
            });
        }
        if commands.is_empty() {
            self.panels.set_status(
                format!("#{primary} is not a thing in space, so nothing moves it"),
                Tone::Info,
            );
            return Ok(());
        }
        self.document.apply(EditCommand::one_or_batch(commands))
    }

    /// Puts the whole scene back in view of the pane, at the angle the camera
    /// is already looking from.
    fn frame_scene(&mut self) {
        let extent = self.panels.viewport_extent();
        let bounds = scene_bounds(&mut self.document);
        self.camera.frame(bounds, extent.0 as f32 / extent.1 as f32);
    }

    /// Writes the document's title into the window, if it has changed — for
    /// a joined scene, the address it is served at in place of the unsaved
    /// marker, since the server saves it.
    fn update_title(&mut self) {
        let title = match self.joined_addr() {
            Some(addr) => format!("{} — joined {addr} — crcbl editor", self.document.name()),
            None => self.document.title(),
        };
        if title == self.title {
            return;
        }
        if let Err(error) = self.shell.set_title(self.window, &title) {
            crcbl::log::warn!("editor: the window would not take a title: {error}");
        }
        self.title = title;
    }

    /// Starts the drop preview on the primary selection, if it is a rigged
    /// mesh — into play itself while the scene plays — or stops the one
    /// running — see `drop`.
    fn toggle_drop(&mut self) {
        if self.end_drop() {
            return;
        }
        let Some(id) = self.document.primary() else {
            return;
        };
        let Some(mesh) = self.document.mesh(id) else {
            return;
        };
        let (asset, origin) = (mesh.asset.clone(), instances::origin_of(mesh));
        if self.document.play_state() != PlayState::Editing {
            let Some(rig) = self.shelf.rig(&asset) else {
                return;
            };
            match drop::DropPreview::start_in_play(id, &asset, rig, origin, &mut self.document) {
                Ok(dropping) => self.dropping = Some(dropping),
                Err(why) => self.panels.set_status(why, Tone::Warning),
            }
            return;
        }
        let solids = drop::solids(&mut self.document, id);
        if let Some(rig) = self.shelf.rig(&asset) {
            self.dropping = drop::DropPreview::start(id, &asset, rig, origin, &solids);
        }
    }

    /// Ends the drop running, if one is, and whether one was.
    fn end_drop(&mut self) -> bool {
        let Some(dropping) = self.dropping.take() else {
            return false;
        };
        dropping.end(&mut self.document);
        self.skins.preview(None);
        true
    }

    /// Writes the primary selection's ragdoll rig beside its asset as
    /// `<asset>.ragdoll.ron` — the fitted one, as a file to author from — and
    /// says so on the status line. Refused, by name, for a selection that is
    /// not a rigged mesh, an asset whose directory is not known, and an asset
    /// that already has a rig file: an authored rig is never overwritten.
    fn write_rig(&mut self) {
        let outcome = self.try_write_rig();
        let (text, tone) = match outcome {
            Ok(path) => (format!("Wrote {}", path.display()), Tone::Info),
            Err(why) => (why, Tone::Warning),
        };
        self.panels.set_status(text, tone);
    }

    /// [`write_rig`](Self::write_rig)'s work, the path written or why not.
    fn try_write_rig(&mut self) -> Result<std::path::PathBuf, String> {
        let asset = self
            .document
            .primary()
            .and_then(|id| self.document.mesh(id))
            .map(|mesh| mesh.asset.clone())
            .ok_or("Select a rigged mesh to write its rig")?;
        let path = self.rig_path(&asset)?;
        if path.exists() {
            return Err(format!(
                "{} is already authored; it is left alone",
                path.display()
            ));
        }
        // Nothing was there, so no comment was lost.
        self.write_rig_file(&asset, &path)?;
        // The next draw reads it back as the authored rig.
        self.rebuild_due = true;
        Ok(path)
    }

    /// The asset of the primary selection's mesh, if it is a rigged one.
    fn rigged_selection(&mut self) -> Option<String> {
        let id = self.document.primary()?;
        let asset = &self.document.mesh(id)?.asset;
        self.shelf.rig(asset).is_some().then(|| asset.clone())
    }

    /// The bodies of the lone selected rigged mesh whose pair's line or
    /// drop-down option in the inspector the pointer is over, by their place in its rig. Empty for
    /// any other selection, whose bodies the inspector's rig is not alone in.
    fn hovered_pair_bodies(&mut self) -> Vec<usize> {
        let Some((a, b)) = self.panels.rig_hovered_pair() else {
            return Vec::new();
        };
        let &[id] = self.document.selection() else {
            return Vec::new();
        };
        self.document
            .mesh(id)
            .and_then(|mesh| self.shelf.rig(&mesh.asset))
            .map(|rig| rig.bodies_on((a, b)))
            .unwrap_or_default()
    }

    /// Where `asset`'s rig file goes: beside it, under the editor's asset
    /// directory or else the scene's own.
    fn rig_path(&self, asset: &str) -> Result<std::path::PathBuf, String> {
        let root = self
            .assets
            .clone()
            .or_else(|| {
                self.document
                    .derived_asset_root()
                    .map(std::path::Path::to_path_buf)
            })
            .ok_or("This scene's assets are not in a directory to write to")?;
        Ok(root.join(format!("{asset}{}", meshes::RAGDOLL_SUFFIX)))
    }

    /// Writes `asset`'s rig as its file spells it to `path`, over whatever is
    /// there, and says whether what was there held a comment: the file is
    /// written whole from the rig, which keeps none.
    fn write_rig_file(&self, asset: &str, path: &std::path::Path) -> Result<bool, String> {
        let desc = self
            .shelf
            .rig(asset)
            .ok_or_else(|| format!("`{asset}` has no skin to rig"))?
            .desc
            .as_ref()
            .ok_or_else(|| format!("`{asset}` has no ragdoll rig to write"))?;
        let held_comments =
            std::fs::read_to_string(path).is_ok_and(|text| meshes::holds_comment(&text));
        std::fs::write(path, desc.to_ron())
            .map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(held_comments)
    }

    /// Resolves `asset`'s rig again after the inspector changed it, so the
    /// viewport and the next drop show the change, and marks its file to be
    /// written. A change the rig cannot take is reported on the status line,
    /// the last rig that resolved stays drawn, and nothing is written until a
    /// change that resolves: the file always holds a rig that resolves.
    fn rig_edited(&mut self, asset: String) {
        let Some(rig) = self.shelf.rig_mut(&asset) else {
            return;
        };
        match rig.resolve() {
            Ok(()) => self.rig_unwritten = Some(asset),
            Err(why) => {
                self.rig_unwritten = None;
                self.panels.set_status(
                    format!("`{asset}`'s rig cannot take that: {why}"),
                    Tone::Warning,
                );
            }
        }
    }

    /// Writes the rig the inspector changed, if one waits to be — see
    /// [`rig_unwritten`](Self::rig_unwritten) — and says so on the status
    /// line.
    fn write_edited_rig(&mut self) {
        let Some(asset) = self.rig_unwritten.take() else {
            return;
        };
        let outcome = self.rig_path(&asset).and_then(|path| {
            let lost = self.write_rig_file(&asset, &path)?;
            Ok((path, lost))
        });
        let (text, tone) = match outcome {
            Ok((path, lost)) => {
                self.rig_history.written(&asset);
                wrote(format!("Wrote {}", path.display()), lost)
            }
            Err(why) => (why, Tone::Warning),
        };
        self.panels.set_status(text, tone);
    }

    /// Steps `asset`'s rig back (`undo`) or forward through its history from
    /// `present`, the rig going into this frame: the step is put in place,
    /// resolved — it was written once, so it resolves — and written, and the
    /// status line says which step was taken.
    fn step_rig(&mut self, asset: &str, present: &RagdollDesc, undo: bool) {
        let step = if undo {
            self.rig_history.undo(asset, present)
        } else {
            self.rig_history.redo(asset, present)
        };
        let Some(step) = step else {
            return;
        };
        let Some(rig) = self.shelf.rig_mut(asset) else {
            return;
        };
        rig.desc = Some(step);
        let outcome = rig.resolve().and_then(|()| {
            let path = self.rig_path(asset)?;
            let lost = self.write_rig_file(asset, &path)?;
            Ok((path, lost))
        });
        self.rig_unwritten = None;
        let (text, tone) = match outcome {
            Ok((path, lost)) => {
                let done = if undo { "Undid" } else { "Redid" };
                wrote(format!("{done} a rig edit; wrote {}", path.display()), lost)
            }
            Err(why) => (why, Tone::Warning),
        };
        self.panels.set_status(text, tone);
    }

    /// Steps the drop preview a frame and poses its region, or ends it when
    /// its entity is gone or no longer a mesh of a rigged asset.
    fn advance_drop(&mut self) {
        let Some(dropping) = self.dropping.as_mut() else {
            self.skins.preview(None);
            return;
        };
        let still = self
            .document
            .mesh(dropping.id())
            .is_some_and(|mesh| mesh.asset == dropping.asset());
        let Some(rig) = still.then(|| self.shelf.rig(dropping.asset())).flatten() else {
            self.end_drop();
            return;
        };
        if !dropping.step(rig, &mut self.document) {
            self.dropping = None;
            self.skins.preview(None);
            return;
        }
        self.skins
            .preview(Some((dropping.id(), dropping.asset(), dropping.palette())));
    }

    /// The selection's ragdoll bodies and joints at rest, each with the colour
    /// the viewport draws it in: the held part in [`PRIMARY_COLOR`], the two
    /// bodies of the pair the pointer is over in [`PAIR_COLOR`], and the rest
    /// in [`RAGDOLL_COLOR`] and [`JOINT_COLOR`].
    fn rig_parts(&mut self) -> (Vec<RigBody>, Vec<(crcbl::phys::Transform, [f32; 4])>) {
        // A part is held only on a lone selection, so its index is its place
        // in the selection's bodies or joints.
        let held = self.held_part().map(|(part, _)| part);
        let paired = self.hovered_pair_bodies();
        let bodies = selected_ragdoll_bodies(&mut self.document, &self.shelf)
            .into_iter()
            .enumerate()
            .map(|(index, (shape, at))| {
                let color = if held == Some(rig_hold::Part::Body(index)) {
                    PRIMARY_COLOR
                } else if paired.contains(&index) {
                    PAIR_COLOR
                } else {
                    RAGDOLL_COLOR
                };
                (shape, at, color)
            })
            .collect();
        let joints = selected_ragdoll_joints(&mut self.document, &self.shelf)
            .into_iter()
            .enumerate()
            .map(|(index, at)| {
                let color = if held == Some(rig_hold::Part::Joint(index)) {
                    PRIMARY_COLOR
                } else {
                    JOINT_COLOR
                };
                (at, color)
            })
            .collect();
        (bodies, joints)
    }

    /// Records and submits one frame.
    fn draw(&mut self) -> Result<FrameOutcome, EditorError> {
        let Some(acquired) = self.gpu.acquire()? else {
            return Ok(FrameOutcome::Reconfigured);
        };
        let extent = acquired.extent;

        self.shelve()?;
        self.advance_drop();
        self.instances
            .update(
                &mut self.renderer,
                &mut self.document,
                &self.shelf,
                &self.skins,
            )
            .map_err(|error| GpuError::pools("the editor's entities", &error))?;
        if let Some(corners) = self.asset_preview() {
            self.renderer
                .debug_draw()
                .box_edges(&corners, PRIMARY_COLOR);
        }
        for (corners, color) in selection_boxes(&mut self.document) {
            self.renderer.debug_draw().box_edges(&corners, color);
        }
        for (from, to) in selected_bones(&mut self.document, &self.shelf) {
            self.renderer.debug_draw().line(from, to, BONE_COLOR);
        }
        let (bodies, joints) = self.rig_parts();
        for (shape, at, color) in bodies {
            draw_body(self.renderer.debug_draw(), shape, &at, color);
        }
        for (at, color) in joints {
            draw_joint(self.renderer.debug_draw(), &at, color);
        }
        for (from, to, color) in drop_lines(self.dropping.as_ref(), &mut self.document, &self.shelf)
        {
            self.renderer.debug_draw().line(from, to, color);
        }

        // The scene is drawn at the pane's extent — as the panels last laid it
        // out, which is the rectangle this frame's draw list samples it into.
        let viewport = self.panels.viewport_extent();
        let camera = self.camera.camera();
        // The skinned entry point re-points every skinned instance at the half
        // of its region this frame's dispatch fills; the plain one would leave
        // them on the frame before.
        match self.skins.frame() {
            Some((skinning, ranges)) => self
                .renderer
                .begin_skinned_frame(
                    self.gpu.device(),
                    skinning,
                    &ranges,
                    &camera,
                    &sun(),
                    viewport,
                )
                .map_err(|error| GpuError::Hal(skins::hal_error(error)))?,
            None => self
                .renderer
                .begin_frame(self.gpu.device(), &camera, &sun(), viewport)
                .map_err(GpuError::Hal)?,
        }
        // 1.0, because every size in the draw list is already this frame's
        // pixels: the tree was laid out against `extent` and a second
        // multiplier is a second thing that can disagree with it.
        self.ui
            .begin_frame(
                self.gpu.device(),
                self.panels.draw_list(),
                self.panels.atlas(),
                1.0,
            )
            .map_err(GpuError::Hal)?;

        let format = self.gpu.format();
        let compiled = {
            let mut graph = RenderGraph::new(self.gpu.queue());
            let target = graph.import_image(
                "swapchain",
                ForwardRenderer::present_target(acquired.image, acquired.view, format, extent),
            );
            // A transient, so a pane that changes size is a target of the new
            // size on the next frame and the old one is retired by the pool
            // once no frame asks for it.
            let scene = graph.create_image(
                "editor viewport",
                TransientImageDesc::new(
                    viewport,
                    format,
                    ImageUsage::COLOR_ATTACHMENT | ImageUsage::SAMPLED,
                ),
            );
            let _hdr = match self.skins.skinning() {
                Some(skinning) => self
                    .renderer
                    .add_skinned_passes(&mut graph, &self.pool, scene, viewport, skinning),
                None => self
                    .renderer
                    .add_passes(&mut graph, &self.pool, scene, viewport),
            };
            // Nothing else covers the whole window any more: the panels and
            // the pane do, and whatever the dock leaves between them is this.
            graph
                .add_render_pass("editor background")
                .clear_color(target, BACKGROUND)
                .execute(|_| {});
            // The panels, and the pane sampling the scene the passes above
            // drew — declared as a read, so the graph puts the barrier
            // between the two.
            self.ui.add_passes_with_textures(
                &mut graph,
                target,
                extent,
                &[UiTexture {
                    id: VIEWPORT_TEXTURE,
                    image: scene,
                }],
            );
            graph.compile(&self.pool).map_err(GpuError::Graph)?
        };

        let mut encoder = self
            .gpu
            .device()
            .create_command_encoder(&CommandEncoderDesc {
                label: Some("editor frame"),
                queue: self.gpu.queue(),
            });
        compiled
            .execute(self.gpu.device(), &mut self.pool, encoder.as_mut(), None)
            .map_err(GpuError::Graph)?;
        let command_buffer = encoder.finish().map_err(GpuError::Hal)?;
        let outcome = self.gpu.submit_and_present(&acquired, command_buffer)?;
        self.pool.retire_unused(self.gpu.device());
        self.drawn_viewport = Some(viewport);
        Ok(outcome)
    }

    /// Rebuilds the renderer around the shelf it has and every asset the
    /// document's meshes now name, when they name one it lacks — see `meshes`
    /// — or around those assets alone when a rebuild is due because the
    /// document was replaced.
    ///
    /// The rebuild is [`rebuild`](Self::rebuild)'s.
    ///
    /// # Errors
    ///
    /// [`EditorError`] if the device would not drain, or refused the new
    /// renderer, its grid or an instance.
    fn shelve(&mut self) -> Result<(), EditorError> {
        let seen = (self.document.membership(), self.document.measures());
        if std::mem::take(&mut self.rebuild_due) {
            self.shelved = seen;
            let wanted = self.document.mesh_assets();
            return self.rebuild(&wanted);
        }
        if seen == self.shelved {
            return Ok(());
        }
        self.shelved = seen;
        let wanted = self.document.mesh_assets();
        if self.shelf.holds(&wanted) {
            return Ok(());
        }
        let assets = self.shelf.assets().union(&wanted).cloned().collect();
        self.rebuild(&assets)
    }

    /// Puts a renderer holding `assets`, read through the document's asset
    /// source, in place of the one drawing now, with every entity of the
    /// document placed in it.
    ///
    /// The device is drained first, because a renderer is destroyed idle; the
    /// old renderer stays in place if the new one is refused.
    ///
    /// # Errors
    ///
    /// As [`shelve`](Self::shelve).
    fn rebuild(&mut self, assets: &std::collections::BTreeSet<String>) -> Result<(), EditorError> {
        let (shelf, scene) = Shelf::build(self.document.assets(), assets);
        let (renderer, skins, instances) = renderer_for(
            &self.gpu,
            &scene,
            self.grid_extent,
            &mut self.document,
            &shelf,
        )?;
        self.gpu.drain()?;
        std::mem::replace(&mut self.skins, skins).destroy(self.gpu.device());
        let previous = std::mem::replace(&mut self.renderer, renderer);
        previous.destroy(self.gpu.device());
        self.instances = instances;
        self.shelf = shelf;
        Ok(())
    }

    /// Writes the dock layout back, if this run moved it.
    ///
    /// **A run that moved nothing writes nothing**, so a person who only looked
    /// at a scene does not get their settings file rewritten; and a headless
    /// run writes nothing whatever it moved, because
    /// [`SettingsSource::for_run`] hands one no file to write to. A refusal is
    /// a warning rather than a failed exit: nobody pressed Save, and an editor
    /// that would not close because `~/.config` is read-only would be worse
    /// than one that forgets where its panels were.
    fn save_layout(&mut self) {
        if self.panels.layout() == &self.opened_layout {
            return;
        }
        if let Err(error) = layout::store(&mut self.settings, self.panels.layout()) {
            crcbl::log::warn!("editor: the layout could not be recorded: {error}");
            return;
        }
        match self.settings_source.save(layout::APP_NAME, &self.settings) {
            Ok(true) => crcbl::log::info!("editor: the panel layout was saved"),
            Ok(false) => {}
            Err(error) => crcbl::log::warn!("editor: the layout could not be saved: {error}"),
        }
    }

    /// Releases everything, in dependency order.
    ///
    /// # Errors
    ///
    /// [`EditorError`] if any of it refused. All of it is attempted regardless,
    /// because a leaked device is worse than a lost error — and the windowed
    /// harness fails a run that destroys a device with objects still alive.
    pub fn finish(mut self, exit: ExitReason) -> Result<Summary, EditorError> {
        let summary = Summary {
            run: RunSummary {
                backend: self.shell.backend(),
                frames: self.budget.presented(),
                ticks: self.ticks,
                events: self.events,
                extent: self.gpu.extent(),
                exit,
                // Running only while play mode plays; see the module docs.
                paused: self.document.play_state() != PlayState::Playing,
                mode: self.mode.mode_at_exit(&*self.shell, self.window),
            },
            entities: self.document.entity_count(),
            commands: self.document.log().position(),
        };
        self.save_layout();
        let gpu_result = self.gpu.drain().and_then(|()| {
            self.pool.destroy(self.gpu.device());
            std::mem::take(&mut self.skins).destroy(self.gpu.device());
            self.renderer.destroy(self.gpu.device());
            self.ui.destroy(self.gpu.device());
            self.gpu.destroy()
        });
        let shell_result = if exit.window_survives() {
            self.shell.destroy_window(self.window)
        } else {
            Ok(())
        };
        gpu_result?;
        shell_result?;
        Ok(summary)
    }
}

/// What the status line puts before the reason a playing game turned a
/// command down.
const REFUSED: &str = "Refused: ";

/// Between two refusals of one frame on the status line.
const REFUSAL_SEPARATOR: &str = "; ";

/// How many of one frame's refusals the status line names before it counts
/// the rest: enough that the usual one or two are each told, few enough that
/// a burst stays one readable line.
const REFUSALS_SHOWN: usize = 3;

/// The status line after a rig file was written, `done` saying what was
/// done: a warning when the file it replaced held a comment (`lost`), which
/// the write did not keep.
fn wrote(done: String, lost: bool) -> (String, Tone) {
    if lost {
        (
            format!("{done}; the comments it held are gone, as the rig is written whole"),
            Tone::Warning,
        )
    } else {
        (done, Tone::Info)
    }
}

/// What the status line says for the refusals one frame's ticks brought, in
/// the order the game made them: the first [`REFUSALS_SHOWN`] reasons after
/// [`REFUSED`], so two commands turned down in one frame are both told rather
/// than the older dropped — and past those, how many more the log holds,
/// since every one is logged.
fn refused_status(refusals: &[String]) -> String {
    let shown = refusals.len().min(REFUSALS_SHOWN);
    let line = format!("{REFUSED}{}", refusals[..shown].join(REFUSAL_SEPARATOR));
    match refusals.len() - shown {
        0 => line,
        hidden => format!("{line}{}", more_in_the_log(hidden)),
    }
}

/// What a status line naming only the first of several things ends with:
/// how many more `hidden` the log holds.
fn more_in_the_log(hidden: usize) -> String {
    format!(" (and {hidden} more in the log)")
}

/// What the status line says once play mode has stopped.
const STOPPED: &str = "Stopped: the scene is back as it was when play began";

/// What the status line says when a rename is asked for with nothing selected.
const RENAME_NOTHING: &str = "Rename: select an entity to name it";

/// What the status line says once play mode is paused.
const PAUSED: &str = "Paused: F6 resumes, F5 stops and puts the scene back";

/// What the status line says when pause is asked for while editing.
const NOT_PLAYING: &str = "Not playing: F5 starts play mode";

/// The app id the window system matches this tool to its `.desktop` file by.
const APP_ID: &str = "sh.kryptic.crcbl.editor";

/// What the window is cleared to under the panels: the panels' own
/// background, so a gap the dock leaves reads as part of them.
const BACKGROUND: [f32; 4] = [0.078, 0.09, 0.114, 1.0];

/// The colour the primary selected entity's box is drawn in: a warm amber,
/// which is legible against the greybox grey in both the lit and the shadowed
/// half.
const PRIMARY_COLOR: [f32; 4] = [1.0, 0.72, 0.2, 1.0];

/// The colour every other selected entity's box is drawn in: a pale blue,
/// legible against the same grey and never mistaken for the primary's amber.
const SELECTED_COLOR: [f32; 4] = [0.55, 0.78, 1.0, 1.0];

/// The colour the play's runtime pick is outlined in: a green, legible
/// against the same grey and apart from both selection colours, since a pick
/// can stand beside a selection.
const PICKED_COLOR: [f32; 4] = [0.45, 0.95, 0.55, 1.0];

/// The colour a selected rig's bones are drawn in: magenta, which no other
/// overlay uses and the greybox grey never resembles.
const BONE_COLOR: [f32; 4] = [0.95, 0.35, 0.85, 1.0];

/// The colour a selected rig's ragdoll bodies are drawn in: a dimmer violet
/// than the bones, so the skeleton reads through the bodies around it.
const RAGDOLL_COLOR: [f32; 4] = [0.6, 0.45, 0.95, 1.0];

/// The colour a selected rig's joints are drawn in: the bones' magenta, since
/// a joint sits on its child bone's origin, where the bones meet.
const JOINT_COLOR: [f32; 4] = BONE_COLOR;

/// The colour a ragdoll joint's soft bounds are drawn in, where it starts to
/// meet resistance: a coral, apart from the joints' magenta and the primary
/// selection's amber, so the free range reads inside the hard limits drawn
/// around it.
const SOFT_LIMIT_COLOR: [f32; 4] = [1.0, 0.45, 0.3, 1.0];

/// The colour a falling ragdoll's sleeping bodies are drawn in: a grey, so a
/// body still moving reads in [`RAGDOLL_COLOR`] against the settled ones.
const SLEEPING_COLOR: [f32; 4] = [0.55, 0.55, 0.62, 1.0];

/// The colour the two bodies of the rig pair the pointer is over in the
/// inspector are drawn in: the picked green, since no play runs while a rig
/// is authored and the pair must stand out from the violet bodies around it.
const PAIR_COLOR: [f32; 4] = PICKED_COLOR;

/// The mode this tool asks for. It never asks for anything else.
pub const DISPLAY_MODE: DisplayMode = DisplayMode::Windowed;

/// A renderer of `scene` with the ground grid reaching `grid_extent`, the
/// posed regions of `shelf`'s rigs, and every entity of `document` placed in
/// it, drawn from `shelf`.
///
/// # Errors
///
/// [`EditorError`] if the device refused the renderer, the grid or an
/// instance — the renderer released first, since it has no `Drop` to do it.
fn renderer_for(
    gpu: &GpuContext,
    scene: &crcbl::render::scene::SceneDesc<'_>,
    grid_extent: f32,
    document: &mut Document,
    shelf: &Shelf,
) -> Result<(ForwardRenderer, Skins, Placed), EditorError> {
    let mut renderer = ForwardRenderer::with_scene(gpu.device(), gpu.queue(), gpu.format(), scene)
        .map_err(GpuError::Hal)?;
    if let Err(error) =
        renderer.set_ground_grid(gpu.device(), Some(GridStyle::for_extent(grid_extent)))
    {
        renderer.destroy(gpu.device());
        return Err(GpuError::Hal(error).into());
    }
    let skins = match Skins::build(gpu.device(), &mut renderer, shelf) {
        Ok(skins) => skins,
        Err(error) => {
            renderer.destroy(gpu.device());
            return Err(error.into());
        }
    };
    match Placed::place(&mut renderer, document, shelf, &skins) {
        Ok(instances) => Ok((renderer, skins, instances)),
        Err(error) => {
            skins.destroy(gpu.device());
            renderer.destroy(gpu.device());
            Err(GpuError::pools("the editor's entities", &error).into())
        }
    }
}

/// How far the ground grid reaches around a scene whose box is `bounds`.
fn grid_extent(bounds: &Aabb) -> f32 {
    bounds.half_extent().length().max(1.0) * GRID_MARGIN
}

/// The light the scene is shaded by. The engine's own default: an editor is not
/// a place to art-direct, and a scene lit from somewhere surprising reads as a
/// bug in the scene.
fn sun() -> DirectionalLight {
    DirectionalLight::default()
}

/// Opens what the command line named, locked and with the history beside it,
/// or the compiled-in scene, reading its meshes from the asset root the
/// command line named, if it named one. A history that is refused is the
/// document's to hand back ([`history_refusal`]); the scene opens either way.
/// A scene another program holds is refused, and the editor does not start:
/// `files`' module docs say why it is not opened read-only.
///
/// Both through [`crate::scene::vocabulary`], which is the components **this**
/// build knows: a directory whose manifest names a system it does not is refused
/// by that system's name rather than opened with the chunk missing.
fn open_document(options: &Options) -> Result<Document, EditorError> {
    let document = match &options.scene {
        Some(path) => lock_scene(path.clone())
            .and_then(|lock| Document::open_locked(lock, crate::scene::vocabulary())),
        None => crate::scene::built_in_document(),
    };
    let mut document = document.map_err(LoopError::Game)?;
    if let Some(root) = &options.assets {
        document.set_assets(Box::new(crcbl::assets::DirSource::at(root.clone())));
    }
    Ok(document)
}

/// What the status line says about the history beside the scene `document`
/// was opened from, when it was refused — or [`None`] for one read back, for
/// none at all, and for a document not opened from a directory. Taken once.
///
/// It names the file, says the scene opened without it, and says the next
/// save replaces it: the decision in `crcbl::scene_edit::history`'s module
/// docs, told to the person it is made for.
fn history_refusal(document: &mut Document) -> Option<String> {
    let refusal = document.take_history_refusal()?;
    Some(format!(
        "its undo history `{HISTORY}` was not read — {refusal} — so undo starts here, and the \
         next save replaces it"
    ))
}

/// Says in the log what was opened: the scene's name and how many entities it
/// holds.
///
/// The outliner draws the rest, so this is what a *run's log* needs rather than
/// what a person needs — a headless run has no panel to read, and its log is
/// the only place the scene is named.
fn log_outline(document: &mut Document) {
    let systems = document.outline().len();
    crcbl::log::info!(
        "editor: {} — {} entities in {systems} systems",
        document.name(),
        document.entity_count(),
    );
}

/// How a click on an outliner row changes the selection, from the modifiers
/// held: the convention every file manager shares, which is what
/// [`SelectMode`]'s own docs ask a caller to map.
fn select_mode(modifiers: Modifiers) -> SelectMode {
    if modifiers.contains(Modifiers::SHIFT) {
        SelectMode::Range
    } else if modifiers.contains(Modifiers::CTRL) {
        SelectMode::Toggle
    } else {
        SelectMode::Replace
    }
}

/// This batch's wheel as pixels of panel scrolling, positive downwards.
///
/// A detent is [`WHEEL_LINE_PIXELS`]; a high-resolution scroll is already
/// pixels. **Negated**, because a wheel's `+Y` scrolls back towards the start
/// of what is being scrolled — which is what `crcbl::debug_console`'s own wheel
/// does with the same sign, handing it to a `scroll_by` whose positive
/// direction is "back through the log" — while a scroll offset grows the other
/// way.
fn wheel_pixels(pending: &Pending) -> f32 {
    pending
        .scrolls
        .iter()
        .map(|scroll| match *scroll {
            ScrollDelta::Lines { y, .. } => -y * WHEEL_LINE_PIXELS,
            #[allow(clippy::cast_possible_truncation)]
            ScrollDelta::Pixels { y, .. } => -(y as f32),
        })
        .sum()
}

/// Every selected entity's box, as its eight corners in render space, and the
/// colour it is outlined in: [`PRIMARY_COLOR`] for the primary and
/// [`SELECTED_COLOR`] for the rest — then the play's runtime pick
/// ([`Document::runtime_pick`]) in [`PICKED_COLOR`]. An entity nothing places
/// has no box, and neither has a pick the run despawned.
///
/// The box itself, turned as it is drawn — not the world-axis box around it,
/// which would outline a turned block loosely. Read afresh every frame, so a
/// picked tower that grows a tier is outlined at its new size.
/// The bones of every selected mesh whose asset is rigged, at rest, where the
/// mesh stands — the skeleton a rig is authored on.
fn selected_bones(document: &mut Document, shelf: &Shelf) -> Vec<(Vec3, Vec3)> {
    let mut bones = Vec::new();
    for id in document.selection().to_vec() {
        if let Some(mesh) = document.mesh(id)
            && let Some(rig) = shelf.rig(&mesh.asset)
        {
            bones.extend(rig.bones(instances::origin_of(mesh)));
        }
    }
    bones
}

/// The fitted ragdoll bodies of every selected mesh whose asset is rigged, at
/// rest, where the mesh stands.
fn selected_ragdoll_bodies(
    document: &mut Document,
    shelf: &Shelf,
) -> Vec<(crcbl::ragdoll::BodyShape, crcbl::phys::Transform)> {
    let mut bodies = Vec::new();
    for id in document.selection().to_vec() {
        if let Some(mesh) = document.mesh(id)
            && let Some(rig) = shelf.rig(&mesh.asset)
        {
            bodies.extend(rig.ragdoll_bodies(instances::origin_of(mesh)));
        }
    }
    bodies
}

/// Every ragdoll joint's frame at rest for each selected mesh whose asset is
/// rigged, as [`selected_ragdoll_bodies`] places their bodies.
fn selected_ragdoll_joints(document: &mut Document, shelf: &Shelf) -> Vec<crcbl::phys::Transform> {
    let mut joints = Vec::new();
    for id in document.selection().to_vec() {
        if let Some(mesh) = document.mesh(id)
            && let Some(rig) = shelf.rig(&mesh.asset)
        {
            let placed = rig.ragdoll_joints(instances::origin_of(mesh));
            joints.extend(placed.into_iter().map(|(at, _)| at));
        }
    }
    joints
}

/// A ragdoll body as [`Editor::rig_parts`] hands it out: its shape, where it
/// stands, and the colour it is drawn in.
type RigBody = (crcbl::ragdoll::BodyShape, crcbl::phys::Transform, [f32; 4]);

/// The falling ragdoll's debug view ([`drop::DropPreview::debug_lines`]), each
/// segment in render space and coloured: a body in [`RAGDOLL_COLOR`] while it
/// moves and [`SLEEPING_COLOR`] once it sleeps, a joint's axis and limit in
/// [`JOINT_COLOR`]. Nothing while no drop runs.
#[allow(clippy::cast_possible_truncation)]
fn drop_lines(
    dropping: Option<&drop::DropPreview>,
    document: &mut Document,
    shelf: &Shelf,
) -> Vec<(Vec3, Vec3, [f32; 4])> {
    use crcbl::ragdoll::DebugLine;
    let mut lines = Vec::new();
    let Some(dropping) = dropping else {
        return lines;
    };
    let Some(rig) = shelf.rig(dropping.asset()) else {
        return lines;
    };
    dropping.debug_lines(rig, document, &mut |from, to, kind| {
        let color = match kind {
            DebugLine::Body { sleeping: false } => RAGDOLL_COLOR,
            DebugLine::Body { sleeping: true } => SLEEPING_COLOR,
            DebugLine::JointAxis | DebugLine::Limit | DebugLine::Divergence { .. } => JOINT_COLOR,
            DebugLine::SoftLimit => SOFT_LIMIT_COLOR,
        };
        lines.push((from.as_vec3(), to.as_vec3(), color));
    });
    lines
}

/// A box body's eight corners in [`crcbl::render::frustum_corners`]' order,
/// which [`crcbl::render::DebugDraw::box_edges`] joins: bit 0 of the index is
/// the body's x, bit 1 its y, bit 2 its z.
#[allow(clippy::cast_possible_truncation)]
fn box_corners(half_extents: crcbl::math::DVec3, at: &crcbl::phys::Transform) -> [Vec3; 8] {
    let sign = |bit: bool| if bit { 1.0 } else { -1.0 };
    std::array::from_fn(|corner: usize| {
        let along = crcbl::math::DVec3::new(
            sign(corner & 1 != 0),
            sign(corner & 2 != 0),
            sign(corner & 4 != 0),
        );
        (at.position + at.rotation * (half_extents * along)).as_vec3()
    })
}

/// One ragdoll body as debug lines in `color`: a capsule's core with a sphere
/// at each end, a sphere, or a box's edges, each turned as the body is.
#[allow(clippy::cast_possible_truncation)]
fn draw_body(
    draw: &mut crcbl::render::DebugDraw,
    shape: crcbl::ragdoll::BodyShape,
    at: &crcbl::phys::Transform,
    color: [f32; 4],
) {
    use crcbl::ragdoll::BodyShape;
    let place = |local: crcbl::math::DVec3| (at.position + at.rotation * local).as_vec3();
    match shape {
        BodyShape::Capsule {
            radius,
            half_height,
        } => {
            let (top, bottom) = (
                place(crcbl::math::DVec3::Y * half_height),
                place(crcbl::math::DVec3::Y * -half_height),
            );
            draw.line(bottom, top, color);
            draw.sphere(top, radius as f32, color);
            draw.sphere(bottom, radius as f32, color);
        }
        BodyShape::Sphere { radius } => {
            draw.sphere(place(crcbl::math::DVec3::ZERO), radius as f32, color);
        }
        BodyShape::Box { half_extents } => {
            let eight = box_corners(half_extents, at);
            draw.box_edges(&eight, color);
        }
    }
}

/// One ragdoll joint as debug lines in `color`: a sphere where it sits, and a
/// line out along its axis, its frame's `z`.
#[allow(clippy::cast_possible_truncation)]
fn draw_joint(draw: &mut crcbl::render::DebugDraw, at: &crcbl::phys::Transform, color: [f32; 4]) {
    let tip =
        at.position + at.rotation * (crcbl::math::DVec3::Z * crcbl::ragdoll::JOINT_AXIS_LENGTH);
    draw.sphere(at.position.as_vec3(), rig_hold::JOINT_RADIUS as f32, color);
    draw.line(at.position.as_vec3(), tip.as_vec3(), color);
}

fn selection_boxes(document: &mut Document) -> Vec<([Vec3; 8], [f32; 4])> {
    let primary = document.primary();
    let mut boxes = Vec::with_capacity(document.selection().len());
    for id in document.selection().to_vec() {
        let Some(placement) = document.placement(id) else {
            continue;
        };
        let color = if Some(id) == primary {
            PRIMARY_COLOR
        } else {
            SELECTED_COLOR
        };
        boxes.push((placement.corners().map(|corner| corner.as_vec3()), color));
    }
    if let Some(placement) = document
        .runtime_pick()
        .and_then(|entity| document.spawned_placement(entity))
    {
        boxes.push((
            placement.corners().map(|corner| corner.as_vec3()),
            PICKED_COLOR,
        ));
    }
    boxes
}

/// The box around everything in the document, or for an empty one a unit
/// box standing on the ground at the origin.
///
/// Standing on the ground rather than about the origin: the view is framed
/// level with the box's centre, so a box about the origin would put the eye
/// on the ground plane itself, where no ray meets the ground in front of it
/// and a mesh dragged into a new scene would have nowhere to land.
fn scene_bounds(document: &mut Document) -> Aabb {
    let ids: Vec<SceneEntityId> = document
        .outline()
        .into_iter()
        .flat_map(|(_, ids)| ids)
        .collect();
    let corners = ids.into_iter().filter_map(|id| document.bounds(id));
    let mut bounds: Option<Aabb> = None;
    for (min, max) in corners {
        bounds = Some(match bounds {
            Some(box_) => Aabb {
                min: box_.min.min(min),
                max: box_.max.max(max),
            },
            None => Aabb { min, max },
        });
    }
    bounds.unwrap_or(Aabb {
        min: Vec3::new(-0.5, 0.0, -0.5),
        max: Vec3::new(0.5, 1.0, 0.5),
    })
}

/// Runs until something stops it.
///
/// # Errors
///
/// [`EditorError`] from the frame that failed, or from teardown.
pub fn run(options: &Options) -> Result<Summary, EditorError> {
    let mut editor = Editor::start(options)?;
    let outcome = loop {
        match editor.frame() {
            Ok(Flow::Continue) => {}
            Ok(Flow::Stop(reason)) => break Ok(reason),
            Err(error) => break Err(error),
        }
    };
    match outcome {
        Ok(reason) => editor.finish(reason),
        Err(error) => {
            // A failed frame ends the run with nothing asked.
            editor.recover_unsaved();
            if let Err(teardown) = editor.finish(ExitReason::Failed) {
                crcbl::log::error!("teardown after a failed frame also failed: {teardown}");
            }
            Err(error)
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
