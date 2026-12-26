//! Shared scene constants, pass builders and readback helpers for the
//! occlusion suite.

use crate::harness::{Headless, poisoned};
use crcbl::hal::{
    Barriers, BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc,
    BindGroupLayoutEntry, BindingFlags, BindingKind, BindingResource, BufferDesc, BufferImageCopy,
    BufferUsage, Capability, ClearValue, ColorAttachment, ColorTargetState, CommandEncoderDesc,
    Device, Extent3d, Features, Format, GraphicsPipelineDesc, GraphicsPipelineHandle, ImageAspect,
    ImageBarrier, ImageDesc, ImageHandle, ImageSubresourceLayers, ImageSubresourceRange, ImageType,
    ImageUsage, ImageViewDesc, ImageViewHandle, ImageViewType, LoadOp, MemoryLocation,
    MultisampleState, Offset3d, PassTimestampWrites, PipelineLayoutDesc, PipelineLayoutHandle,
    PrimitiveState, QueryKind, QuerySetDesc, Rect2d, RenderPassDesc, ResourceState, SampleType,
    ShaderEntry, ShaderModuleDesc, ShaderStages, StoreOp, SubmitInfo, Viewport,
};
use crcbl::math::{Mat4, Vec4};
use crcbl::shaders::{
    SSAO, SSAO_BLUR, SSAO_BLUR_BENTLESS, SSAO_HEMISPHERE, SSAO_UPSAMPLE, SSAO_UPSAMPLE_BENTLESS,
    Shader, Stage, ssao::SsaoParams,
};

/// The frame this measures at.
///
/// 1080p rather than the golden suite's 256×192, which is the point: the
/// terraces are tens of pixels wide and a frame that small has no room for one.
/// The swapchain the fixture opens is this size too and nothing is drawn into
/// it — every image here is created below.
///
/// The depth prepass is this size, the reconstruction is this size, and the
/// gather and the blur are [`OCCLUSION_EXTENT`].
pub(super) const EXTENT: (u32, u32) = (1920, 1080);

/// The extent the gather and the blur run at, and the grid both gradients are
/// measured in.
///
/// **`crates/crcbl-render/src/ssao.rs`'s `half_extent`, mirrored**: each axis of
/// [`EXTENT`] divided by `crcbl_shaders::ssao::RESOLUTION_DIVISOR` and rounded
/// **up**, which is the rounding that keeps the two grids covering — every pixel
/// of the scene has a sample at or before it. That function is `pub(crate)` so
/// this cannot call it; the *constant* is reached for rather than a two spelled
/// here, because a second halving written by hand is the drift `ssao.slang`
/// declares the divisor to prevent, and this file would be the copy nothing
/// holds.
///
/// **The depth image stays at [`EXTENT`].** `ssao.slang`'s `full_res_pixel`
/// multiplies this pass's pixel back up to the texel it gathers at, so a target
/// at the scene's own extent sends the march off the end of the prepass image —
/// which is what these tests did on the day the pair was halved.
pub(super) const OCCLUSION_EXTENT: (u32, u32) = (
    EXTENT.0.div_ceil(crcbl::shaders::ssao::RESOLUTION_DIVISOR),
    EXTENT.1.div_ceil(crcbl::shaders::ssao::RESOLUTION_DIVISOR),
);

/// The vertical field of view the scene is projected through.
///
/// A third of a turn. It and [`WALL_Z`] together set the projected radius,
/// which is the one number that decides whether this scene can terrace at all —
/// see [`WALL_Z`].
pub(super) const FOV_Y: f32 = core::f32::consts::FRAC_PI_3;

/// The near plane, and under reversed-Z the only number that sets depth
/// precision. `crcbl::render::Projection`'s own default.
pub(super) const NEAR: f32 = 0.1;

/// View-space distance to the wall, in world units.
///
/// **Close, and that is what makes the measurement possible.** The wall's
/// distance sets [`reach_in_pixels`], and a step of the march is a quarter of
/// it; the plate's silhouette is a straight edge, so a march along
/// `SLICE_DIRECTIONS[i]` crosses it at that direction's own projection onto the
/// row — which already spreads the four step distances over four positions per
/// direction. At a wall ten units away the whole falloff is about forty columns
/// and those positions land within a column or two of each other, so the
/// coherent march this test is about produces no terrace to find: swept on
/// 2026-08-30, the longest run there was four columns *with the offsets forced
/// off*. Bringing the wall in to here makes a step tens of columns wide and the
/// direction spread no longer closes the gaps. See [`MAX_RUN`] for what the two
/// marches then measure.
pub(super) const WALL_Z: f32 = 2.5;

/// How far in front of the wall the occluding plate stands, in world units.
///
/// Well inside [`RADIUS`], so a tap that lands on the plate is inside the
/// neighbourhood the integral counts rather than rejected by the falloff.
pub(super) const PLATE_LIFT: f32 = 0.15;

/// The row the reconstruction is read along, in [`EXTENT`]'s pixels.
///
/// The middle of the frame, as [`LINE_Y`] is in the gather's. The bar spans
/// every row, so the halo this test is about is a property of the column alone
/// and one row carries all of it.
///
/// **On the gather's own grid, which is what makes it one axis.** An even row
/// leaves `ssao_upsample.slang`'s `offset.y` — and so its `span.y` — at zero,
/// so every tap the halo test takes is displaced in `x` alone. [`HALO_LINE_X`]
/// is the same statement with the axes exchanged, and the two of them are why
/// the pair of halo tests is one measurement run once per axis rather than two
/// frames that happen to differ.
pub(super) const HALO_LINE_Y: u32 = EXTENT.1 / 2;

/// The screen columns the plate covers, as `start..end`.
///
/// Far wider than the projected radius so the plate's own two edges never
/// interact, and clear of the frame's left border for the same reason.
///
/// **Depth-image columns**, unlike almost every other position in this file:
/// this one describes the scene, and the scene is what the prepass holds at
/// [`EXTENT`]. Where the falloff test needs the pixel of the gather that stands
/// past this edge it divides, with `full_res_pixel`'s rounding — see
/// [`OCCLUSION_EXTENT`].
pub(super) const PLATE_COLUMNS: core::ops::Range<u32> = 640..960;

/// The row the falloff is read along, in [`OCCLUSION_EXTENT`]'s pixels — the
/// middle of the frame, far from every border.
pub(super) const LINE_Y: u32 = OCCLUSION_EXTENT.1 / 2;

/// The sampling radius, in world units.
///
/// The shipped disc, reached for rather than mirrored: it stopped being a
/// `crcbl_render` constant when `r_ssao_radius` gave it a knob, and
/// `crcbl::shaders::ssao` is where the shader's own copy is asserted equal.
/// This test is about the *shape* of the falloff and would measure the same
/// shape at any radius; what it must not do is measure a radius nobody ships.
pub(super) const RADIUS: f32 = crcbl::shaders::ssao::RADIUS_DEFAULT;

/// The `Rgba8Unorm` texel a fully unoccluded pixel carries in `r`.
pub(super) const UNOCCLUDED: u8 = 0xFF;

/// The column the same test reads open wall at, in [`EXTENT`]'s pixels.
///
/// Well past the end of the falloff — the 2026-09-02 sweep in
/// [`SILHOUETTE_SKIP`] puts that at eighty-three of the gather's columns, and
/// this is several times further — so nothing within [`RADIUS`] of this pixel
/// occludes it and its bisector is the surface's own normal.
pub(super) const BENT_OPEN_COLUMN: u32 = 1600;

/// Columns of the gradient skipped at the plate's silhouette.
///
/// `ssao_blur.slang` weights its kernel by view-space depth, so within its own
/// footprint of the plate's edge it rejects taps and its divisor falls towards
/// one. Those columns are a different measurement — the tile banding the
/// backlog's second hypothesis is about — and they are not what this test is
/// for.
///
/// **Unmoved by the halving, because the footprint it covers did not move.**
/// The blur's kernel is `-1..=2` in the pixels the pair runs at, so it is four
/// of them wide whatever those pixels stand for on screen — and this is counted
/// in the same pixels. The 2026-09-02 sweep is what says the skip still lands
/// past the disturbance: the column on the edge reads 188 where its neighbour
/// reads 164, and from the fourth column on the falloff rises monotonically.
pub(super) const SILHOUETTE_SKIP: u32 = 4;

/// Columns of gradient the run is measured over, starting past
/// [`SILHOUETTE_SKIP`].
///
/// **Most of the falloff, and deliberately not all of it.** At [`WALL_Z`] the
/// 2026-09-02 sweep found the occlusion back at unoccluded eighty-three columns
/// past the plate's edge, and a
/// window run out to there would be measuring the 8-bit channel holding one
/// level across flat wall rather than the march. The test also asserts the
/// window's last column is still occluded, so a change that shortened the
/// falloff fails here rather than quietly measuring that wall.
///
/// **Widened rather than halved on 2026-09-02**, which is the opposite of what
/// halving the pass suggests and is what the sweep said. The coherent march's
/// terraces grow towards the shallow end of the falloff — at this width its
/// worst run is twelve columns against a forty-column window's seven — while
/// the dithered march holds at four either way. See [`MAX_RUN`] for the table.
pub(super) const WINDOW: u32 = 60;

/// The smallest spread of levels the window must hold.
///
/// Anti-vacuity. A window with no gradient in it has no runs to break either,
/// so every assertion below would pass on a pass that wrote one constant — the
/// exact shape of a check wired to nothing. The 2026-09-02 sweep measured a
/// swing of 75 levels with `STEP_OFFSETS` and 66 without, on radv and on
/// lavapipe alike; this sits well below the smaller of them.
pub(super) const MIN_SWING: u8 = 45;

/// Samples of the tangential line a failure message prints.
///
/// The line is [`DIAGONAL_LENGTH`] long and the artefact repeats with the tile,
/// so a few cycles of it says everything a reader needs and a full dump would
/// bury it.
pub(super) const MESSAGE_SAMPLES: usize = 32;

/// The reversed-Z depth of a surface at `view_z`, through `projection`.
///
/// Derived from the matrix rather than from a closed form, so the depth the
/// image holds and the `inv_proj` the shader unprojects with cannot disagree.
pub(super) fn depth_of(projection: Mat4, view_z: f32) -> f32 {
    let clip = projection * Vec4::new(0.0, 0.0, view_z, 1.0);
    clip.z / clip.w
}

/// The reversed-Z depth of a surface standing `lift` world units in front of
/// the wall, checked against the wall's own.
///
/// Every occluder in this file is one of these, and the check is the same for
/// all of them: reversed-Z puts the nearer surface at the *larger* depth, so a
/// projection that inverted would give a scene whose occluders stand behind the
/// wall and occlude nothing — which draws a frame that is uniformly unoccluded
/// and passes anything asserted only on shape.
pub(super) fn lifted_depth(projection: Mat4, lift: f32) -> f32 {
    let wall = depth_of(projection, -WALL_Z);
    let surface = depth_of(projection, -(WALL_Z - lift));
    assert!(
        surface > wall,
        "reversed-Z puts the nearer surface at the larger depth; a surface {lift} in front of the \
         wall reads {surface} and the wall {wall}, so this scene has it behind the wall and it \
         occludes nothing"
    );
    surface
}

/// The prepass image's contents, one depth per pixel of [`EXTENT`].
///
/// The caller hands over a function of the pixel rather than the scene taking a
/// shape, because the three tests want three different occluders out of
/// [`lifted_depth`]'s exact depths — a vertical strip for the radial line, a
/// tilted half-plane for the tangential one, and a strip against a strip for the
/// reconstruction. See this module's header on why the second cannot be the
/// first.
///
/// **At [`EXTENT`] whatever the pass reading it renders at.** This is the
/// prepass's image, and `ssao.slang` reads it at full resolution from a target
/// [`OCCLUSION_EXTENT`] wide — see that constant.
pub(super) fn depth_image(depth: impl Fn(u32, u32) -> f32) -> Vec<u8> {
    let (width, height) = EXTENT;
    let mut bytes = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            bytes.extend_from_slice(&depth(x, y).to_le_bytes());
        }
    }
    bytes
}

/// Every plateau in `values`, as `value×length`, for the failure message.
pub(super) fn plateaus(values: &[u8]) -> String {
    let mut out = Vec::new();
    for &value in values {
        match out.last_mut() {
            Some((last, count)) if *last == value => *count += 1,
            _ => out.push((value, 1usize)),
        }
    }
    out.iter()
        .map(|(value, count)| format!("{value}×{count}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The two bind-group layouts and the three pipelines, built exactly as
/// `crates/crcbl-render/src/ssao.rs` builds them.
///
/// **Two layouts for three pipelines**, which is that module's shape and not a
/// saving made here: `ssao_upsample.slang` declares the blur's three bindings in
/// the blur's order — the block, an `R8Unorm` occlusion image, the scene's depth
/// — so one layout describes both and a second would be one more description to
/// keep in step.
struct Passes {
    layout: crcbl::hal::BindGroupLayoutHandle,
    pipeline_layout: PipelineLayoutHandle,
    pipeline: GraphicsPipelineHandle,
    /// The cheap tier's gather, on the same layout as the one above — which is
    /// `crcbl_render::ssao::Ssao`'s shape: `ssao_hemisphere.slang` declares the
    /// same two bindings and reads the same block, so one layout, one group and
    /// one uniform buffer answer for both and only the module differs. See
    /// [`Technique`].
    hemisphere_pipeline: GraphicsPipelineHandle,
    blur_layout: crcbl::hal::BindGroupLayoutHandle,
    blur_pipeline_layout: PipelineLayoutHandle,
    blur_pipeline: GraphicsPipelineHandle,
    /// The reconstruction, built whether or not this run's chain ends with it —
    /// one shape rather than two, and nothing downstream can bind a pipeline it
    /// was not handed.
    upsample_pipeline: GraphicsPipelineHandle,
    /// `ssao_blur_bentless.slang` and `ssao_upsample_bentless.slang`, the pair
    /// `crcbl_render::ssao::Ssao` runs on a frame whose gather wrote no
    /// direction — see [`Knobs::bentless_filters`].
    bentless_blur_pipeline: GraphicsPipelineHandle,
    bentless_upsample_pipeline: GraphicsPipelineHandle,
}

/// A full-screen-triangle pipeline over `shader`, which is
/// `ForwardRenderer::build_fullscreen`'s shape: no depth state, no
/// multisampling, one colour target, and the module released before the result
/// is unwrapped.
fn fullscreen_pipeline(
    device: &dyn Device,
    label: &str,
    shader: &Shader,
    layout: PipelineLayoutHandle,
) -> GraphicsPipelineHandle {
    let vertex = shader
        .entry_point(Stage::Vertex)
        .expect("a vertex entry point");
    let fragment = shader
        .entry_point(Stage::Fragment)
        .expect("a fragment entry point");
    let module = device
        .create_shader_module(&ShaderModuleDesc {
            label: Some(label),
            spirv: shader.spirv(),
            wgsl: shader.wgsl(),
            msl: shader.msl(),
            dxil: &shader.dxil_containers(),
        })
        .expect("a shader module");
    let targets = [ColorTargetState::opaque(Format::Rgba8Unorm)];
    let pipeline = device.create_graphics_pipeline(&GraphicsPipelineDesc {
        label: Some(label),
        layout,
        vertex: ShaderEntry {
            module,
            entry_point: vertex,
        },
        fragment: Some(ShaderEntry {
            module,
            entry_point: fragment,
        }),
        primitive: PrimitiveState::default(),
        depth_stencil: None,
        multisample: MultisampleState::default(),
        color_targets: &targets,
    });
    device.destroy_shader_module(module);
    pipeline.expect("a full-screen pipeline")
}

impl Passes {
    /// Both layouts and both pipelines. The entries are
    /// `crates/crcbl-render/src/ssao.rs`'s, including the `Depth` sample type
    /// that `DepthTexture2D` needs on WebGPU.
    fn new(device: &dyn Device) -> Self {
        let uniform = BindGroupLayoutEntry {
            binding: 0,
            visibility: ShaderStages::FRAGMENT,
            kind: BindingKind::UniformBuffer { dynamic: false },
            count: 1,
            flags: BindingFlags::empty(),
        };
        let sampled = |binding: u32, sample_type: SampleType| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::FRAGMENT,
            kind: BindingKind::SampledImage {
                view_type: ImageViewType::D2,
                sample_type,
            },
            count: 1,
            flags: BindingFlags::empty(),
        };

        let entries = [uniform, sampled(1, SampleType::Depth)];
        let layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("ssao depth"),
                entries: &entries,
            })
            .expect("the occlusion layout");
        let set_layouts = [layout];
        let pipeline_layout = device
            .create_pipeline_layout(&PipelineLayoutDesc {
                label: Some("ssao"),
                bind_group_layouts: &set_layouts,
                push_constants: None,
            })
            .expect("the occlusion pipeline layout");

        let blur_entries = [
            uniform,
            sampled(1, SampleType::Float),
            sampled(2, SampleType::Depth),
        ];
        let blur_layout = device
            .create_bind_group_layout(&BindGroupLayoutDesc {
                label: Some("ssao blur"),
                entries: &blur_entries,
            })
            .expect("the blur layout");
        let blur_set_layouts = [blur_layout];
        let blur_pipeline_layout = device
            .create_pipeline_layout(&PipelineLayoutDesc {
                label: Some("ssao blur"),
                bind_group_layouts: &blur_set_layouts,
                push_constants: None,
            })
            .expect("the blur pipeline layout");

        Self {
            pipeline: fullscreen_pipeline(device, "ssao", &SSAO, pipeline_layout),
            hemisphere_pipeline: fullscreen_pipeline(
                device,
                "ssao hemisphere",
                &SSAO_HEMISPHERE,
                pipeline_layout,
            ),
            blur_pipeline: fullscreen_pipeline(
                device,
                "ssao blur",
                &SSAO_BLUR,
                blur_pipeline_layout,
            ),
            upsample_pipeline: fullscreen_pipeline(
                device,
                "ssao upsample",
                &SSAO_UPSAMPLE,
                blur_pipeline_layout,
            ),
            bentless_blur_pipeline: fullscreen_pipeline(
                device,
                "ssao blur bentless",
                &SSAO_BLUR_BENTLESS,
                blur_pipeline_layout,
            ),
            bentless_upsample_pipeline: fullscreen_pipeline(
                device,
                "ssao upsample bentless",
                &SSAO_UPSAMPLE_BENTLESS,
                blur_pipeline_layout,
            ),
            layout,
            pipeline_layout,
            blur_layout,
            blur_pipeline_layout,
        }
    }

    fn destroy(self, device: &dyn Device) {
        device.destroy_graphics_pipeline(self.bentless_upsample_pipeline);
        device.destroy_graphics_pipeline(self.bentless_blur_pipeline);
        device.destroy_graphics_pipeline(self.upsample_pipeline);
        device.destroy_graphics_pipeline(self.blur_pipeline);
        device.destroy_pipeline_layout(self.blur_pipeline_layout);
        device.destroy_bind_group_layout(self.blur_layout);
        device.destroy_graphics_pipeline(self.hemisphere_pipeline);
        device.destroy_graphics_pipeline(self.pipeline);
        device.destroy_pipeline_layout(self.pipeline_layout);
        device.destroy_bind_group_layout(self.layout);
    }

    /// The gather pipeline `technique` runs — `crcbl_render::ssao::Ssao`'s
    /// `pipeline_for`, copied here for the reason [`run_passes`] gives about the
    /// rest of that module.
    fn gather(&self, technique: Technique) -> GraphicsPipelineHandle {
        match technique {
            Technique::Gtao => self.pipeline,
            Technique::Hemisphere => self.hemisphere_pipeline,
        }
    }
}

/// One `Rgba8Unorm` target of `extent`, sampled by the pass after it.
///
/// `crcbl::render::targets::ambient_occlusion`'s format: `r` the
/// visibility scalar and `gba` the bent direction. The extent is a parameter
/// because the chain has two: the gather and the blur write
/// [`OCCLUSION_EXTENT`] and the reconstruction writes [`EXTENT`].
fn occlusion_image(
    device: &dyn Device,
    label: &str,
    extent: (u32, u32),
) -> (ImageHandle, ImageViewHandle) {
    let image = device
        .create_image(&ImageDesc {
            label: Some(label),
            image_type: ImageType::D2,
            extent: Extent3d::d2(extent.0, extent.1),
            format: Format::Rgba8Unorm,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::COLOR_ATTACHMENT | ImageUsage::SAMPLED | ImageUsage::TRANSFER_SRC,
        })
        .expect("an occlusion target");
    let view = device
        .create_image_view(&ImageViewDesc {
            label: Some(label),
            image,
            view_type: ImageViewType::D2,
            format: Format::Rgba8Unorm,
            range: ImageSubresourceRange {
                aspect: ImageAspect::COLOR,
                base_mip: 0,
                mip_count: 1,
                base_layer: 0,
                layer_count: 1,
            },
        })
        .expect("an occlusion view");
    (image, view)
}

/// The whole colour range of a single-level, single-layer image.
fn colour_range() -> ImageSubresourceRange {
    ImageSubresourceRange {
        aspect: ImageAspect::COLOR,
        base_mip: 0,
        mip_count: 1,
        base_layer: 0,
        layer_count: 1,
    }
}

/// One run of the shipping chain over an analytic prepass image.
///
/// The whole final channel, and what each pass cost — the two things every test
/// here wants and none can get from another's readback.
pub(super) struct Run {
    /// The last pass's occlusion, [`TEXEL_BYTES`] per pixel and
    /// [`Run::extent`]`.0` of them to a row. Whole rather than the one line a
    /// test reads, because the tangential line is a diagonal and a diagonal is
    /// not a copy region.
    pub(super) image: Vec<u8>,
    /// The extent [`Run::image`] was read back at, which is the extent of
    /// whichever pass ended the chain — see [`Chain`].
    pub(super) extent: (u32, u32),
    /// `(label, nanoseconds)` per pass in the order they ran, or empty on a
    /// device with no timestamp query.
    ///
    /// **Every pass is bracketed separately**, unlike the single bracket this
    /// suite carried when there was one variable: the slice count is paid for
    /// inside `ssao` and a second blur is a whole extra full-screen read and
    /// write, and a reader deciding whether a tier can afford those counts
    /// needs the two prices apart. See `crcbl_render::ssao`'s header.
    timings: Vec<(String, u64)>,
}

impl Run {
    /// This run's **visibility** at `(x, y)`, in the pixels of the pass that
    /// produced it: the `r` channel, which is the whole of what the chain wrote
    /// before the target was widened and what every gradient here measures.
    pub(super) fn at(&self, x: u32, y: u32) -> u8 {
        self.image[self.texel(x, y)]
    }

    /// This run's **bent direction** at `(x, y)`, decoded out of `gba`.
    ///
    /// `ssao.slang`'s `encode_bent` undone — `gba * 2 - 1` — so a pixel the
    /// chain had no direction for comes back at very nearly the origin and
    /// every other one comes back a unit vector. `crcbl_shaders::ssao::
    /// BENT_NORMAL_MIN_LENGTH` is where those two are separated.
    pub(super) fn bent_at(&self, x: u32, y: u32) -> [f32; 3] {
        let at = self.texel(x, y);
        [1, 2, 3].map(|channel| f32::from(self.image[at + channel]) / 255.0 * 2.0 - 1.0)
    }

    /// Where `(x, y)`'s texel starts in [`Run::image`].
    pub(super) fn texel(&self, x: u32, y: u32) -> usize {
        (y * self.extent.0 + x) as usize * TEXEL_BYTES
    }

    /// What one pass cost, by label.
    pub(super) fn pass(&self, label: &str) -> Option<u64> {
        self.timings
            .iter()
            .find(|(name, _)| name == label)
            .map(|(_, nanos)| *nanos)
    }
}

/// Bytes one texel of the occlusion channel holds.
///
/// `crcbl::render::targets::ambient_occlusion` is `Rgba8Unorm`: `r`
/// the visibility scalar and `gba` the bent direction. Named because it is the
/// stride of every readback below and the divisor of every row pitch, and a
/// four spelled at each of those is four places to miss when the channel next
/// changes shape.
pub(super) const TEXEL_BYTES: usize = 4;

/// The console variables the occlusion chain reads, as one frame asked for
/// them.
///
/// A type rather than four positional arguments to [`run_passes`], which
/// `crcbl::hal`'s own `too_many_arguments` floor is what forced and which the
/// call sites wanted anyway: `2, 1, 1.0, true` says nothing at a call site and
/// `..Knobs::SPARSE` says exactly what a test is varying.
#[derive(Clone, Copy)]
pub(super) struct Knobs {
    /// `crcbl_render::ssao::r_ssao_technique`.
    pub(super) technique: Technique,
    /// `crcbl_render::ssao::r_ssao_slices`.
    pub(super) slices: u8,
    /// `crcbl_render::ssao::r_ssao_blur_passes`.
    pub(super) blurs: u32,
    /// `crcbl_render::ssao::r_ssao_intensity`.
    pub(super) intensity: f32,
    /// `crcbl_render::ssao::r_ssao_bent_normals`.
    pub(super) bent_normals: bool,
    /// `crcbl_render::ssao::r_ssao_radius`, in world units.
    pub(super) radius: f32,
    /// Whether the blurs and the reconstruction run the bent-free pair, which
    /// `crcbl_render::ssao::Ssao` selects when no gather wrote a direction.
    pub(super) bentless_filters: bool,
}

impl Knobs {
    /// The **sparse** counts — the shader's floor slice count and a single blur
    /// — with every other knob at the value its shader constant declares.
    ///
    /// Named for the configuration rather than for what a player gets, on
    /// [`MAX_SPARSE_SHARP_EDGES`]' terms: `r_ssao_slices` and
    /// `r_ssao_blur_passes` moved away from these counts on 2026-09-03 and the
    /// baseline here did not, so this is the cheap end of the ladder and
    /// [`shipped_counts`] is what ships.
    ///
    /// Every test in this file that is not about the counts runs here, because
    /// it is the configuration their thresholds were swept at — moving it moves
    /// every one of those bounds and is a sweep of its own.
    pub(super) const SPARSE: Self = Self {
        technique: Technique::Gtao,
        slices: crcbl::shaders::ssao::SLICE_COUNT_DEFAULT,
        blurs: 1,
        intensity: crcbl::shaders::ssao::INTENSITY_DEFAULT,
        bent_normals: true,
        radius: RADIUS,
        bentless_filters: false,
    };
}

/// Which of the two gathers a run drives.
///
/// **`crcbl_render::ssao::Technique` mirrored**, because that type is private to
/// its own crate — the same reason this file rebuilds the pipelines rather than
/// reaching for `Ssao`. The names are `r_ssao_technique`'s, and that variable's
/// own set is held to them by `crcbl_render::ssao`'s
/// `the_variable_names_are_the_techniques_labels`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Technique {
    /// `ssao.slang`'s horizon integral. What ships, and what every golden in
    /// this workspace was blessed on.
    Gtao,
    /// `ssao_hemisphere.slang`'s eight depth comparisons. The cheap tier, and
    /// it writes no bent direction at all.
    Hemisphere,
}

/// Where a run's chain ends, and therefore what extent its readback is in.
///
/// **Two chains rather than one**, because the two questions this file asks want
/// different halves of the pass list. The gradients are about `ssao.slang`'s own
/// dither ladder and `ssao_upsample.slang` is a bilateral filter over exactly
/// that ladder, so reading them through it would measure the smoothing; the
/// reconstruction is about what that filter does at a silhouette, which it can
/// only be asked at the extent it writes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Chain {
    /// The gather and its blurs, read back at [`OCCLUSION_EXTENT`].
    Gathered,
    /// The whole shipping chain including `ssao_upsample.slang`, read back at
    /// [`EXTENT`].
    Reconstructed,
}

/// Runs `ssao`, `blurs` blur passes and — when `chain` asks for it — the
/// reconstruction over `texels`, at `slices` planes per pixel, and reads the
/// last pass's output back whole.
///
/// The pipelines and both layouts are `crates/crcbl-render/src/ssao.rs`'s, and
/// the second blur is that module's `ssao-blur-2`: the same pipeline reading the
/// first one's output into a third image. Nothing here reaches into that crate —
/// `Ssao` is private to it — so the shape is copied and this comment is what
/// says where from.
///
/// **Three extents pass through here.** `texels` fills the depth image at
/// [`EXTENT`]; the gather and every blur render into [`OCCLUSION_EXTENT`]; the
/// reconstruction renders into [`EXTENT`] again. Each pass's render area is its
/// own target's, which is what `crcbl_render::ssao::Ssao::add_passes` gets from
/// the graph and what this has to spell for itself.
pub(super) fn run_passes(
    headless: &Headless,
    projection: Mat4,
    texels: &[u8],
    knobs: Knobs,
    chain: Chain,
) -> Run {
    let Knobs {
        technique,
        slices,
        blurs,
        intensity,
        bent_normals,
        radius,
        bentless_filters,
    } = knobs;
    let device = headless.device.as_ref();
    let (width, height) = EXTENT;
    let (gather_width, gather_height) = OCCLUSION_EXTENT;

    // **The prepass image is filled by a copy, and not every backend can.**
    // WebGPU defines a buffer-to-image copy for `D16Unorm`'s depth plane alone
    // — `crcbl::hal::Capability::DepthImageCopy` carries the table — so a
    // backend that cannot do it would otherwise fail somewhere inside the
    // submission with nothing naming the reason. No such backend runs this
    // suite today; this is what says so if one arrives.
    assert!(
        device.supports(Capability::DepthImageCopy).is_yes(),
        "this backend cannot copy a buffer into a depth image, so the analytic prepass this test \
         measures from cannot be built on it. See `crcbl::hal::Capability::DepthImageCopy` for \
         which formats each API moves and in which direction."
    );

    let passes = Passes::new(device);
    let (blur_pipeline, upsample_pipeline) = if bentless_filters {
        (
            passes.bentless_blur_pipeline,
            passes.bentless_upsample_pipeline,
        )
    } else {
        (passes.blur_pipeline, passes.upsample_pipeline)
    };
    let (raw, raw_view) = occlusion_image(device, "ssao", OCCLUSION_EXTENT);
    let (blurred, blurred_view) = occlusion_image(device, "ssao-blurred", OCCLUSION_EXTENT);
    // The second blur's target, created only when one was asked for, on the
    // renderer's terms: a transient nothing reads or writes is an image taken
    // out for a pass that does not exist.
    let second = (blurs > 1).then(|| occlusion_image(device, "ssao-blurred-2", OCCLUSION_EXTENT));
    // The reconstruction's, on the same terms and at the scene's own extent —
    // see [`Chain`].
    let upsampled =
        (chain == Chain::Reconstructed).then(|| occlusion_image(device, "ssao-upsampled", EXTENT));

    // The prepass image, filled from the host. `SAMPLED` because every pass
    // reads it, `TRANSFER_DST` because this is where it comes from.
    let depth = device
        .create_image(&ImageDesc {
            label: Some("scene-depth"),
            image_type: ImageType::D2,
            extent: Extent3d::d2(width, height),
            format: Format::D32Float,
            mip_levels: 1,
            samples: 1,
            // `crcbl::render::targets::scene_depth`'s pair, plus the
            // transfer this fills it through. The attachment usage is carried
            // even though nothing renders into it here: it is what the shipping
            // image is created with, and an image created with a different
            // usage is an image a driver may lay out differently.
            usage: ImageUsage::DEPTH_STENCIL_ATTACHMENT
                | ImageUsage::SAMPLED
                | ImageUsage::TRANSFER_DST,
        })
        .expect("a prepass image");
    let depth_range = ImageSubresourceRange {
        aspect: ImageAspect::DEPTH,
        base_mip: 0,
        mip_count: 1,
        base_layer: 0,
        layer_count: 1,
    };
    let depth_view = device
        .create_image_view(&ImageViewDesc {
            label: Some("scene-depth"),
            image: depth,
            view_type: ImageViewType::D2,
            format: Format::D32Float,
            range: depth_range,
        })
        .expect("a prepass view");

    let upload = device
        .create_buffer(&BufferDesc {
            label: Some("scene-depth upload"),
            size: texels.len() as u64,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("an upload buffer");
    device.write_buffer(upload, 0, texels).expect("the upload");

    let params = SsaoParams {
        inv_proj: projection.inverse().to_cols_array(),
        proj: projection.to_cols_array(),
        // **The identity, and that is what makes the bent direction readable
        // here.** The scene below is arithmetic rather than geometry — there is
        // no camera, only a projection — so view space *is* world space, and
        // the direction `ssao.slang` rotates through this comes back in the
        // frame the depths were written in. A rotation would be one more thing
        // between the horizons and the assertion.
        inv_view: Mat4::IDENTITY.to_cols_array(),
        radius,
        slices,
        intensity,
        bent_normals,
    };
    let uniforms = device
        .create_buffer(&BufferDesc {
            label: Some("ssao params"),
            size: crcbl::shaders::ssao::PARAMS_BYTES as u64,
            usage: BufferUsage::UNIFORM,
            memory: MemoryLocation::HostUpload,
        })
        .expect("the uniform block");
    device
        .write_buffer(uniforms, 0, &params.to_bytes())
        .expect("the block is written");

    let group = |label: &str, layout, entries: Vec<BindGroupEntry>| -> BindGroupHandle {
        device
            .create_bind_group(&BindGroupDesc {
                label: Some(label),
                layout,
                entries: &entries,
                variable_count: None,
            })
            .expect("a bind group")
    };
    let occlusion_group = group(
        "ssao depth",
        passes.layout,
        vec![
            BindGroupEntry {
                binding: 0,
                array_index: 0,
                resource: BindingResource::whole_buffer(uniforms),
            },
            BindGroupEntry {
                binding: 1,
                array_index: 0,
                resource: BindingResource::ImageView(depth_view),
            },
        ],
    );
    // The blur's three bindings, which are also the reconstruction's three — see
    // [`Passes`] on why one layout answers for both.
    let filter_group = |source: ImageViewHandle| {
        group(
            "ssao blur",
            passes.blur_layout,
            vec![
                BindGroupEntry {
                    binding: 0,
                    array_index: 0,
                    resource: BindingResource::whole_buffer(uniforms),
                },
                BindGroupEntry {
                    binding: 1,
                    array_index: 0,
                    resource: BindingResource::ImageView(source),
                },
                BindGroupEntry {
                    binding: 2,
                    array_index: 0,
                    resource: BindingResource::ImageView(depth_view),
                },
            ],
        )
    };
    // Every blur's target in order: the first one's image, and the second one's
    // where a second was asked for.
    let blur_targets: Vec<(ImageHandle, ImageViewHandle)> =
        core::iter::once((blurred, blurred_view))
            .chain(second)
            .collect();
    // One group per blur, each naming the image *before* it: the raw channel for
    // the first and the previous blur's target after that.
    let blur_groups: Vec<BindGroupHandle> = core::iter::once(raw_view)
        .chain(blur_targets.iter().map(|(_, view)| *view))
        .take(blurs as usize)
        .map(filter_group)
        .collect();
    assert_eq!(
        blur_groups.len(),
        blurs as usize,
        "one group per blur, or a pass below binds the group of the pass before it"
    );
    // The reconstruction reads the last blur's target, which is the image the
    // chain would otherwise have been read back from.
    let last_blur = blur_targets[blurs as usize - 1];
    let upsample_group = upsampled.map(|_| filter_group(last_blur.1));

    // What the readback is in: the reconstruction's extent when it ran and the
    // pair's otherwise — see [`Chain`].
    let (read_width, read_height) = match chain {
        Chain::Gathered => OCCLUSION_EXTENT,
        Chain::Reconstructed => EXTENT,
    };
    let read_bytes = read_width as usize * TEXEL_BYTES;

    // The whole channel, not a row: the tangential line is a diagonal, and a
    // copy region cannot be one. At [`EXTENT`] this is two megabytes, which is
    // one readback on a suite that already uploads eight.
    let alignment = device
        .caps()
        .limits
        .optimal_buffer_copy_offset_alignment
        .max(4);
    // In **bytes**, which is not the same as in texels since the channel was
    // widened — `crates/crcbl/tests/forward_e2e/page.rs` reads an `Rgba8Unorm`
    // image the same way, and `buffer_row_length` below is the texel count this
    // divides back to.
    let row_bytes = u64::from(read_width) * TEXEL_BYTES as u64;
    let pitch = row_bytes.next_multiple_of(alignment);
    let staging = device
        .create_buffer(&BufferDesc {
            label: Some("ssao image"),
            size: pitch * u64::from(read_height),
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a readback buffer");

    // Two queries per pass, in the order the passes run — see [`Run::timings`]
    // on why every pass is bracketed rather than the pair.
    let labels: Vec<String> = core::iter::once("ssao".to_owned())
        .chain((0..blurs).map(|index| match index {
            0 => "ssao-blur".to_owned(),
            other => format!("ssao-blur-{}", other + 1),
        }))
        .chain(upsampled.map(|_| "ssao-upsample".to_owned()))
        .collect();
    let queries = u32::try_from(labels.len() * 2).expect("a handful of passes");
    let timestamps = device.caps().features.contains(Features::TIMESTAMP_QUERY);
    let timers = timestamps.then(|| {
        device
            .create_query_set(&QuerySetDesc {
                label: Some("ssao"),
                kind: QueryKind::Timestamp,
                count: queries,
            })
            .expect("a timestamp pair per pass on a device that reports the feature")
    });

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("ssao measurement"),
        queue: headless.queue,
    });
    if let Some(set) = timers {
        encoder.reset_query_set(set, 0..queries);
    }
    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            depth,
            depth_range,
            ResourceState::Undefined,
            ResourceState::TransferDst,
        )],
        ..Barriers::default()
    });
    encoder.copy_buffer_to_image(&BufferImageCopy {
        buffer: upload,
        buffer_offset: 0,
        buffer_row_length: width,
        buffer_image_height: height,
        image: depth,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::DEPTH,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d::default(),
        image_extent: Extent3d::d2(width, height),
    });
    encoder.pipeline_barrier(&Barriers {
        images: &[
            ImageBarrier::new(
                depth,
                depth_range,
                ResourceState::TransferDst,
                ResourceState::ShaderRead,
            ),
            ImageBarrier::new(
                raw,
                colour_range(),
                ResourceState::Undefined,
                ResourceState::ColorAttachment,
            ),
        ],
        ..Barriers::default()
    });

    // The gather's and every blur's, which is not the reconstruction's — see
    // this function's header on the three extents.
    let area = Rect2d::from_size(gather_width, gather_height);
    let viewport = Viewport::from_size(gather_width, gather_height);
    encoder.begin_render_pass(&RenderPassDesc {
        label: Some("ssao"),
        color_attachments: &[ColorAttachment {
            view: raw_view,
            resolve: None,
            load: LoadOp::DontCare,
            store: StoreOp::Store,
            clear: ClearValue::default(),
        }],
        depth_stencil_attachment: None,
        render_area: area,
        timestamp_writes: timers.map(|set| PassTimestampWrites {
            set,
            beginning_of_pass: 0,
            end_of_pass: 1,
        }),
        statistics_writes: None,
    });
    encoder.set_viewport(&viewport);
    encoder.set_scissor(&area);
    encoder.bind_graphics_pipeline(passes.gather(technique));
    encoder.bind_group(0, occlusion_group, &[], passes.pipeline_layout);
    encoder.draw(0..3, 0..1);
    encoder.end_render_pass();

    // Each blur reads the image before it and writes the next one. `source` is
    // the raw channel for the first and the previous blur's target after that,
    // which is the ping-pong `crcbl_render::ssao::Ssao::add_passes` records.
    let mut source = (raw, raw_view);
    for (index, &target) in blur_targets.iter().take(blurs as usize).enumerate() {
        encoder.pipeline_barrier(&Barriers {
            images: &[
                ImageBarrier::new(
                    source.0,
                    colour_range(),
                    ResourceState::ColorAttachment,
                    ResourceState::ShaderRead,
                ),
                ImageBarrier::new(
                    target.0,
                    colour_range(),
                    ResourceState::Undefined,
                    ResourceState::ColorAttachment,
                ),
            ],
            ..Barriers::default()
        });
        let first = u32::try_from(index * 2 + 2).expect("a handful of passes");
        encoder.begin_render_pass(&RenderPassDesc {
            label: Some("ssao-blur"),
            color_attachments: &[ColorAttachment {
                view: target.1,
                resolve: None,
                load: LoadOp::DontCare,
                store: StoreOp::Store,
                clear: ClearValue::default(),
            }],
            depth_stencil_attachment: None,
            render_area: area,
            timestamp_writes: timers.map(|set| PassTimestampWrites {
                set,
                beginning_of_pass: first,
                end_of_pass: first + 1,
            }),
            statistics_writes: None,
        });
        encoder.set_viewport(&viewport);
        encoder.set_scissor(&area);
        encoder.bind_graphics_pipeline(blur_pipeline);
        encoder.bind_group(0, blur_groups[index], &[], passes.blur_pipeline_layout);
        encoder.draw(0..3, 0..1);
        encoder.end_render_pass();

        source = target;
    }

    // The reconstruction, at the scene's own extent and over the last blur's
    // output — `crcbl_render::ssao::Ssao::add_passes`' last pass, and the one
    // whose target the forward pass binds.
    if let (Some(target), Some(group)) = (upsampled, upsample_group) {
        encoder.pipeline_barrier(&Barriers {
            images: &[
                ImageBarrier::new(
                    source.0,
                    colour_range(),
                    ResourceState::ColorAttachment,
                    ResourceState::ShaderRead,
                ),
                ImageBarrier::new(
                    target.0,
                    colour_range(),
                    ResourceState::Undefined,
                    ResourceState::ColorAttachment,
                ),
            ],
            ..Barriers::default()
        });
        let first = blurs * 2 + 2;
        let scene = Rect2d::from_size(width, height);
        encoder.begin_render_pass(&RenderPassDesc {
            label: Some("ssao-upsample"),
            color_attachments: &[ColorAttachment {
                view: target.1,
                resolve: None,
                load: LoadOp::DontCare,
                store: StoreOp::Store,
                clear: ClearValue::default(),
            }],
            depth_stencil_attachment: None,
            render_area: scene,
            timestamp_writes: timers.map(|set| PassTimestampWrites {
                set,
                beginning_of_pass: first,
                end_of_pass: first + 1,
            }),
            statistics_writes: None,
        });
        encoder.set_viewport(&Viewport::from_size(width, height));
        encoder.set_scissor(&scene);
        encoder.bind_graphics_pipeline(upsample_pipeline);
        encoder.bind_group(0, group, &[], passes.blur_pipeline_layout);
        encoder.draw(0..3, 0..1);
        encoder.end_render_pass();

        source = target;
    }

    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            source.0,
            colour_range(),
            ResourceState::ColorAttachment,
            ResourceState::TransferSrc,
        )],
        ..Barriers::default()
    });
    encoder.copy_image_to_buffer(&BufferImageCopy {
        buffer: staging,
        buffer_offset: 0,
        buffer_row_length: u32::try_from(pitch / TEXEL_BYTES as u64)
            .expect("a row of a 1080p frame"),
        buffer_image_height: read_height,
        image: source.0,
        image_subresource: ImageSubresourceLayers {
            aspect: ImageAspect::COLOR,
            mip: 0,
            base_layer: 0,
            layer_count: 1,
        },
        image_offset: Offset3d::default(),
        image_extent: Extent3d::d2(read_width, read_height),
    });

    let commands = encoder.finish().expect("recording succeeded");
    device
        .submit(headless.queue, &SubmitInfo::new(&[commands]))
        .expect("submit");
    device.wait_idle().expect("idle");
    device.destroy_command_buffer(commands);

    let mut padded = poisoned((pitch * u64::from(read_height)) as usize);
    headless.readback(staging, pitch * u64::from(read_height), &mut padded);
    let mut image = Vec::with_capacity((read_width * read_height) as usize * TEXEL_BYTES);
    for row in 0..read_height {
        let at = (u64::from(row) * pitch) as usize;
        image.extend_from_slice(&padded[at..at + read_bytes]);
    }

    let timings = match timers {
        Some(set) => {
            let mut readings = vec![0u64; queries as usize];
            device
                .query_results(set, 0, &mut readings)
                .expect("the timestamps resolve");
            labels
                .iter()
                .enumerate()
                .map(|(index, label)| {
                    (
                        label.clone(),
                        readings[index * 2 + 1].saturating_sub(readings[index * 2]),
                    )
                })
                .collect()
        }
        None => Vec::new(),
    };

    if let Some(set) = timers {
        device.destroy_query_set(set);
    }
    if let Some(group) = upsample_group {
        device.destroy_bind_group(group);
    }
    for group in blur_groups {
        device.destroy_bind_group(group);
    }
    device.destroy_bind_group(occlusion_group);
    device.destroy_buffer(staging);
    device.destroy_buffer(uniforms);
    device.destroy_buffer(upload);
    device.destroy_image_view(depth_view);
    device.destroy_image(depth);
    if let Some((image, view)) = upsampled {
        device.destroy_image_view(view);
        device.destroy_image(image);
    }
    if let Some((image, view)) = second {
        device.destroy_image_view(view);
        device.destroy_image(image);
    }
    device.destroy_image_view(blurred_view);
    device.destroy_image(blurred);
    device.destroy_image_view(raw_view);
    device.destroy_image(raw);
    passes.destroy(device);

    Run {
        image,
        extent: (read_width, read_height),
        timings,
    }
}
