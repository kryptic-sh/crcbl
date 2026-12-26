//! Offscreen render → readback → golden image — the `crcbl screenshot` path.
//!
//! Opens a GPU backend, creates an offscreen surface and swapchain, renders
//! one frame of the [`Scene`] the caller named, and reads the pixels back.
//!
//! # Why there is more than one scene
//!
//! Shader-portability rule 5 (`docs/backends.md`): a shader can
//! compile cleanly to SPIR-V, WGSL, MSL and DXIL and *mean something different*
//! on each, and no lint can see it — `SV_InstanceID` lowers to
//! `InstanceIndex - BaseInstance` on SPIR-V and to a bare
//! `@builtin(instance_index)` on WGSL, which is why every sprite batch after the
//! first drew the first batch's instances while every gate stayed green. The
//! only detector is rendering the same scene through two backends and comparing
//! pixels, which is what `web/run-cross-backend-e2e.sh` does — and it can only
//! catch what it draws. [`Scene::Cube`] exercises `mesh.slang` and
//! `tonemap.slang`; [`Scene::Sprite`] and [`Scene::Ui`] are here so
//! `sprite.slang` and `ui.slang` — the two with an actual history of divergence
//! — are covered too.
//!
//! `SV_VertexID` turned out to be the same story, and it is why [`Scene::Cube`]
//! draws the mesh pool's *second* resident beside the cube: a base vertex only
//! means something for a mesh that is not at base 0, and this is the only frame
//! in the tree that renders one through both backends.
//!
//! What comes back is the swapchain image's bytes *as they are in memory*, in
//! [`OffscreenSetup::format`]'s channel order — which on an ordinary desktop
//! surface is BGRA, not RGBA. Turning them into a `crcbl_golden::Image` is
//! the caller's job and needs `Image::from_readback` with the matching
//! `ChannelOrder`, not `Image::from_rgba8`; this module deliberately does not
//! guess, because the format is the thing it knows and the image type is not
//! its dependency to reach for.
//!
//! This module is the render half of the CLI subcommand; the CLI module
//! owns the argument parsing and I/O.
//!
//! # Poll-based core, native convenience
//!
//! The path used to block in three places — `crate::backend::open`, a blocking
//! device creation, and a `std::thread::sleep` poll loop waiting for the readback
//! copy to land — and a browser's main thread may not block. It is now a pair of
//! poll-driven state machines instead: [`OffscreenSetup::request`] →
//! [`PendingOffscreen::poll`] opens the instance, device and swapchain a frame at
//! a time on [`crate::backend::request_open`] and
//! [`Instance::request_device`], and [`OffscreenSetup::begin_readback`] →
//! [`PendingReadback::poll`] drives the copy on [`Device::poll_readback`]. Both
//! are free of `#[cfg]` and build on `wasm32`, so a future browser harness can
//! drive them across `requestAnimationFrame` frames.
//!
//! The blocking entry points — `OffscreenSetup::open`,
//! `OffscreenSetup::open_with`, `OffscreenSetup::open_forward`,
//! `OffscreenSetup::probe` and `OffscreenSetup::draw_and_readback` — remain as
//! a **native-only** convenience: each drives its poll core to completion with
//! [`std::thread::yield_now`] (never a sleep) and is
//! `#[cfg(not(target_arch = "wasm32"))]`, because a busy loop on the browser's
//! one thread would hang it. `crcbl screenshot` and every headless test use
//! them; browser code drives the poll core directly. They are spelled without a
//! doc link on purpose: they are absent from a `wasm32` build, where this module
//! and its docs still compile.
//!
//! # Which adapter drew it
//!
//! This module used to pick `adapters().first()` and never report which one
//! that was. On `windows-latest` that adapter is not a usable device, and the
//! frame died on its first buffer with `DXGI_ERROR_DEVICE_REMOVED` before
//! anything was drawn — see [`crate::adapter`], which is now what chooses.
//! [`crate::adapter::ADAPTER_ENV_VAR`] names a device class, a miss is a hard
//! failure rather than a fallback, and [`OffscreenSetup::adapter`] reports what
//! answered so a harness can check the pin landed.
//!
//! **The remaining half is the CLI's.** `crcbl screenshot` installs no logger,
//! so the backends' own adapter lines still go nowhere and the subcommand prints
//! nothing about the device; closing that means a `--json` field naming the
//! adapter, which is `crcbl-cli`'s call to make. `tests/run-render-e2e.sh` reads
//! [`OffscreenSetup::adapter`] out of its suite instead, the way `run-vk-e2e.sh`
//! reads the adapter line out of its own.

use std::time::Duration;

use crate::hal::{
    BufferHandle, CommandBufferHandle, CommandEncoderDesc, Device, DeviceDesc, DeviceRequestState,
    Features, Format, Instance, PendingDevice, PresentInfo, PresentMode, QueueHandle, QueueKind,
    ReadbackDesc, ReadbackHandle, ReadbackState, SubmitInfo, SurfaceError, SurfaceHandle,
    SurfaceTarget, SwapchainDesc, SwapchainHandle,
};
use crate::render::scene::{
    DEMO_CUBE, DEMO_DUNES, DEMO_OPEN_BOX, DEMO_PYRAMID, DEMO_TEXTURED, DEMO_TINTED, DEMO_UNTINTED,
};
use crate::render::{
    Camera, DirectionalLight, EffectOverride, EffectRequest, FontAtlas, ForwardRenderer,
    FrameCounters, GraphError, InstanceDesc, ProbeUpdate, Projection, RenderEffects, RenderGraph,
    SampleMode, SheetDesc, SheetId, Sprite, SpriteRenderer, TransientPool, UiRenderer,
};
use crate::ui::draw_list::DrawList;

use lights::{
    AREA_FLOOR, POINT_CASTER_AT, area_camera, area_scene, area_strips, area_sun, dim_sun,
    fill_light_pairs, point_shadow_camera, point_shadow_caster, point_shadow_light, scene_lights,
    spot_camera, spot_floor, spot_light, spot_shadow_camera, spot_shadow_caster, spot_shadow_light,
    spot_sun,
};
use materials::{
    ALPHA_FLOOR, ALPHA_PLATE, DOUBLE_FLOOR, DOUBLE_QUAD_MESH, alpha_camera, alpha_floor,
    alpha_mask_scene, alpha_plate, alpha_sun, double_camera, double_floor, double_sided_quads,
    double_sided_scene, double_sun,
};
#[cfg(test)]
use offscreen::{OpenPhase, RING_IMAGES, builtin_scene_build};
use probes::{
    BOUNCE_PANEL_GAIN, LEAK_ROOM_HEIGHT, LEAK_ROOM_WIDTH, PROBE_ROOM_DEPTH, PROBE_ROOM_HEIGHT,
    bounce_camera, bounce_sun, leak_room, probe_camera, probe_room, probe_scene, probe_sun,
};
use screen_space::{
    BLOOM_EMITTER, aa_forward_on_path, ao_box, ao_camera, ao_parked_cube, ao_sun, bloom_camera,
    bloom_emitter, bloom_scene, bloom_stack, bloom_sun, ssr_forward_on,
};
use sky::{
    ATMOSPHERE_MIRROR_MATERIAL, ATMOSPHERE_MIRROR_MESH, atmosphere_mirror_scene,
    atmosphere_mirror_sun, gradient_mirror_sky,
};
#[cfg(test)]
use specular::{
    SPECULAR_ALIGNED_PIXELS_PER_UNIT, SPECULAR_STRIP_PITCH, SPECULAR_STRIPS,
    SPECULAR_STRIPS_PER_CLUSTER, specular_plate_mesh,
};
use specular::{
    SPECULAR_ALIGNMENT_SLACK, SPECULAR_MATERIAL, SPECULAR_PLATE_MESH, specular_aa_scene,
    specular_camera, specular_plate, specular_sun,
};
#[cfg(test)]
use sprite_scene::{SPRITE_HALF_HEIGHT, SPRITE_ORDER, SPRITE_RECTS};
use sprite_scene::{SPRITE_SHEET_A, SPRITE_SHEET_B, sprite_camera, sprite_scene, ui_draw_list};

mod aerial;
mod build;
mod lights;
mod materials;
mod meadow;
mod occluders;
mod offscreen;
mod probes;
mod screen_space;
mod sky;
mod specular;
mod sprite_scene;
mod still_pool;
mod ui_focus;
mod ui_inspector;
mod ui_layout;
mod ui_primitives;
mod ui_style;
#[cfg(feature = "parsed-font")]
mod ui_text;
mod ui_text_input;
mod ui_tree;
mod ui_widgets;

pub use aerial::{
    AERIAL_EYE_UP, AERIAL_KM_PER_UNIT, aerial_camera, aerial_fog, aerial_forward, aerial_sky,
    aerial_sun,
};
pub use materials::double_bounce_forward;
pub use meadow::{
    MEADOW_BLADE_LOD, MEADOW_BLADE_TILE_SIZE, MEADOW_BLADE_TILES, MEADOW_COVER_METRES_PER_TEXEL,
    MEADOW_DENSE, MEADOW_DIRECTION_METRES_PER_TEXEL, MEADOW_DIRECTION_TEXELS,
    MEADOW_GROUND_METRES_PER_TEXEL, MEADOW_HALF, MEADOW_INTENSITY_METRES_PER_TEXEL,
    MEADOW_INTENSITY_TEXELS, MEADOW_PATH_HALF_WIDTH, MEADOW_REACH, MEADOW_SECOND_ROW, MEADOW_SLOPE,
    MEADOW_SPARSE, MEADOW_TILE_SIZE, MEADOW_TILES, MEADOW_WEATHER, MeadowWind, meadow_blades,
    meadow_blades_field, meadow_camera, meadow_cover, meadow_cover_texel, meadow_field,
    meadow_forward, meadow_forward_with, meadow_ground, meadow_ground_normal, meadow_height,
    meadow_mesh_blades, meadow_shell_blades, meadow_shells_field, meadow_sky, meadow_sun,
    meadow_wind_field, meadow_wind_layers,
};
pub use occluders::{
    OCCLUDERS_CRATES, OCCLUDERS_CULLING, OCCLUDERS_FRONT_HALF_WIDTH, OCCLUDERS_GOLDEN_FRAME,
    OCCLUDERS_INSTANCES, OCCLUDERS_PATH_FRAMES, OCCLUDERS_PYRAMIDS, Occluders, occluders_camera,
    occluders_forward_on_path, occluders_walker, occluders_walker_desc,
};
#[cfg(not(target_arch = "wasm32"))]
pub use offscreen::channel_order;
pub use offscreen::{
    DeviceProbe, OffscreenError, OffscreenSetup, PendingOffscreen, PendingReadback,
};
pub use probes::{
    LEAK_BAND_AT, LEAK_CAMERA_UP, PROBE_CAMERA_UP, SCROLL_COUNT, SCROLL_SPACING, SEALED_BAND_X,
    SEALED_BAND_Z, SLAB_ARRIVED_AT, SLAB_CAMERA_UP, SLAB_ORIGIN, SLAB_SPACING,
    probe_bounce_forward, probe_bounce_grid, probe_clipmap_forward, probe_clipmap_grid, probe_grid,
    probe_leak_forward, probe_leak_grid, probe_leak_reflection_forward, probe_scroll_forward,
    probe_scroll_grid, probe_sealed_forward, probe_sealed_grid, probe_slab_forward,
    probe_slab_grid, slab_follow_point,
};
pub use screen_space::{aa_forward, ssr_ceiling_forward, ssr_forward, ssr_rough_floor_forward};
pub use sky::{
    ATMOSPHERE_MIRROR_ROUGHNESS, ATMOSPHERE_SUNS, GRADIENT_MIRROR_SKY, SKY_AMBIENT_WALL_FACE,
    atmosphere_camera, atmosphere_forward, atmosphere_mirror_camera, atmosphere_mirror_sky,
    atmosphere_mirror_view, atmosphere_sky, atmosphere_view, sky_ambient_forward,
    sky_ambient_wall_forward, sun_disc_camera, sun_disc_forward, sun_disc_sky, sun_disc_view,
};
pub use still_pool::{
    STILL_POOL_DEEP_FLOOR, STILL_POOL_FAR_EDGE, STILL_POOL_HALF_WIDTH, STILL_POOL_LEVEL,
    STILL_POOL_MEDIUM, STILL_POOL_NEAR_EDGE, STILL_POOL_POST, STILL_POOL_SHALLOW_FLOOR,
    STILL_POOL_SHORE_FLOOR, STILL_POOL_SHORE_START, still_pool_body, still_pool_camera,
    still_pool_forward, still_pool_sky, still_pool_sun,
};
pub use ui_focus::{
    UI_FOCUS_BUTTON, UI_FOCUS_DIALOG, UI_FOCUS_LIST, UI_FOCUS_LIST_HEIGHT, UI_FOCUS_LIST_PADDING,
    UI_FOCUS_PAGE, UI_FOCUS_RING, UI_FOCUS_RING_OFFSET, UI_FOCUS_RING_WIDTH, UI_FOCUS_ROW,
    UI_FOCUS_ROW_HEIGHT, UI_FOCUS_ROWS, UI_FOCUS_TARGET, UI_FOCUS_TARGET_ROW, UiFocusLayout,
    ui_focus_css, ui_focus_draw_list, ui_focus_layout,
};
pub use ui_inspector::{
    UI_INSPECTOR_ENGAGED, UI_INSPECTOR_GAP, UI_INSPECTOR_GAUGE_FILL, UI_INSPECTOR_GAUGE_HEIGHT,
    UI_INSPECTOR_GAUGE_SPAN, UI_INSPECTOR_GAUGE_TRACK, UI_INSPECTOR_GAUGE_WIDTH,
    UI_INSPECTOR_HEIGHT_MAX, UI_INSPECTOR_HEIGHT_START, UI_INSPECTOR_HEIGHT_STEP,
    UI_INSPECTOR_NESTED, UI_INSPECTOR_NESTED_ROWS, UI_INSPECTOR_OPEN_GROUP, UI_INSPECTOR_PADDING,
    UI_INSPECTOR_PAGE, UI_INSPECTOR_ROW, UI_INSPECTOR_SHUT_GROUP, UI_INSPECTOR_SHUT_ROWS,
    UI_INSPECTOR_STEPS, UI_INSPECTOR_TOP_ROWS, UiInspectorLayout, UiInspectorMotion,
    UiInspectorShape, UiInspectorSurface, ui_inspector_css, ui_inspector_draw_list,
    ui_inspector_edited, ui_inspector_edits, ui_inspector_gauge, ui_inspector_layout,
    ui_inspector_surface,
};
pub use ui_layout::{
    UI_LAYOUT_ACCENT, UI_LAYOUT_CLICKED_ROW, UI_LAYOUT_DIVIDER_DRAG, UI_LAYOUT_LEAVES,
    UI_LAYOUT_LOG_FILL, UI_LAYOUT_NESTED, UI_LAYOUT_NESTED_BASE, UI_LAYOUT_NESTED_KIDS,
    UI_LAYOUT_PADDING, UI_LAYOUT_PAGE, UI_LAYOUT_PANE_MIN, UI_LAYOUT_ROW_HEIGHT,
    UI_LAYOUT_SELECTED, UI_LAYOUT_SELECTED_ROW, UI_LAYOUT_SHOWN_TAB, UI_LAYOUT_STRIPE_CYCLE,
    UI_LAYOUT_STRIPE_EVEN, UI_LAYOUT_STRIPE_ODD, UI_LAYOUT_STRIPE_STEP, UI_LAYOUT_TAB_FILLS,
    UI_LAYOUT_TABS, UiLayoutLayout, ui_layout_css, ui_layout_draw_list, ui_layout_indent,
    ui_layout_layout, ui_layout_rows, ui_layout_stripe_steps,
};
pub use ui_primitives::{
    UI_PRIMITIVES_BASE, UI_PRIMITIVES_BORDER_COLOR, UI_PRIMITIVES_BORDERED_FILL,
    UI_PRIMITIVES_CHECKER, UI_PRIMITIVES_CHECKER_TEXELS, UI_PRIMITIVES_FILL,
    UI_PRIMITIVES_NINE_CENTRE, UI_PRIMITIVES_NINE_CORNERS, UI_PRIMITIVES_NINE_EDGE,
    UI_PRIMITIVES_NINE_INSET, UI_PRIMITIVES_NINE_TEXELS, UiPrimitivesImages, UiPrimitivesLayout,
    register_ui_primitives_images, ui_primitives_draw_list, ui_primitives_layout,
};
pub use ui_style::{
    UI_STYLE_ACCENT, UI_STYLE_ACCEPT_BORDER, UI_STYLE_BUTTON, UI_STYLE_BUTTON_BORDER,
    UI_STYLE_BUTTON_BORDER_WIDTH, UI_STYLE_BUTTON_HEIGHT, UI_STYLE_GAP, UI_STYLE_HOVER,
    UI_STYLE_MUTED, UI_STYLE_PANEL, UI_STYLE_PANEL_BORDER_WIDTH, UI_STYLE_TEXT, UiStyleLayout,
    ui_style_css, ui_style_draw_list, ui_style_layout,
};
#[cfg(feature = "parsed-font")]
pub use ui_text::{
    UI_TEXT_CENTRED, UI_TEXT_CENTRED_FILL, UI_TEXT_CENTRED_SIZE, UI_TEXT_CENTRED_WIDTH,
    UI_TEXT_INK, UI_TEXT_LINE_HEIGHT, UI_TEXT_PAGE, UI_TEXT_PAIR, UI_TEXT_PAIR_LINE_HEIGHT,
    UI_TEXT_PAIR_SIZE, UI_TEXT_PARAGRAPH, UI_TEXT_PARAGRAPH_FILL, UI_TEXT_PARAGRAPH_SIZE,
    UI_TEXT_PARAGRAPH_WIDTH, UI_TEXT_SIZES_WORD, UI_TEXT_SMALL, UiTextLayout, ui_text_css,
    ui_text_draw_list, ui_text_layout, ui_text_pair_kerning,
};
pub use ui_text_input::{
    UI_TEXT_INPUT_CARET, UI_TEXT_INPUT_CARET_WIDTH, UI_TEXT_INPUT_INSET_X, UI_TEXT_INPUT_INSET_Y,
    UI_TEXT_INPUT_LONG, UI_TEXT_INPUT_PAGE, UI_TEXT_INPUT_PICK, UI_TEXT_INPUT_PICKED,
    UI_TEXT_INPUT_PLACEHOLDER, UI_TEXT_INPUT_PLACEHOLDER_TEXT, UI_TEXT_INPUT_SECRET,
    UI_TEXT_INPUT_SELECTION, UI_TEXT_INPUT_TEXT, UiTextInputLayout, ui_text_input_css,
    ui_text_input_draw_list, ui_text_input_layout,
};
pub use ui_tree::{
    UI_TREE_BASE, UI_TREE_CELL, UI_TREE_CELLS, UI_TREE_CLIP_BORDER, UI_TREE_CLIP_BORDER_COLOR,
    UI_TREE_GAP, UI_TREE_OVERFLOW, UI_TREE_OVERLAY, UI_TREE_OVERLAY_OFFSET, UI_TREE_PANEL,
    UI_TREE_ROWS, UiTreeLayout, ui_tree_draw_list, ui_tree_layout,
};
pub use ui_widgets::{
    UI_WIDGETS_ACCENT, UI_WIDGETS_AFTER, UI_WIDGETS_BODY, UI_WIDGETS_BODY_HEIGHT,
    UI_WIDGETS_COLUMN_GAP, UI_WIDGETS_DIVIDER_DRAG, UI_WIDGETS_HEADER, UI_WIDGETS_LIST_TARGET,
    UI_WIDGETS_PAGE, UI_WIDGETS_RING, UI_WIDGETS_ROW_HEIGHT, UI_WIDGETS_ROWS,
    UI_WIDGETS_SLIDER_START, UI_WIDGETS_STRIPE_EVEN, UI_WIDGETS_STRIPE_ODD, UI_WIDGETS_STRIPE_STEP,
    UI_WIDGETS_VOLUME, UiWidgetsLayout, ui_widgets_css, ui_widgets_draw_list, ui_widgets_layout,
};

// ---------------------------------------------------------------------------
// Scenes
// ---------------------------------------------------------------------------

/// What a screenshot draws.
///
/// One variant per engine shader pair that has pixels of its own, because the
/// cross-backend comparison this feeds can only catch divergence in a shader it
/// actually ran — see the module docs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scene {
    /// The sandbox's lit cube through [`ForwardRenderer`]: `mesh.slang` into an
    /// HDR target and `tonemap.slang` back out of it.
    ///
    /// The default, because it is the frame every caller of this module drew
    /// before there was anything to choose between.
    ///
    /// The pyramid beside it is the mesh pool's second resident, and it is here
    /// for the reason the module docs give: it is the only geometry in the tree
    /// at a non-zero base vertex, so it is the only thing this comparison can
    /// use to tell the four targets' `SV_VertexID` lowerings apart.
    ///
    /// **There are three of it**, and they are the same mesh at the same
    /// orientation differing in nothing but their material id — which is what
    /// makes this frame the observable for
    /// topic 03 §3.2's material table. The three
    /// are one row and two single-column edits of it: see `TINTED_PYRAMID_AT`,
    /// whose row differs in its base-colour *factor*, and
    /// `TEXTURED_PYRAMID_AT`, whose row differs in its base-colour *texture*.
    /// One pair per column, so neither column's evidence is the other's.
    #[default]
    Cube,
    /// Topic 25's dunes patch through [`ForwardRenderer`], seen
    /// from its own near edge.
    ///
    /// **The scene that proves a device with no amplification stage can draw a
    /// cluster DAG at all.** [`Scene::Cube`]'s three residents are flat meshes,
    /// so a renderer whose level selection picked nothing — or picked a level it
    /// then failed to draw — produces that frame unchanged. This one is the only
    /// geometry in the tree with a hierarchy, so on the two indirect tails every
    /// triangle of it arrives through a level `draw_gen.slang` chose.
    ///
    /// The camera is `DUNES_CAMERA_AT`: at the patch's near edge, low, looking
    /// along it as it recedes — which is where the near end and the far end are
    /// tens of times apart in distance and the metric has something to say.
    Dunes,
    /// Four sprites over three [`SpriteRenderer`] batches: `sprite.slang`.
    Sprite,
    /// Topic 44's light list: the cube scene's geometry
    /// under three coloured **point** lights and a sun turned down far enough
    /// that they are what is lighting it.
    ///
    /// The scene the clustered-forward slice exists for, and it is deliberately
    /// the same geometry as [`Scene::Cube`]: the two goldens differ in the light
    /// list and in nothing else, so a diff between them is the feature rather
    /// than a new arrangement of objects.
    Lights,
    /// Topic 44's **spot** light: one cone of light on a flat floor, seen from
    /// straight above.
    ///
    /// **The only frame in the tree that draws a cone.** [`Scene::Lights`] is
    /// three point lights, so `mesh.slang`'s `spot_cone` compiled to all four
    /// targets and lit no pixel anywhere — and a cone test with its sign
    /// inverted, its two angles the wrong way round, or a step where its ramp
    /// should be draws a plausible picture in each case and passes every other
    /// golden here unchanged.
    ///
    /// The geometry is the cube alone, scaled into a floor, because what this
    /// scene needs is a surface for the cone to land on and nothing else in the
    /// frame to read the shape off instead. See this module's `spot_camera` for
    /// why the camera looks straight down and `SPOT_HEIGHT` for what the light's
    /// height buys the pixel assertions.
    Spot,
    /// Topic 45's **shadowed spot**: [`Scene::Spot`]'s
    /// floor and cone with an object standing in the light.
    ///
    /// **The only frame in the tree where a light other than the sun occludes.**
    /// A shadow map that is never written, never sampled, or sampled through a
    /// matrix that disagrees with the one it was rendered with all produce a
    /// plainly plausible picture here — an evenly lit pool — so the assertions
    /// in `tests/render_e2e.rs` are about *where* the dark region is, and
    /// `crcbl-vk`'s spot suite is what moves the caster and watches it follow.
    ///
    /// It is a scene of its own rather than an occluder added to [`Scene::Spot`]
    /// for two reasons, and the first is the stronger: that scene's assertions
    /// are a radial profile out from the frame's centre through the cone's
    /// penumbra, and an object in the middle of it destroys exactly the
    /// measurement it exists to make. The second is that its golden would have
    /// had to be re-blessed for a feature it is not evidence about.
    ///
    /// The camera looks straight down and the light comes in at 45°, which is
    /// the arrangement that separates the shadow from the caster: with both
    /// overhead the shadow hides under the object that casts it. See
    /// `spot_shadow_camera` and `SPOT_SHADOW_LIGHT_AT`.
    SpotShadow,
    /// Topic 45's **shadowed point light**: one light
    /// low over a floor with a caster on either side of it, seen from above.
    ///
    /// **The only frame in the tree where one light occludes in more than one
    /// direction**, and that is the whole of what it is for. A point light's map
    /// is six atlas tiles and the fragment stage picks one of them from the
    /// direction to the light, so five of the six can be wrong — sampled from the
    /// neighbouring face, or from a fixed one — and the frame still has a shadow
    /// in it. The two casters are on *different* faces, so a frame that got the
    /// face selection wrong loses one of the two shadows while keeping the other,
    /// which `tests/render_e2e.rs` asserts side by side rather than one at a
    /// time.
    ///
    /// See this module's `POINT_LIGHT_UP` for why the light is low — a light
    /// high over the floor puts every receiver on the `-Y` face and the scene
    /// stops distinguishing anything — and `POINT_CASTER_AT` for where the
    /// casters stand.
    PointShadow,
    /// Topic 44's **rectangular area light**: a dark glossy
    /// floor under two strip lights, looked straight down at.
    ///
    /// **The only frame in the tree that draws a polygon's highlight, and the
    /// first that drew a fill light at all** — [`Scene::FillLight`] is the same
    /// experiment on the two punctual kinds. `mesh.slang`'s linearly
    /// transformed cosine path compiled to all four targets and lit no pixel in
    /// any golden here, and neither did the flag that takes a light's specular
    /// lobe away — a rectangle read as a point at its own centre, one whose `v`
    /// axis came out negated, or a fill flag wired to nothing draws a plausible
    /// picture in each case and leaves every other golden in this file
    /// untouched.
    ///
    /// It is `tests/mesh_e2e/area_light.rs`'s lighting set-up rather than a new
    /// one: the same strip, at the same half-extents and the same hue, over the
    /// same tighter lobe. What differs is that there are **two of them**,
    /// mirrored across the frame's axis and differing in exactly one field —
    /// one is a fill light and the other is not — so one frame carries both of
    /// that file's claims instead of a pair of frames it can only compare
    /// off-line. The two figures this scene does move are the ones its own
    /// framing forced, and each says so where it stands: `AREA_ALBEDO` and
    /// `AREA_RADIANCE`.
    ///
    /// # Why the mirror is exact
    ///
    /// The camera looks straight down the axis the strips are mirrored about,
    /// the floor is one flat plane, and the sun points **straight down** —
    /// [`Scene::Ao`]'s third reason, buying more here than a missing shadow.
    /// Two points mirrored across that axis are the same distance from the eye,
    /// carry the same normal, and take the same directional diffuse, the same
    /// ambient, the same occlusion, and the same Lambert and falloff from each
    /// of the two strips. The one term left that can separate them is the
    /// specular lobe the fill flag removes, which is what
    /// `tests/render_e2e.rs` measures — at the highlight's centre, along the
    /// rectangle's length, and across its width, because a point light wearing
    /// a rectangle's row passes the first two and fails the third.
    ///
    /// The floor is the cube through a **dark, glossy** row of this scene's own
    /// — see `AREA_ALBEDO`, which is where the darkness is argued and measured.
    /// Its roughness is `crcbl_render::scene::PYRAMID_ROUGHNESS`, the tighter
    /// lobe `tests/mesh_e2e/area_light.rs`'s `SLAB_MATERIAL` picked that row
    /// for: an area light's claim is about the *edge* of its highlight, and the
    /// neutral row's broad lobe smears a strip and a point into the same soft
    /// blob. See this module's `area_camera` for the framing, `AREA_STRIP_AT`
    /// for where the strips hang, and `area_sun` for the sun that makes the
    /// mirror a control.
    AreaLight,
    /// Topic 44's **fill flag on the two punctual kinds**: the
    /// same dark glossy floor under four lights — a point pair and a spot pair,
    /// each mirrored across the frame's axis and each differing in `fill` alone.
    ///
    /// **The only frame in the tree that draws a fill point light or a fill
    /// spot.** [`Scene::AreaLight`] is the flag's other picture and it draws the
    /// flag on a rectangle; `crcbl_shaders::light::FLAG_FILL` is kind-agnostic
    /// in `mesh.slang`, so a `Light::row` that set the bit for one kind and not
    /// the others — or a shading path that dropped the lobe on the rectangle's
    /// arm alone — draws that scene exactly right and this one wrong.
    ///
    /// It is that scene's floor, camera and sun rather than a second set of
    /// each: `area_scene` builds the floor, `AREA_ALBEDO` is where its darkness
    /// is argued and measured, `area_camera` is the framing and `area_sun` is
    /// the sun. What differs is the light list — see `fill_light_pairs`.
    ///
    /// # Why the mirror is exact
    ///
    /// Reflecting the scene about the plane `x = 0` maps this light list onto
    /// itself with `fill` swapped: every lit light lands on its own fill twin,
    /// at the same height, the same reach, the same colour and the same cone.
    /// So two mirrored floor points take the same total diffuse — the same sum
    /// in a different order — and, the camera being on that plane and the sun
    /// pointing straight down, the same ambient, the same occlusion and the same
    /// directional term. What is left is the specular lobe, which a fill light
    /// contributes nothing to, and `tests/render_e2e.rs` measures it at each lit
    /// light's highlight against that highlight's mirror.
    ///
    /// The one term the mirror does **not** carry by construction is the
    /// shadow: `crcbl_render::shadow::Selection` refuses a fill light a tile and
    /// hands its twin one. Nothing in this frame casts — the floor is the only
    /// geometry — so both halves are fully lit, and that is a claim rather than
    /// an assumption: `tests/render_e2e.rs` measures a mirrored pair of bands
    /// out where neither highlight reaches and holds them to a tolerance its
    /// own sweep set.
    FillLight,
    /// Topic 43 §3's **alpha-mask cutout**: a masked
    /// plate floating over a small flat floor, under a sun tilted far enough
    /// that the plate's shadow lands clear of the plate's own footprint.
    ///
    /// **The only frame in the tree that discards a fragment.** Every other
    /// scene here shades an opaque surface, so every row's
    /// `crcbl_render::MaterialTable::mode` is `OPAQUE`, `mesh.slang`'s
    /// `alpha_masked` compiled to four targets and cut nothing anywhere, and the
    /// second depth-only pipeline `ForwardRenderer` builds is in no frame's
    /// masked partition and is recorded by no frame at all. A cutout is honoured in three passes and each of them can be wired
    /// to nothing on its own, so this scene separates the three into three
    /// regions of one picture rather than needing three frames:
    ///
    /// * **the colour pass** — the plate's cut half is not drawn, and the floor
    ///   is seen through it;
    /// * **the depth prepass** — the floor seen through the hole is *shaded*.
    ///   The colour pass tests `GreaterOrEqual` with depth writes off against
    ///   the prepass's depth, so a prepass that wrote the plate's whole
    ///   silhouette rejects the floor fragment behind the hole and the hole
    ///   reads as `crcbl_render::forward::SCENE_CLEAR` rather than as floor;
    /// * **the shadow atlas** — the plate's shadow on the floor carries the same
    ///   hole, because the cascade is drawn with that same pipeline.
    ///
    /// # The sun's tilt, and the arithmetic that set it
    ///
    /// The default sun is `(0.4, 0.8, 0.6)` normalised, which offsets a shadow
    /// by `h * (0.4, 0.6) / 0.8` for a caster at height `h` — `(0.375, 0.5625)`
    /// here, and the plate is `0.7` by `0.25`, so most of its shadow would land
    /// under the plate itself where nothing can read it. `alpha_sun` tilts to
    /// `(0, 1, 1)` instead: no `x` component at all, so the shadow moves purely
    /// along `-z` by exactly the caster's height and the mask's cut — which runs
    /// along `z` — is at the same `x` in the plate and in its shadow. At
    /// `ALPHA_PLATE_UP` the slab's shadow covers `z` in `-1.01 ..= -0.49` where
    /// the plate's own footprint is `-0.25 ..= 0.25`: near a quarter of a unit
    /// of lit floor between the two, which is the gap the bands in
    /// `tests/render_e2e.rs` are placed in.
    ///
    /// # What is in the frame, and why each piece is the size it is
    ///
    /// The floor is the cube on `spot_floor`'s plan — scaled and dropped so its
    /// `+Y` face is the plane `y = 0` — but at `ALPHA_FLOOR_SCALE` rather than
    /// that helper's, and the smaller floor is load-bearing: this scene's second
    /// claim needs a region the frame **never drew geometry into**, and a floor
    /// that runs past every edge leaves none. See `alpha_floor`.
    ///
    /// The plate is the same cube scaled flat and wide — see `ALPHA_PLATE_SCALE`
    /// — through a row carrying `crcbl_shaders::mesh::GpuMaterial::ALPHA_MODE_MASK`
    /// and `ALPHA_MASK_LAYER`, whose texels are half transparent and half
    /// opaque at the same RGB. **The same RGB is the point**: a golden in which
    /// the hole were a colour difference rather than an absence would pass every
    /// assertion below while the discard did nothing.
    ///
    /// The camera looks straight down, on `spot_camera`'s terms, so the floor is
    /// a plane at a known scale and a pixel maps to a floor position by a
    /// division.
    AlphaMask,
    /// Topic 43 §2's rung 4, second half: **glTF's
    /// `doubleSided`** — back-face culling off, and the back face lit through a
    /// reversed normal.
    ///
    /// Three flat quads hanging over a floor, seen from straight above and lit
    /// by a sun at 45°. Every one of them is the same single mesh, and that mesh
    /// **faces down**: its authored normal is `-Y` and its winding puts its
    /// front face on the `-Y` side, so the camera and the sun are both behind
    /// it. What differs between the three is the material row and one transform.
    ///
    /// * **The culled one**, on the axis, through a single-sided row. The
    ///   rasteriser drops it in every pass, so the frame shows the floor where
    ///   it is and the floor under it carries no shadow.
    /// * **The double-sided one**, out along `-x`, through a row carrying
    ///   `crcbl_shaders::mesh::GpuMaterial::DOUBLE_SIDED`. It is drawn — that is
    ///   the cull mode — and it is **lit**, which is the reversed normal: a back
    ///   face shaded through its authored `-Y` normal has the sun behind it and
    ///   reads as the ambient term alone.
    /// * **The mirror**, out along `+x` at the same distance, through the
    ///   *single-sided* row and turned over by `double_sided_mirror` so its
    ///   front face is up. Nothing double-sided touches it: it is what a front
    ///   face at that orientation reads, and the double-sided quad has to match
    ///   it.
    ///
    /// # Why the mirror is the reference and not a number
    ///
    /// "Lit rather than ambient" is a threshold somebody has to choose. The
    /// mirror is the same mesh, the same material factors, the same height and
    /// the same distance from the frame's axis on the other side — and the sun
    /// has no `x` component, so under `x → -x` the Lambert term, the
    /// half-vector's `y` and therefore the whole lobe are unchanged. So the two
    /// quads must read the *same brightness*, and a build that drew the back
    /// face without reversing its normal reads the ambient term against a lit
    /// surface.
    ///
    /// # The shadow half, and why it needs an open quad
    ///
    /// A cull mode changes nothing about a closed solid's shadow: whichever face
    /// the light sees, some face of the slab is front-facing to it. An open quad
    /// is where it shows, and this one's front face is away from the sun — so
    /// the single-sided quads' shadows are the claim. The culled one casts
    /// **none**, the double-sided one casts one, and the mirror — whose front
    /// face is towards the sun — casts one as well, which is what says the
    /// shadow pass draws at all and that the difference is the side.
    ///
    /// # What is in the frame, and why each piece is the size it is
    ///
    /// The floor is [`Scene::AlphaMask`]'s exactly — the cube at
    /// `DOUBLE_FLOOR_SCALE`, dropped so its `+Y` face is the plane `y = 0` —
    /// and the camera and the sun are that scene's too, for its reasons: an
    /// overhead camera makes a pixel a floor position by a division, and a sun
    /// with no `x` component moves a shadow purely along `-z` so each quad's
    /// shadow is directly down-frame of it.
    ///
    /// Every quad's edge lands on an integer pixel column and row of the golden
    /// frame — see `DOUBLE_PLATE_HALF_X`, which is
    /// [`Scene::SpecularAa`]'s `SPECULAR_STRIP_PITCH` argument at this
    /// fixture's own scale.
    DoubleSided,
    /// Topic 44's rung 4: **specular antialiasing by
    /// roughness regularisation**, and the one frame in the tree whose normal
    /// field moves faster than the pixel grid samples it.
    ///
    /// A single flat plate seen through a long lens from straight above, with a
    /// conductor's material on it and the sun placed so its highlight lands on
    /// the plate. The plate is geometrically one plane; what varies is the
    /// *authored* vertex normal, and it varies in two ways across the two
    /// halves of the same mesh:
    ///
    /// * the **corrugated band**, `+z` of the centre line, whose normal swings
    ///   by `SPECULAR_SWING` every strip — and a strip is two pixels wide, so
    ///   the mirror direction crosses the sun twice inside distances the frame
    ///   cannot resolve. That is specular aliasing, and it is the one
    ///   aliasing the whole antialiasing ladder is silent about:
    ///   no coverage-based pass can average a signal the shading generated.
    /// * the **control band**, `-z` of it, one quad whose normal is constant.
    ///   `mesh.slang`'s `specular_aa_kernel` returns exactly zero there — one
    ///   normal at every corner interpolates to that same normal, so both
    ///   derivatives are exactly zero — and the band is what says the
    ///   regularisation costs an unregularised surface nothing at all.
    ///
    /// # Why a mesh and not a page
    ///
    /// `crcbl_render::scene::PAGE_EXTENT` is two texels a side and the page is
    /// read through a trilinear sampler, so tiling it tightly enough to alias
    /// is tiling it tightly enough that the mip chain hands the fragment a flat
    /// surface — correct filtering, and nothing left for a kernel to do. A
    /// vertex normal reaches the fragment through the rasteriser's interpolator
    /// instead, which has no such filter, so a mesh is the only fixture in this
    /// engine that can put the signal in front of the kernel at all.
    /// `specular_plate_mesh` is the geometry.
    ///
    /// # Why a conductor
    ///
    /// `metallic` of one removes the diffuse lobe *and* the ambient term, which
    /// multiplies the diffuse albedo — so every lit pixel of this plate is the
    /// specular lobe and nothing else. A band's mean is then the lobe's energy
    /// and its maximum over that mean is how badly the lobe was undersampled,
    /// which is what `tests/render_e2e.rs` reads.
    ///
    /// # What is deliberately switched off
    ///
    /// `RenderEffects::REFLECTIONS`, because
    /// [`crcbl_shaders::ssr::ROUGHNESS_CUTOFF`] is a half and this plate is
    /// smoother than that: a screen-space march would write its own answer into
    /// the very pixels both bands are read out of.
    ///
    /// [`crcbl_shaders::ssr::ROUGHNESS_CUTOFF`]: crate::shaders::ssr::ROUGHNESS_CUTOFF
    SpecularAa,
    /// Topic 46's **screen-space ambient occlusion**:
    /// the inside of a box, looked straight down into, lit almost entirely by
    /// ambient.
    ///
    /// **The only frame in the tree whose subject is a term that darkens nothing
    /// else.** AO multiplies `frame.ambient.rgb` alone, so a scene with a strong
    /// key light shows it as a rounding error: this one turns the sun down to a
    /// trace and leaves the ambient at full, which makes the floor's brightness
    /// very nearly the occlusion value itself.
    ///
    /// It is a scene of its own rather than an occluder added to
    /// [`Scene::Spot`], for [`Scene::SpotShadow`]'s two reasons and a third that
    /// is stronger than either: **the sun points straight down**. A vertical
    /// light casts no shadow from a vertical wall, so the two floor bands
    /// `tests/render_e2e.rs` compares receive identical direct light, identical
    /// ambient and identical Lambert — and the *only* thing left that can
    /// separate them is the occlusion term. Under any other light the
    /// measurement would be a shadow-map result wearing AO's name.
    ///
    /// The geometry is the open box alone — see
    /// `crcbl_shaders::mesh::OPEN_BOX_FACES`, whose five faces point inward —
    /// scaled by `ao_box` into a long narrow **trough**, so that its two long
    /// walls are in frame and its two ends are not. See `ao_camera` for why the
    /// view is straight down and `AO_RUN` for why the trough is not a square
    /// room.
    Ao,
    /// Topic 47's **screen-space reflections**: a
    /// smooth floor with the plain pyramid standing on it, seen from just above
    /// the floor.
    ///
    /// **The case the technique is good at, and the one its determinism section
    /// asks a fixture for**: the reflected content is one large, flat, brightly
    /// lit object, so a driver picking the neighbouring tap at the crossing
    /// fetches very nearly the same colour. A fixture reflecting fine detail
    /// would make the golden a function of which pixel each rasteriser landed
    /// on.
    ///
    /// The floor is the cube through the **tinted** material row, which is the
    /// only row in the demo scene under the pass's roughness cutoff — see
    /// `crcbl_render::scene::PYRAMID_ROUGHNESS`. Everything else in this frame,
    /// the pyramid included, is the untinted row at exactly the cutoff and
    /// therefore weighs zero, so the reflection is the floor's and nothing
    /// else's.
    ///
    /// It is a scene of its own rather than a camera change to [`Scene::Spot`]
    /// for that reason alone: this needs a *smooth* floor, and that scene's is
    /// the neutral row whose whole job is to be what an instance shades through
    /// by omission.
    ///
    /// See `SSR_CAMERA_UP` for why the eye is low — a Fresnel term head-on is a
    /// twenty-fifth — and `ssr_sun` for why the sun has no X component, which is
    /// what makes the two bands beside the reflection its controls.
    Ssr,
    /// Topic 43 §8's sky **in a mirror**: a metallic
    /// floor to the horizon under an atmosphere with a low sun, looked at
    /// level.
    ///
    /// **The frame is one claim and the frame's own symmetry is what makes
    /// it.** The camera looks along `-Z` with no tilt, so the horizon is the
    /// middle row and two floor pixels at mirrored columns of one row reflect
    /// two directions with the *same* elevation and opposite azimuths. Every
    /// term the reflection is multiplied by is therefore equal at the two — the
    /// Fresnel pair, the split-sum's `DFG`, the roughness ramp — and so is
    /// [`crcbl_shaders::sky_prefilter`]'s convolution of the three bands, which
    /// is a function of the direction's `y` alone.
    ///
    /// So the gradient the reflection pass used to reflect an atmosphere with
    /// predicts those two bands as **exactly equal**, and the sky-view LUT does
    /// not: `atmosphere_mirror_sun` sits about 45° to the right of the camera's
    /// forward, so the right-hand band reflects the bright limb beside the sun
    /// and the left-hand one the sky nearly ninety degrees away from it.
    /// `tests/render_e2e.rs`'s `an_atmosphere_mirror_reflects_the_luts_limb` is
    /// what reads the ratio, and the fixture would have nothing to say about
    /// `ssr.slang`'s `sky_environment` without the mirroring.
    ///
    /// # Every measured pixel is the reflection and nothing else
    ///
    /// * The floor is **fully metallic**, so `mesh.slang`'s diffuse albedo is
    ///   exactly zero and neither the flat ambient, the probe grid nor the
    ///   sky's own L1 term can reach it.
    /// * Its light has zero colour and zero ambient — see
    ///   `atmosphere_mirror_sun` — so the specular lobe is zero too, and the
    ///   forward pass leaves the floor black.
    /// * The demo scene authors no probes, so `ssr.slang`'s probe fallback is
    ///   zero and the environment it adds is the sky alone.
    ///
    /// What is left in a floor pixel is `sky_environment × (f0·scale + bias)`,
    /// which is what makes an absolute comparison against the host's own
    /// `SkyView` possible rather than only a ratio.
    ///
    /// Nothing else stands on the floor: an object would be something a ray
    /// could hit, and what these bands are evidence about is the miss.
    AtmosphereMirror,
    /// [`Scene::AtmosphereMirror`]'s plate under a **gradient sky and no
    /// atmosphere**: the same white conductor to the horizon, the same level
    /// camera, the same light, and `crcbl_render::ForwardRenderer::set_sky`'s
    /// three authored bands where that scene has a marched LUT.
    ///
    /// **The frame `ssr.slang`'s early return had never been drawn in.**
    /// `sky_environment` returns `sky_prefiltered`'s bands before it reads the
    /// sky-view LUT whenever `camera.atmosphere.w` is
    /// [`crcbl_shaders::sky::ATMOSPHERE_OFF`](crate::shaders::sky::ATMOSPHERE_OFF),
    /// and that return is what makes a frame with no atmosphere byte-identical
    /// to the one it drew before the LUT existed rather than merely close.
    /// Nothing in the tree could see it: the only other reflective fixture
    /// without an atmosphere is [`Scene::Ssr`], whose sky is
    /// `crcbl_render::Sky::NONE`, so its bands are zero and a LUT that is also
    /// zero blends to the same zero whichever way the shader is written. This
    /// scene is the one that separates them — bands worth reflecting, and no
    /// atmosphere to reflect — so a `sky_environment` that read the LUT anyway
    /// darkens this floor by the share `sharpness_of` gives a near-mirror.
    ///
    /// # Every measured pixel is the reflection and nothing else
    ///
    /// [`Scene::AtmosphereMirror`]'s three reasons, unchanged and for the same
    /// arithmetic: the floor is fully metallic so no diffuse term reaches it,
    /// its light has no colour and no ambient so the specular lobe is zero, and
    /// the demo scene authors no probes so the environment is the sky alone.
    /// What is left in a floor pixel is `sky_prefiltered × (f0·scale + bias)`,
    /// which `tests/render_e2e.rs` predicts absolutely.
    GradientMirror,
    /// Topic 48's **bloom chain**: a flat floor with
    /// one small, very bright patch on it, looked straight down at.
    ///
    /// **The only frame in the tree with content above the display range that is
    /// not spread over the whole picture**, and that is the whole of what a
    /// threshold-free chain needs to show itself. The patch is one material row
    /// away from the floor it sits on — the same mesh, the same plane, the same
    /// normal, the same sun — differing only in a base-colour factor of
    /// `BLOOM_EMITTER_GAIN`, so it is HDR-bright while nothing else in the
    /// frame is and it lights nothing around it.
    ///
    /// **It sits off the frame's centre on the `+X` side**, which is what gives
    /// `tests/render_e2e.rs` its control: the camera looks straight down and the
    /// sun points straight down, so the point at `-x` mirroring a point at `+x`
    /// is the same distance from the eye, carries the same normal and takes
    /// exactly the same direct light, ambient and occlusion. Proximity to the
    /// patch is the only term left that can separate them, and proximity is what
    /// a bloom is.
    ///
    /// It is a scene of its own rather than a bright object added to
    /// [`Scene::Spot`], for [`Scene::Ao`]'s third reason: **the sun points
    /// straight down**, so no shadow and no falloff can be mistaken for a halo.
    /// A patch bright because a light is near it would light its neighbourhood
    /// too, and the ratio would be measuring the falloff.
    ///
    /// See `bloom_camera` for the framing and `BLOOM_BAND_AT` for where the
    /// bands sit.
    Bloom,
    /// Topic 49's **antialiasing resolve**: one flat
    /// slab turned about the view axis, so its silhouette runs diagonally across
    /// a dark frame.
    ///
    /// **The only frame in the tree whose subject is an edge.** Every other
    /// fixture here is about a value — a cone's brightness, a corner's occlusion,
    /// a halo's reach — and a filter that runs over the whole image changes those
    /// by almost nothing. What it changes is the handful of pixels along a
    /// silhouette, so this scene is arranged to have one long silhouette, at a
    /// slope no axis and no diagonal special case covers, between two flat levels
    /// — see this module's `AA_SLAB_TILT` and `aa_sun`.
    ///
    /// **Its golden cannot make the claim**, which is why `tests/render_e2e.rs`
    /// builds this scene twice through [`aa_forward`] instead. A resolve pass
    /// that copied its input would draw a frame with a clean hard edge in it, and
    /// a clean hard edge is what a golden of a slab looks like; only the same
    /// scene without the pass says which one this is.
    ///
    /// It draws with `RenderEffects::DEFAULT_STACK`, which carries
    /// [`crcbl_render::RenderEffects::ANTIALIASING`]: every frame in the tree is
    /// resolved. [`Scene::Bloom`] is the contrast — the lens is *not* in the
    /// default stack, so a fixture that wants it has to add it.
    Aa,
    /// Topic 50's **irradiance probes**: the inside of
    /// a room, looked straight down into, lit by the probe grid and by nothing
    /// else at all.
    ///
    /// The floor has two broad, flat probe-lit regions separated by the grid's
    /// narrow interpolation interval. This keeps the fixture's probe-only mirror
    /// check while confining rasteriser disagreement to the transition instead of
    /// making the entire frame a smooth gradient.
    ///
    /// **The only built-in screenshot fixture that isolates the probe term.**
    /// Slice 1 landed the whole data path with every existing golden
    /// byte-identical, which is exactly what an
    /// additive term that is everywhere zero looks like — so `mesh.slang`'s
    /// `probe_irradiance` and
    /// [`crcbl_shaders::probe::irradiance_at`](crate::shaders::probe::irradiance_at)
    /// were two implementations of one thing with nothing comparing them. This
    /// scene is what compares them: `tests/render_e2e.rs` evaluates the Rust
    /// mirror at the same world positions the device shaded and asserts the two
    /// agree, which needs a frame whose pixels are the probe term and a scene
    /// whose probes it can read. [`probe_grid`] is that scene's rows, public for
    /// that reason.
    ///
    /// # Every measured pixel is the probe term
    ///
    /// * `DirectionalLight::ambient` and its direct colour are exactly zero — see
    ///   `probe_sun` — so neither flat ambient, Lambert, nor the specular lobe can
    ///   contribute on any surface.
    /// * The measured bands are centred a full unit from every wall — twice
    ///   `crcbl_render::ForwardRenderer`'s occlusion radius — so `ssao.slang`
    ///   finds nothing within reach and the occlusion scaling is exactly one.
    ///
    /// What is left is `albedo × probe_irradiance`, which makes an absolute
    /// comparison against the Rust mirror possible rather than only a ratio.
    ///
    /// The geometry is the open box alone — the cube every other forward scene
    /// places is not here, because this frame's whole content is one floor under
    /// one authored environment. See `probe_room` for the room's shape and
    /// `probe_grid` for why the two probes differ in the *direction* their light
    /// arrives from and not in how much of it there is.
    Probes,
    /// `docs/plan/55-water.md` rung 1: **a still pool** over a floor with a deep
    /// and a shallow basin side by side, a sandy shore step at its far edge, a
    /// red post standing out of the deep basin, a sun and a gradient sky.
    ///
    /// The frame `crcbl_render`'s water passes are held to, and every part of
    /// the layout is there for one claim `tests/render_e2e.rs` reads as a
    /// relation between bands of this one frame — see [`still_pool_forward`]'s
    /// module for the layout and why each piece is where it is:
    ///
    /// * the tile floor reads **darker through the deep basin** than through
    ///   the shallow one at the mirrored point, which is the absorption;
    /// * the **shore step reads close to the dry sand** beside it, which is the
    ///   shoreline fade;
    /// * the deep basin **reflects more toward grazing** than head-on, which is
    ///   the Fresnel term over the sky;
    /// * the water just beyond the post does **not** take the post's red, which
    ///   is the refraction's in-front rejection.
    ///
    /// And the one that needs a second frame: the same scene with its body
    /// removed is bit for bit the scene never given one.
    StillPool,
    /// `docs/plan/57-grass.md` rung G1's field of card grass, and the first
    /// milestone of `docs/plan/sample/22-meadow.md`: a hillside of compute-
    /// generated cards under one wind, with a bare path down the middle.
    ///
    /// **The only frame in the tree drawn by an indirect draw whose instance
    /// count a compute pass wrote this frame.** The bucket draws the forward
    /// pass issues read counts `draw_gen.slang` wrote, but their *geometry* is
    /// a mesh a caller placed; every card here was placed by a hash, and a
    /// generation pass that produced nothing at all still draws a plausible
    /// picture — the ground, the sky and the path — which is why the claims in
    /// `tests/render_e2e/grass.rs` read the instance buffer and the draw
    /// arguments as well as the pixels.
    ///
    /// Four quadrants that differ in one thing each, so every claim is a
    /// comparison of two bands alike in everything else — see
    /// [`meadow_forward`]'s module for the layout:
    ///
    /// * the far half's cover is **dense** and the near half's **sparse**, so
    ///   the far tiles' instance counts stand above the near tiles';
    /// * the wind's intensity is full on `x < 0` and **exactly zero** on
    ///   `x > 0`, so every card on the calm side carries a lean of exactly
    ///   zero — the plan's "calm means still", as an equality;
    /// * the bare path between them is wider than the intensity layer's blend,
    ///   which is what makes that an equality rather than a threshold.
    ///
    /// And the one that needs a second frame: the same scene with its field
    /// removed is bit for bit the scene never given one.
    Meadow,
    /// `docs/plan/57-grass.md` rung G3's look: [`Scene::Meadow`]'s field with
    /// every blade row drawn as Acerola's shells, fins standing where the
    /// hillside is seen edge-on, and decision 4's stylised levers pulled.
    ///
    /// **A scene of its own rather than a change to [`Scene::Meadow`]**, for two
    /// reasons. The card golden is rung G1's claim and its cross-driver residue
    /// was measured against that picture; and the claims this scene is graded on
    /// are relations *between* the two looks of one field — the same placement
    /// read back from both, strands where a card field of that placement draws
    /// none — which need both frames to exist.
    ///
    /// The frame's claims are in `tests/render_e2e/grass_shells.rs`: the
    /// placement bit-identical to the card meadow's, calm shells upright to the
    /// pixel, and fins filling the far hillside the bare stack leaves open.
    MeadowShells,
    /// `docs/plan/57-grass.md` rung G2's realistic look: the meadow's hillside
    /// under a field of mesh blades — a Bézier per blade, fifteen vertices near
    /// the camera and seven past [`MEADOW_BLADE_LOD`]'s switch, which lands
    /// mid-frame so both levels and the band between them are in the picture,
    /// tilted, bowed, rounded, clumped and coloured by their clumps.
    ///
    /// **A scene of its own**, on [`Scene::MeadowShells`]' terms, and with a
    /// field of its own: four times as many cells over the same hillside —
    /// [`MEADOW_BLADE_TILES`] of [`MEADOW_BLADE_TILE_SIZE`] — and blades a
    /// couple of centimetres wide where a card is a tuft. The same cover map,
    /// ground, reach and wind as the card meadow, so the quadrants its claims
    /// compare are the same quadrants.
    ///
    /// The frame's claims are in `tests/render_e2e/grass_blades.rs`: the
    /// placement bit-identical across all three looks of this field, no pop
    /// where a blade crosses the level switch, edge-on blades at least a pixel
    /// wide, clumps a measured structure in the colours, and calm blades
    /// upright to the pixel.
    MeadowBlades,
    /// Topic 03 §3.3's occlusion cull, with
    /// something to cull: two walls across a floor, a field of crates between
    /// them, rows of pyramids behind the back one and a walker leaving the front
    /// one's shadow — frame [`OCCLUDERS_GOLDEN_FRAME`] of the camera path
    /// [`occluders_camera`] describes, drawn with the cull on.
    ///
    /// **One frame cannot show the cull hiding anything**: its first phase has
    /// no previous frame to test against. What the golden holds is the scene and
    /// the pipelines — every backend builds and runs the occlusion passes here —
    /// and `tests/mesh_e2e/occlusion_cull.rs` is where the path is walked and the
    /// frames with the cull on are held to the frames with it off.
    Occluders,
    /// Rectangles, an outline and glyph-atlas text through [`UiRenderer`]:
    /// `ui.slang`.
    Ui,
    /// UI rung 1's draw-list primitives through
    /// [`UiRenderer`]: two analytic rounded rectangles, a clipped image quad and
    /// a nine-slice, from pictures registered after the renderer was built — so
    /// the frame carries the image atlas's in-frame upload too. See
    /// [`ui_primitives_layout`] for what each part is for.
    UiPrimitives,
    /// UI rungs 2 and 3's element tree through
    /// [`UiRenderer`]: nested flex rows and columns with gaps and padding, an
    /// absolutely positioned overlay and a clipped overflow, laid out by Taffy.
    /// See [`ui_tree_layout`] for what each part is for.
    UiTree,
    /// UI rung 4's stylesheets through [`UiRenderer`]:
    /// a panel themed by custom properties, one of two buttons hovered by the
    /// scene's pointer, an id rule beating a later class rule, and labels that
    /// inherit their colour or fall back to one. See [`ui_style_layout`] for
    /// what each part is for.
    UiStyle,
    /// UI rung 5's real fonts through [`UiRenderer`]:
    /// a paragraph wrapped to a fixed width, one word at two sizes, a kerned
    /// pair beside the same glyphs unkerned, and centred text, all in the
    /// committed font through the glyph atlas. See `ui_text_layout` for what
    /// each part is for.
    ///
    /// **Needs this crate's `parsed-font` feature**, which is what links the
    /// committed font at all; without it the scene is refused when it opens,
    /// with [`OffscreenError::Unusable`], rather than drawn in some other font.
    UiText,
    /// UI rung 6's focus through [`UiRenderer`]: a
    /// scripted pad walks a grid of buttons, opens a modal and scrolls a list
    /// inside it to a row that starts out of view, and a step toward the grid
    /// is refused. See [`ui_focus_layout`] for what each part is for.
    UiFocus,
    /// UI rung 7's widget set through [`UiRenderer`]:
    /// a button, a checkbox, two sliders, a drag-value, two collapsing
    /// headers, a tree, a split pane and a virtualized list, styled by
    /// `default.css` and driven by a scripted pointer and pad. See
    /// [`ui_widgets_layout`] for what each part is for.
    UiWidgets,
    /// UI rung 8a's editor-grade surfaces through
    /// [`UiRenderer`]: a virtualized outliner scrolled to the row the pad walked
    /// to with one row selected, a tab strip showing one pane, and a dockable
    /// splitter layout whose outer divider a drag moved, styled by
    /// `default.css`. See [`ui_layout_layout`] for what each part is for.
    UiLayout,
    /// UI rung 8's reflection-driven property inspector
    /// through [`UiRenderer`]: one row per field of a component, an open group
    /// beside a shut one, a three-component vector on one row through a
    /// per-type override, and a drag-value the script engaged and stepped past
    /// the end of its field's range, styled by `default.css`. See
    /// [`ui_inspector_layout`] for what each part is for.
    UiInspector,
    /// UI rung 7's single-line text input through
    /// [`UiRenderer`]: an engaged input scrolled to the end of a long line, a
    /// selection a held drag is making, a placeholder and a masked value,
    /// styled by `default.css`. See [`ui_text_input_layout`] for what each part
    /// is for.
    UiTextInput,
}

/// How far from the cube's own column each pyramid sits, in world units.
///
/// The camera is two units back with a 60° vertical field of view, so at
/// `z = 0` the frame is about 2.3 units tall and 3.1 wide at 4:3. The cube
/// spans `±0.5` and each pyramid `±0.4`, so a column at `±1.05` sits fully
/// inside the frame with a gap on both sides of it — and a gap is what makes
/// "the pyramid drew the cube's vertices" a visibly different picture rather
/// than an overlap.
const PYRAMID_COLUMN: f32 = 1.05;

/// How far above or below the cube's own row each pyramid sits.
///
/// The pyramids used to share the cube's row, and a **third** of them is what
/// moved them off it: two rows are what a scene needs to hold two pairs, and
/// there is no room for a third column — the cube is 0.5 wide and each pyramid
/// 0.4, so a fourth object beside them would leave the frame.
///
/// `0.55` is what fits. A pyramid spans `-0.4 ..= 0.5` about its own origin and
/// the frame is `±1.15` tall, so a row at `+0.55` reaches `1.05` and one at
/// `-0.55` reaches `-0.95`: both inside, with `0.2` of clear sky between the
/// rows so no two pyramids touch.
const PYRAMID_ROW: f32 = 0.55;

/// Where [`Scene::Cube`] puts the plain pyramid: top left.
///
/// It is the one both other pyramids are compared against, and its material is
/// the untinted, untextured row — so each of the two below differs from *this*
/// object in exactly one material column.
const PYRAMID_AT: glam::Vec3 = glam::Vec3::new(-PYRAMID_COLUMN, PYRAMID_ROW, 0.0);

/// Where [`Scene::Cube`] puts the **factor** pyramid: top right, beside
/// [`PYRAMID_AT`].
///
/// The two are the same mesh at the same orientation and the same size, and the
/// only field their instances differ in is the material id — which is the whole
/// of what makes this frame evidence about §3.2's material table. A frame in
/// which the two pyramids are the same colour is a frame where that id indexed
/// nothing, and it is a *visibly* different frame rather than a subtly wrong
/// one.
///
/// Beside it rather than anywhere else so the difference is read across a row:
/// the two are at the same height, lit by the same directional light, and the
/// only thing that can make them different colours is the factor in the row
/// their id names.
const TINTED_PYRAMID_AT: glam::Vec3 = glam::Vec3::new(PYRAMID_COLUMN, PYRAMID_ROW, 0.0);

/// Where [`Scene::Cube`] puts the **texture** pyramid: below [`PYRAMID_AT`].
///
/// [`TINTED_PYRAMID_AT`]'s argument moved one column of the material row along.
/// This instance's material has [`PYRAMID_AT`]'s factor exactly and a different
/// base-colour page layer, so the pair above and below each other is the
/// observable for §3.2's *texture indices* where the pair across the top row is
/// the observable for its *factors*.
///
/// The layer it names is four unequal texels rather than a flat colour, so this
/// pyramid's faces are quartered where the plain one's are flat — which means
/// the frame also fails if the texture coordinate never reached the fragment
/// stage, not only if the index did.
///
/// Below rather than beside, because there is no third column: see
/// [`PYRAMID_ROW`]. The bottom-right corner is left empty for the same reason a
/// fourth pyramid would prove nothing new — a row differing in *both* columns
/// is a picture neither pair could be told from.
const TEXTURED_PYRAMID_AT: glam::Vec3 = glam::Vec3::new(-PYRAMID_COLUMN, -PYRAMID_ROW, 0.0);

/// [`DirectionalLight::default`] at `key` of its brightness and `ambient` of its
/// ambient, for a scene whose subject is the lights beside the sun.
///
/// **Turned down rather than removed**, and that is a claim each of those scenes
/// makes: the sun is a row of the same list the punctual lights are rows of, so
/// a frame in which it stopped contributing would be as wrong as one in which
/// they did.
///
/// Two factors rather than one because the ambient does a different job — it is
/// what keeps a face turned away from every light dark rather than black — and a
/// scene wants to dim the key light much further than the floor under it.
fn dimmed_sun(key: f32, ambient: f32) -> crcbl_render::DirectionalLight {
    let bright = crcbl_render::DirectionalLight::default();
    crcbl_render::DirectionalLight {
        direction: bright.direction,
        color: bright.color * key,
        ambient: bright.ambient * ambient,
    }
}

/// One authored quad `side` world units on a side, centred on the origin in the
/// plane `y = 0` and facing `+Y`, with a white vertex tint.
///
/// [`atmosphere_mirror_mesh`](sky::atmosphere_mirror_mesh)'s plate at any size, for the fixtures that lay
/// neutral floors and walls out of it — [`Scene::StillPool`] places it scaled
/// and turned. What the paragraphs on that function say about the tint and the
/// cluster hold for every caller.
fn plate_mesh(label: &'static str, side: f32) -> crate::render::scene::MeshDesc<'static> {
    use crate::shaders::mesh::MeshVertex;
    use crate::shaders::meshlet::{MeshClusters, Meshlet};

    let range = crate::shaders::mesh::demo_uv_range();
    let tint = [1.0, 1.0, 1.0, 1.0];
    let normal = [0.0, 1.0, 0.0];
    let half = 0.5 * side;
    // `crcbl_shaders::mesh`'s `+Y` face corner order, which `0 1 2, 0 2 3`
    // winds counter-clockwise seen from above.
    let corners = [
        [-half, 0.0, half],
        [half, 0.0, half],
        [half, 0.0, -half],
        [-half, 0.0, -half],
    ];
    let vertices: Vec<MeshVertex> = corners
        .iter()
        .zip(&SPECULAR_QUAD_UV)
        .map(|(corner, uv)| MeshVertex::from_normal(*corner, normal, tint, *uv, &range))
        .collect();

    let mut clusters = MeshClusters::default();
    // `specular_cluster_bounds` already writes the `+Y` axis and the cutoff of
    // one that a single flat quad in this plane has exactly.
    let bounds = specular_cluster_bounds(&corners);
    clusters.clusters.push(
        Meshlet::new(0, 4, 0, 2, bounds)
            .unwrap_or_else(|error| unreachable!("four vertices of fixture geometry: {error}")),
    );
    clusters.vertices.extend_from_slice(&[0, 1, 2, 3]);
    clusters.corners.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    clusters
        .check(vertices.len())
        .unwrap_or_else(|fault| unreachable!("the fixture's own cluster is in range: {fault}"));

    crate::render::scene::MeshDesc {
        label: std::borrow::Cow::Borrowed(label),
        geometry: crate::render::scene::Geometry::Flat {
            vertices: std::borrow::Cow::Owned(crate::shaders::mesh::vertex_bytes(&vertices)),
            uv_range: range,
            indices: std::borrow::Cow::Owned(vec![0u32, 1, 2, 0, 2, 3]),
            clusters,
            // No authored tangents, on `specular_plate_mesh`'s terms.
            flags: 0,
        },
    }
}

/// The four texture coordinates every quad of
/// [`specular_plate_mesh`](specular::specular_plate_mesh) carries,
/// in the corner order the `+Y` face of `crcbl_shaders::mesh::FACES` uses.
///
/// The plate names no page, so nothing samples through these — they are here
/// because a vertex has a UV lane and [`demo_uv_range`] is what it is quantised
/// against, and the unit square is the range that module declares.
///
/// [`demo_uv_range`]: crcbl_shaders::mesh::demo_uv_range
const SPECULAR_QUAD_UV: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

/// The bounding sphere and normal cone of a run of this plate's vertices.
///
/// Every triangle of the plate is in the plane `y = 0` and wound the same way,
/// so the cone is exact rather than conservative: one axis, and a cutoff of one
/// meaning "every triangle faces exactly here". The **geometric** normal, which
/// is what a cluster cone is about — the authored normals swing either side of
/// it and no cull reads them.
fn specular_cluster_bounds(positions: &[[f32; 3]]) -> crate::shaders::meshlet::ClusterBounds {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for position in positions {
        for axis in 0..3 {
            min[axis] = min[axis].min(position[axis]);
            max[axis] = max[axis].max(position[axis]);
        }
    }
    let center = [
        0.5 * (min[0] + max[0]),
        0.5 * (min[1] + max[1]),
        0.5 * (min[2] + max[2]),
    ];
    let mut radius: f32 = 0.0;
    for position in positions {
        let offset = [
            position[0] - center[0],
            position[1] - center[1],
            position[2] - center[2],
        ];
        radius = radius
            .max((offset[0] * offset[0] + offset[1] * offset[1] + offset[2] * offset[2]).sqrt());
    }
    crate::shaders::meshlet::ClusterBounds {
        center,
        radius,
        cone_axis: [0.0, 1.0, 0.0],
        cone_cutoff: 1.0,
    }
}

/// How far past the patch's near edge [`Scene::Dunes`]'s camera stands, and how
/// far up.
///
/// The same arrangement `crcbl-vk`'s `dunes_camera` uses and
/// `crcbl_shaders::cluster_dag`'s receding-patch test reads its histograms from:
/// the patch is centred on the origin in `x` and `z` with its height on `y`, so
/// an eye at negative `z` and a small `y` is a viewer standing at one end of a
/// ground plane whose far edge is tens of times further away than its near one.
const DUNES_CAMERA_BACK: f32 = 2.0;
const DUNES_CAMERA_UP: f32 = 4.0;

/// The camera [`Scene::Dunes`] is drawn with.
///
/// **Perspective**, and that is not decoration: the metric divides a projected
/// error by the distance to a group's sphere, an orthographic projection has no
/// such falloff, and `ForwardRenderer` answers that honestly by selecting the
/// base level whole. A scene meant to show a level being *chosen* has to have a
/// distance term to choose by.
fn dunes_camera() -> Camera {
    Camera {
        eye: glam::Vec3::new(
            0.0,
            DUNES_CAMERA_UP,
            -crcbl_shaders::dunes::DUNES_EXTENT - DUNES_CAMERA_BACK,
        ),
        target: glam::Vec3::ZERO,
        up: glam::Vec3::Y,
        projection: Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        },
    }
}

/// A forward scene an **application** built for itself: what to draw, where it
/// is seen from, and the sun it stands under.
///
/// The way in for a caller whose room is not one of the [`Scene`] variants —
/// `apps/lantern` is the first, and the reason this exists. Everything below the
/// renderer is the same offscreen path either way: the surface, the adapter
/// pin, the ring, the barriers around the readback and the row unpadding are
/// [`OffscreenSetup`]'s, and a sample rebuilding them for itself is
/// `docs/samples.md` rule 1's "reaching around the facade".
///
/// The renderer is the application's because
/// [`ForwardRenderer::with_scene`](crate::render::ForwardRenderer::with_scene)
/// is: the description, the material rows, the page and the instances are all
/// the caller's, and there is no shape this module could take that would not be
/// a second scene vocabulary beside `crcbl_render::scene`.
///
/// # The punctual lights are not here
///
/// They are already the renderer's, through
/// [`ForwardRenderer::set_lights`](crate::render::ForwardRenderer::set_lights),
/// and a field here would be a second place for them to be set — the sun is
/// separate only because
/// [`begin_frame`](crate::render::ForwardRenderer::begin_frame) takes it as an
/// argument.
#[allow(missing_debug_implementations)]
pub struct ForwardScene {
    /// Where the frame is seen from.
    pub camera: Camera,
    /// The sun it is lit by — the light that owns the ambient term and the
    /// shadow cascades.
    pub sun: DirectionalLight,
    /// The renderer, built and filled by the caller.
    ///
    /// Boxed because it is much the largest thing here: it carries the geometry
    /// pools and the instance ring, and moving one by value is a memcpy of all
    /// of it.
    pub renderer: Box<ForwardRenderer>,
}

impl From<ForwardScene> for SceneState {
    fn from(scene: ForwardScene) -> Self {
        Self::Forward {
            camera: scene.camera,
            light: scene.sun,
            renderer: scene.renderer,
        }
    }
}

/// The renderer, and the content, for the scene being drawn.
///
/// One variant per [`Scene`], plus the [`ForwardScene`] an application supplies;
/// the frame's per-scene work is the three arms of
/// `OffscreenSetup::draw_and_readback` and nothing else keys off it.
enum SceneState {
    /// Every scene drawn through [`ForwardRenderer`]: one camera, one sun and
    /// one set of residents, differing in what is put in the scene and where the
    /// camera stands.
    Forward {
        camera: Camera,
        light: DirectionalLight,
        /// Boxed because it is much the largest of the three: it carries the
        /// geometry pools and the instance ring, and an unboxed variant would
        /// make every `SceneState` — including the two small ones — that size.
        renderer: Box<ForwardRenderer>,
    },
    Sprite {
        /// Boxed for [`Forward`](Self::Forward)'s reason too: unboxed it sits
        /// close enough to clippy's `large_enum_variant` limit that one more
        /// field on the renderer trips it.
        renderer: Box<SpriteRenderer>,
        sheets: [SheetId; 2],
    },
    Ui {
        /// Boxed for [`Forward`](Self::Forward)'s reason, on a smaller scale:
        /// the menu skin and the image atlas it owns make it the next largest.
        renderer: Box<UiRenderer>,
        atlas: FontAtlas,
        content: UiContent,
    },
}

/// Which of the UI scenes a [`SceneState::Ui`] draws.
enum UiContent {
    /// [`Scene::Ui`]'s widgets.
    Widgets,
    /// [`Scene::UiPrimitives`], with its registered pictures.
    Primitives(UiPrimitivesImages),
    /// [`Scene::UiTree`]'s laid-out panel.
    Tree,
    /// [`Scene::UiStyle`]'s styled panel.
    Style,
    /// [`Scene::UiText`]'s text.
    #[cfg(feature = "parsed-font")]
    Text,
    /// [`Scene::UiFocus`]'s focused page.
    Focus,
    /// [`Scene::UiWidgets`]'s widget set.
    WidgetSet,
    /// [`Scene::UiTextInput`]'s text inputs.
    TextInput,
    /// [`Scene::UiLayout`]'s outliner, tabs and dock.
    Layout,
    /// [`Scene::UiInspector`]'s property panel.
    Inspector,
}

/// Puts one of the demo scene's meshes in the frame at `model`.
///
/// **Insertion order is the caller's and it is load-bearing**, so every scene
/// below places its objects in the order the frame has always held them — the
/// cube first, then whatever stands on it. The slot an object lands in is
/// topic 25's hysteresis key, and it is what kept the goldens still
/// when the five demo setters that used to do this were retired.
///
/// The insert cannot fail here: the pool is
/// [`Capacities::instances`](crate::render::Capacities::instances) wide and no
/// scene here places more than three objects.
fn place(renderer: &mut ForwardRenderer, mesh: usize, material: usize, model: glam::Mat4) {
    renderer
        .add_instance(&InstanceDesc {
            mesh,
            material,
            transform: model,
        })
        .expect("an instance pool of thousands has room for a screenshot scene");
}

/// The demo scene's cube, placed **before anything else**.
///
/// Every forward scene here draws it but [`Scene::Probes`], whose room is the
/// open box alone — as the subject in [`Scene::Cube`], as the floor in
/// [`Scene::Spot`] and its two shadow siblings, and parked out of frame in
/// [`Scene::Ao`]. The renderer used to insert it at build and rewrite it from
/// every `begin_frame`; it is an ordinary instance now, so the caller places it,
/// and placing it first is what keeps it in the pool slot it has always had.
fn place_cube(renderer: &mut ForwardRenderer, model: glam::Mat4) {
    place(renderer, DEMO_CUBE, DEMO_UNTINTED, model);
}

/// The three pyramids [`Scene::Cube`] and [`Scene::Lights`] both stand on the
/// cube, in the order and the rows they have always carried.
///
/// One helper because the two scenes are the same geometry on purpose — their
/// goldens differ in the light list and in nothing else — so a transform or a
/// row that moved in one and not the other would make that pair prove nothing.
fn place_pyramids(renderer: &mut ForwardRenderer) {
    place(
        renderer,
        DEMO_PYRAMID,
        DEMO_UNTINTED,
        glam::Mat4::from_translation(PYRAMID_AT),
    );
    place(
        renderer,
        DEMO_PYRAMID,
        DEMO_TINTED,
        glam::Mat4::from_translation(TINTED_PYRAMID_AT),
    );
    place(
        renderer,
        DEMO_PYRAMID,
        DEMO_TEXTURED,
        glam::Mat4::from_translation(TEXTURED_PYRAMID_AT),
    );
}

impl SceneState {
    /// What this scene's renderer recorded for the frame just drawn.
    ///
    /// One renderer per scene, so this is that renderer's own
    /// [`counters`](ForwardRenderer::counters) rather than a sum — a game adds
    /// up several, and this module draws exactly one thing.
    fn counters(&self) -> FrameCounters {
        match self {
            Self::Forward { renderer, .. } => renderer.counters(),
            Self::Sprite { renderer, .. } => renderer.counters(),
            Self::Ui { renderer, .. } => renderer.counters(),
        }
    }

    /// Releases the scene's GPU resources. The device must be idle.
    fn destroy(self, device: &dyn Device) {
        match self {
            Self::Forward { renderer, .. } => renderer.destroy(device),
            Self::Sprite { renderer, .. } => renderer.destroy(device),
            Self::Ui { renderer, .. } => renderer.destroy(device),
        }
    }
}

// ---------------------------------------------------------------------------
// OffscreenSetup
// ---------------------------------------------------------------------------

/// The largest edge, in pixels, an offscreen frame may have.
///
/// 16384 is `maxImageDimension2D` on every implementation the engine targets,
/// so anything past it would be refused by swapchain creation anyway — but
/// only *after* this module had already tried to allocate a host-visible
/// staging buffer for it. `16384x16384` RGBA8 is one gibibyte, which is the
/// most this path will ever ask an allocator for.
///
/// The CLI checks `--size` against this at parse time so an absurd request is
/// a bad *invocation* (exit 2) rather than a failed command;
/// `OffscreenSetup::request` (and `open` over it) checks it again because a
/// library may not have gone through the CLI.
pub const MAX_DIMENSION: u32 = 16_384;

pub use crcbl_app::readback::READBACK_ROW_ALIGNMENT;
pub(crate) use crcbl_app::readback::{ReadbackLayout, compact_rows, record_image_readback};

/// How long `OffscreenSetup::draw_and_readback` waits for the copy to land.
///
/// A hang detector, not a performance claim: it separates a copy that will
/// never land from one that is merely slow. Generous because an offscreen ring
/// on a software rasteriser can take hundreds of milliseconds for a single
/// frame, and several seconds for a grass frame on a CI runner that is running
/// other GPU tests beside it — WARP and lavapipe each overran a ten-second
/// budget on a grass frame on 2026-09-30 and passed on rerun. Public because the two error paths that mention it are public, and a deadline a
/// caller can be hit by is one it should be able to read.
pub const READBACK_DEADLINE: Duration = Duration::from_secs(30);

#[cfg(test)]
mod tests;
