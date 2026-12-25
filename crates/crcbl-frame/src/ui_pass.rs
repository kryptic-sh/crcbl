//! UI compositing pass: renders a [`DrawList`](crcbl_ui::DrawList) on top of the target.
//!
//! ```text
//! UiRenderer ──begin_frame──▶ uploads vertex/index buffers from DrawList,
//!      │                     rasterising the glyphs its runs miss, and stages
//!      │                     what changed in the image atlas and glyph pages
//!      │
//!      └──add_passes──▶ [ui-images] ─▶ [ui-glyphs] ─▶ ui-composite ─▶ ui-overlay
//!                       a copy when either atlas changed, then two
//!                       alpha-blended passes onto the same target, after the
//!                       tonemap — and after every pass that writes a texture
//!                       the draw list samples; an opacity group cuts its half
//!                       into more, around `ui-opacity` passes into its layer
//! ```
//!
//! The UI pass uses the same target as the tonemap pass, compositing on top
//! with alpha blending. The bitmap font's atlas is a static R8_UNORM texture
//! uploaded once at creation.
//!
//! # Glyph pages upload what changed, the same way
//!
//! [`DrawList::glyphs`](crcbl_ui::DrawList::glyphs) runs draw from the renderer's own [`GlyphAtlas`], which
//! [`begin_frame`](UiRenderer::begin_frame) starts a frame of and rasterises into
//! while it tessellates. Its pages are the layers of one `R8Unorm` `D2Array`
//! image bound at [`GLYPH_PAGES_BINDING`] — every page the atlas may open,
//! allocated at start-up, because a WebGPU texture cannot grow in place and one
//! image is one binding on every backend. What a frame rasterised is staged per
//! page as a dirty rectangle and copied by a `ui-glyphs` copy pass, exactly as
//! the image atlas's `ui-images` is.
//!
//! # The image atlas uploads what changed, inside the frame
//!
//! Beside the glyph atlas the pass binds a second page: the
//! [`ImageAtlas`] this renderer owns, `Rgba8UnormSrgb` and sampled through a
//! linear sampler, which is what [`DrawList::image`](crcbl_ui::DrawList::image) and
//! [`DrawList::nine_slice`](crcbl_ui::DrawList::nine_slice) draw from. The page is built with the renderer,
//! like the glyphs, as [`upload_cleared_texture`](crate::upload_cleared_texture)
//! builds one, in the one submission that uploads every start-up texture:
//! zeroed on the GPU, with only the rectangle of the pictures registered before it
//! ([`with_images`](UiRenderer::with_images)) staged from the host. An image
//! registered after that — through
//! [`images_mut`](UiRenderer::images_mut) — marks a rectangle of the page
//! dirty, and the next [`begin_frame`](UiRenderer::begin_frame) stages just that
//! rectangle into a host-visible buffer. [`add_passes`](UiRenderer::add_passes)
//! then records the copy as a `ui-images` copy pass ahead of the draws, with the
//! page imported so the graph emits the transitions around it: a copy recorded
//! mid-frame outside [`RenderGraph`](crate::graph::RenderGraph) would be a barrier outside the graph, which
//! is the one rule `crate`'s docs forbid. A frame with nothing dirty stages
//! nothing, imports nothing and adds no pass.
//!
//! # Colour glyphs are pictures in the image atlas
//!
//! A glyph run's colour glyphs — emoji from a CBDT, sbix or COLR font — are
//! drawn as image quads, not coverage: the tessellation
//! ([`DrawList::to_triangles_with_colors`](crcbl_ui::DrawList::to_triangles_with_colors)) rasterises each into the image
//! atlas through a [`ColorGlyphCache`] this renderer owns, and the images it
//! registered are staged after it, in the same frame. So every list drawn here
//! shows colour emoji with no call of its caller's;
//! [`DrawList::resolve_color_glyphs`](crcbl_ui::DrawList::resolve_color_glyphs) is for a renderer of its own. The glyphs
//! are the atlas's evictable images ([`ImageAtlas::register_evictable`]): a
//! picture registered through [`images_mut`](UiRenderer::images_mut) that
//! finds the page full of emoji takes the room of those the last frame did
//! not draw, so emoji never crowd out an application's icons, and the
//! application's pictures are never evicted.
//!
//! # The menu is in the draw list
//!
//! A [`DrawList`](crcbl_ui::DrawList) carries the game's HUD **and** the engine's overlays — the
//! menu, the debug panel, the console — and [`DrawList::begin_overlay`](crcbl_ui::DrawList::begin_overlay) marks
//! where one ends and the other begins. `crcbl_render`'s `UiRenderer`
//! registers the menu's art in this renderer's image atlas at start-up, through
//! [`with_images`](UiRenderer::with_images), and
//! [`Menu::render`](crcbl_ui::menu::Menu::render) pushes the scrim, the
//! frame and the buttons ahead of the labels, so the scrim dims the HUD and the
//! labels stay legible over the panel because that is the order they went in.
//!
//! It used to be a sprite pass of its own, sandwiched between the draw list's
//! two halves by this module, because this pass had no textured quad. The two
//! halves are still two passes, `ui-composite` and `ui-overlay`, drawn back to
//! back; nothing is between them any more.
//!
//! # A texture the renderer drew, sampled by a UI rectangle
//!
//! [`DrawList::texture`](crcbl_ui::DrawList::texture) names a picture by a caller-chosen
//! [`TextureId`](crcbl_ui::TextureId) rather than by atlas texels, and
//! [`add_passes_with_textures`](UiRenderer::add_passes_with_textures) is where
//! the name meets an image: a [`UiTexture`] pairs it with an [`ImageId`](crate::graph::ImageId) of the
//! same graph — a view's target, typically, which is how an editor viewport or
//! a picture-in-picture is drawn inside the UI rather than under it.
//!
//! **The graph puts the barrier; the caller puts the order.** Each half that
//! samples a texture declares a
//! [`read_image`](crate::graph::PassBuilder::read_image) of it, so the graph
//! emits the transition from whatever state the pass that drew it left it in
//! — its attachment state — to `ShaderRead` between the two. The graph runs
//! passes in the order they were declared and never reorders them, so the
//! caller adds the passes that draw the image before these, as it adds the
//! scene before the UI.
//!
//! **Bound per draw, at set 1.** WebGPU has no array of textures to index, so
//! the portable shape is the sprite pass's per-sheet one: `ui.slang` samples a
//! lone `boundTexture` at set 1, the draw list's expansion reports the index
//! runs that use one ([`TextureRun`]), and a half is drawn as one draw per run
//! plus one per stretch between runs, with a transparent 1×1 bound at set 1
//! for the stretches. A list with no texture in it is still one draw a half. A
//! texture the list names and the call was not handed binds the transparent
//! 1×1 too, so it draws nothing rather than whatever was bound last. Each
//! image's group is built once and kept while frames keep sampling it — see
//! `textures::TextureGroups`.
//!
//! # An opacity group is a layer the graph pools
//!
//! [`DrawList::push_opacity`](crcbl_ui::DrawList::push_opacity) groups are drawn into a layer each — a transient
//! image of the graph, `Rgba16Float` and the target's size — and blended back
//! as one quad through a second pipeline that blends premultiplied colour,
//! with `ui.slang` unchanged. A half with a group in it is more than one pass:
//! `opacity`'s module docs have the order and why the layer is the size it is.
//! A frame with no group records exactly the passes it always did.
//!
//! # Per-pass constants are a uniform buffer, on every tier
//!
//! `ui.slang` needs one thing from the CPU each pass — the framebuffer size it
//! divides by to reach NDC — and it takes it from a uniform buffer bound at
//! [`CONSTANTS_BINDING`] of the frame's existing bind group. One per frame in
//! flight, written on the CPU while the pass body records; the pass records no
//! `push_constants` at all.
//!
//! **That is a deliberate refusal of a tier split.** A push constant would
//! deliver the same eight bytes with one indirection fewer, and **WebGPU has no
//! push constants at all** — so it would have made this pass the smallest
//! possible instance of stage 3's old Tier A / Tier B
//! axis, chosen from
//! [`Features::PUSH_CONSTANTS`](crcbl_hal::Features::PUSH_CONSTANTS). It did,
//! until 2026-08: there was a `ConstantDelivery` enum here, two branches through
//! every layout and buffer this file creates, and — because one Slang entry
//! point reads either a `[[vk::push_constant]]` block or a `[[vk::binding]]`ed
//! one, never both — a whole second shader source, `ui_tier_b.slang`, kept in
//! step with `ui.slang` by a comment. `sprite.slang` had already declined the same trade for the same
//! reason; `crates/crcbl-shaders/shaders/ui.slang`'s header carries the
//! argument. What is left is one source, one artifact per target, and one path
//! through this file.
//!
//! **Not** a dynamic offset, even though the seam has `dynamic_offsets` on
//! [`bind_group`](crcbl_hal::CommandEncoder::bind_group) and
//! [`BindingKind::UniformBuffer`](crcbl_hal::BindingKind::UniformBuffer) documents it as *the* portable substitute for
//! a push constant. A dynamic offset buys one buffer sliced per draw; this pass
//! has exactly one draw per frame and already owns one bind group per frame in
//! flight, so the offset would always be zero and the only thing it would add is
//! a way to get it wrong. P7's per-bucket constants are where that vocabulary
//! earns its keep, and the layout here does not foreclose it — `dynamic: false`
//! becomes `dynamic: true` and the offset joins the `bind_group` call.
//!
//! `wgsl/ui.wgsl` declares `@binding(3) @group(0) var<uniform> constants_0`,
//! which is what makes it WGSL a browser will accept: the push-constant form
//! lowered to a module-scope `var<uniform>` with no `@group`/`@binding` at all,
//! which `naga` rejects outright, so the only backend that ingests WGSL —
//! `crcbl-webgpu`, on a WebGPU with no
//! [`PUSH_CONSTANTS`](crcbl_hal::Features::PUSH_CONSTANTS) at all — could not
//! create the module.

use crcbl_hal::{
    BindGroupEntry, BindGroupHandle, BindGroupLayoutHandle, BindingResource, BufferHandle, Format,
    GraphicsPipelineHandle, ImageViewHandle, PipelineLayoutHandle, SamplerHandle,
};

use crcbl_ui::draw_list::{OpacityRun, TextureRun};
use crcbl_ui::font::atlas::GlyphAtlas;
use crcbl_ui::font::color::ColorGlyphCache;
use crcbl_ui::image::{ImageAtlas, TexelRect};

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::texture::{PendingUpload, UploadedTexture};

mod build;
mod opacity;
mod record;
mod textures;

use textures::TextureGroups;
pub use textures::UiTexture;

/// The constant block matching `ui.slang`'s `UiConstants`.
///
/// `viewport` is the framebuffer size in pixels (width, height). The shader
/// divides position by viewport and maps to NDC.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct UiConstants {
    viewport: [f32; 2],
}

/// The binding number the constants buffer occupies, after the atlas (0), its
/// sampler (1) and the vertex storage buffer (2).
pub const CONSTANTS_BINDING: u32 = 3;

/// The binding number the image atlas occupies, after the constants.
pub const IMAGE_ATLAS_BINDING: u32 = 4;

/// The binding number the image atlas's linear sampler occupies.
pub const IMAGE_SAMPLER_BINDING: u32 = 5;

/// The binding number the glyph pages occupy — the last one. They are sampled
/// through the bitmap font's nearest sampler at binding 1.
pub const GLYPH_PAGES_BINDING: u32 = 6;

/// The set a [`DrawList::texture`](crcbl_ui::DrawList::texture) rectangle's texture is bound at, alone at
/// its binding 0 and sampled through the image atlas's linear sampler.
pub const TEXTURE_SET: u32 = 1;

/// The image atlas page's format: sRGB-encoded, straight alpha, the sprite
/// pass's sheet format.
const IMAGE_FORMAT: Format = Format::Rgba8UnormSrgb;

/// Bytes reserved for one frame's constants buffer.
///
/// Sixteen rather than the eight [`UiConstants`] occupies: WGSL rounds a
/// `uniform` struct's size up to a multiple of 16, so a binding sized to the
/// Rust struct is one naga validation error rather than a saving. The trailing
/// bytes are never written and never read.
const CONSTANTS_UNIFORM_BYTES: u64 = 16;

/// How many frames of vertex, index and constants buffers
/// [`UiRenderer::new`] and [`UiRenderer::with_images`] keep in flight.
///
/// The pass writes one slot per frame and comes back to it this many frames
/// later, so it must be at least as deep as the presenter's frame ring: a
/// shallower one rewrites a slot the device may still be reading. A program
/// presenting through a deeper ring builds the pass with
/// [`UiRenderer::with_ring`] at that depth.
pub const FRAMES_IN_FLIGHT: usize = 2;

/// Starting size of each ring buffer, in bytes.
const INITIAL_RING_BYTES: u64 = 1024;

/// The UI compositing renderer.
///
/// Created once; `begin_frame` uploads the current frame's geometry, and
/// `add_passes` inserts the draw passes into the graph.
#[derive(Debug)]
pub struct UiRenderer {
    // Pipeline state
    pipeline_layout: PipelineLayoutHandle,
    pipeline: GraphicsPipelineHandle,
    /// The pipeline that blends an opacity group's layer back onto the target:
    /// the same shader, blending premultiplied colour.
    composite_pipeline: GraphicsPipelineHandle,
    /// [`Self::pipeline`] and [`Self::composite_pipeline`] for drawing into a
    /// layer, whose format is not the target's.
    layer_pipelines: [GraphicsPipelineHandle; 2],
    bind_group_layout: BindGroupLayoutHandle,

    // Glyph atlas
    atlas: UploadedTexture,
    atlas_sampler: SamplerHandle,

    /// The pictures [`DrawList::image`](crcbl_ui::DrawList::image) draws, and the page they are on.
    images: ImageAtlas,
    image_page: UploadedTexture,
    image_sampler: SamplerHandle,
    /// The staged copy of a dirty rectangle, per frame in flight: a slot's
    /// buffer is released when its turn of the ring comes round again, which is
    /// when the frame that copied from it has finished.
    image_staging: Vec<Option<BufferHandle>>,
    /// This frame's copy, when [`begin_frame`](Self::begin_frame) staged one.
    image_upload: Option<ImageUpload>,
    /// Set by the copy pass's body once the copy is recorded. A frame that
    /// staged an upload and never recorded it puts the rectangle back on the
    /// atlas for the next frame to try again.
    image_recorded: Arc<AtomicBool>,

    /// The glyphs [`DrawList::glyphs`](crcbl_ui::DrawList::glyphs) runs draw, rasterised on demand.
    glyphs: GlyphAtlas,
    /// Its pages, one layer each.
    glyph_pages: UploadedTexture,
    /// The staged copies of dirty page rectangles, per frame in flight, freed
    /// on the slot's next turn as [`Self::image_staging`] is.
    glyph_staging: Vec<Vec<BufferHandle>>,
    /// This frame's page copies.
    glyph_uploads: Vec<GlyphUpload>,
    /// [`Self::image_recorded`]'s counterpart for the page copies.
    glyph_recorded: Arc<AtomicBool>,
    /// The colour glyphs — emoji — a run draws, rasterised into
    /// [`Self::images`] while the list is tessellated; see the module docs.
    colors: ColorGlyphCache,

    /// Set 1's layout: one sampled texture — see the module docs.
    texture_layout: BindGroupLayoutHandle,
    /// A transparent 1×1, and the set-1 group naming it: what every draw that
    /// samples no renderer-owned texture binds.
    blank: UploadedTexture,
    blank_group: BindGroupHandle,
    /// The set-1 groups naming the textures frames sampled.
    texture_groups: TextureGroups,
    /// Per frame in flight, the index runs that sample a renderer-owned
    /// texture, as [`begin_frame`](Self::begin_frame) tessellated them.
    last_texture_runs: Vec<Vec<TextureRun>>,
    /// Per frame in flight, the opacity groups that drew anything. Each one's
    /// layer quad follows the list's geometry in the rings: its indices after
    /// [`Self::last_index_count`]'s, its vertices after
    /// [`Self::last_vertex_count`]'s, written by the pass that draws it.
    last_groups: Vec<Vec<OpacityRun>>,

    // Per-frame bind groups (each contains atlas+sampler+vertex_buffer+constants)
    frame_groups: Vec<BindGroupHandle>,
    vertex_buffers: Vec<BufferHandle>,
    index_buffers: Vec<BufferHandle>,
    frame: usize,
    /// How many slots each per-frame ring holds; see
    /// [`with_ring`](Self::with_ring).
    frames_in_flight: usize,

    /// One constants buffer per frame in flight, rotating with the geometry
    /// rings so a frame still in flight cannot have its viewport overwritten.
    constant_buffers: Vec<BufferHandle>,

    /// How many **bytes** each ring buffer holds. Compared against the bytes a
    /// frame needs; the counts below are *elements* and comparing the two is
    /// what used to make a steady-state frame destroy and recreate both
    /// buffers and the bind group every time.
    vertex_capacity: Vec<u64>,
    index_capacity: Vec<u64>,

    // Element counts, for the draw call and for "is there anything to draw".
    last_vertex_count: Vec<usize>,
    last_index_count: Vec<usize>,

    /// Where the overlay's indices start in [`Self::last_index_count`]'s range,
    /// per frame in flight — [`crcbl_ui::draw_list::Triangles::overlay`] as the
    /// upload left it. The one number that turns a frame's geometry into the
    /// two ranges [`UiRenderer::add_passes`] draws.
    last_overlay_index: Vec<usize>,

    /// The format the pipeline was built for. Dynamic rendering checks the
    /// pipeline's colour-target format against the attachment at pass-begin, so
    /// a swapchain in a different format needs a different pipeline.
    target_format: Format,

    /// The start-up textures' upload, submitted without a wait: retired by
    /// the first [`begin_frame`](Self::begin_frame) that finds it has run,
    /// and waited for by [`destroy`](Self::destroy) if none did.
    startup: PendingUpload,

    destroyed: bool,
}

impl UiRenderer {
    /// The format the compositing pass renders into.
    #[must_use]
    pub const fn target_format(&self) -> Format {
        self.target_format
    }

    /// The image atlas [`DrawList::image`](crcbl_ui::DrawList::image) and [`DrawList::nine_slice`](crcbl_ui::DrawList::nine_slice) draw
    /// from.
    #[must_use]
    pub const fn images(&self) -> &ImageAtlas {
        &self.images
    }

    /// The image atlas, to register pictures into.
    ///
    /// A registration marks the texels it wrote dirty, and the next
    /// [`begin_frame`](Self::begin_frame) uploads that rectangle and nothing
    /// else — see the module docs. The [`AtlasImage`](crcbl_ui::AtlasImage) it
    /// returns is valid in a draw list from that frame on.
    pub const fn images_mut(&mut self) -> &mut ImageAtlas {
        &mut self.images
    }

    /// The glyph atlas [`DrawList::glyphs`](crcbl_ui::DrawList::glyphs) runs are rasterised into: what it
    /// holds, and what it did in the last [`begin_frame`](Self::begin_frame).
    #[must_use]
    pub const fn glyphs(&self) -> &GlyphAtlas {
        &self.glyphs
    }

    /// The most passes [`add_passes`](Self::add_passes) adds to a frame with
    /// no opacity group in its draw list.
    ///
    /// Four: the image atlas's `ui-images` copy on a frame that registered a
    /// picture, the glyph pages' `ui-glyphs` copy on a frame that rasterised a
    /// glyph, then the HUD half and the overlay half, either of which a frame
    /// can leave empty — a frame with no menu and no console draws only the
    /// first, and a frame with an empty draw list draws neither.
    ///
    /// The most rather than the count. What a caller sizing
    /// [`PassTimers`](crate::timing::PassTimers) adds up — see that module's
    /// docs. **An opacity group adds passes past it**: at least one into its
    /// layer, and one more for what its parent draws after it. The count
    /// follows the draw list, so no constant bounds it; timers sized by this
    /// time a frame of groups as far as they go, as that module says of any
    /// frame longer than their capacity.
    pub const MAX_PASSES: u32 = 4;
}

/// One frame's staged image-atlas copy: where the bytes are and where they go.
#[derive(Clone, Copy, Debug)]
struct ImageUpload {
    staging: BufferHandle,
    rect: TexelRect,
    /// The staged rows' pitch, in texels.
    row_texels: u32,
}

/// One frame's staged glyph page copy.
#[derive(Clone, Copy, Debug)]
struct GlyphUpload {
    staging: BufferHandle,
    /// The page, which is the layer copied into.
    page: u32,
    rect: TexelRect,
    /// The staged rows' pitch, in texels.
    row_texels: u32,
}

/// The textures a frame's bind group names: the two atlases each as its view
/// and sampler, and the glyph pages, which share the bitmap font's sampler.
///
/// One argument rather than loose handles, so the pairs cannot be crossed at
/// the call site — a glyph view under the image sampler still binds.
#[derive(Clone, Copy)]
struct FrameTextures {
    glyphs: (ImageViewHandle, SamplerHandle),
    images: (ImageViewHandle, SamplerHandle),
    glyph_pages: ImageViewHandle,
}

/// One frame's bind-group entries.
///
/// One function rather than the two copies `new` and `begin_frame` used to
/// carry: they build the *same* group, and a binding added to one and forgotten
/// in the other is a bind group that stops matching its layout the first time
/// the vertex ring grows.
fn frame_entries(
    textures: FrameTextures,
    vertices: BufferHandle,
    constants: BufferHandle,
) -> [BindGroupEntry; 7] {
    [
        BindGroupEntry {
            binding: 0,
            array_index: 0,
            resource: BindingResource::ImageView(textures.glyphs.0),
        },
        BindGroupEntry {
            binding: 1,
            array_index: 0,
            resource: BindingResource::Sampler(textures.glyphs.1),
        },
        BindGroupEntry {
            binding: 2,
            array_index: 0,
            resource: BindingResource::whole_buffer(vertices),
        },
        BindGroupEntry {
            binding: CONSTANTS_BINDING,
            array_index: 0,
            resource: BindingResource::whole_buffer(constants),
        },
        BindGroupEntry {
            binding: IMAGE_ATLAS_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(textures.images.0),
        },
        BindGroupEntry {
            binding: IMAGE_SAMPLER_BINDING,
            array_index: 0,
            resource: BindingResource::Sampler(textures.images.1),
        },
        BindGroupEntry {
            binding: GLYPH_PAGES_BINDING,
            array_index: 0,
            resource: BindingResource::ImageView(textures.glyph_pages),
        },
    ]
}

// `Instance::create_device` is native-only: see the `crcbl_hal::device` module docs.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod texture_tests;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod opacity_tests;
