//! Shared openers, console switches, frame recorders, and fixtures for
//! [`super::super::ForwardRenderer`] unit tests.

use super::super::*;
use crate::scene::{DEMO_CUBE, DEMO_UNTINTED};
use crcbl_hal::null::{Event, NullInstance, ObjectKind, Recorder};
use crcbl_hal::{DeviceDesc, DrawIndirect, Features, Instance, QueueKind};

pub(in crate::forward) fn open() -> (Recorder, Box<dyn Device>, QueueHandle) {
    open_with(DeviceDesc::for_adapter(crcbl_hal::AdapterId(0)).optional_features)
}

/// [`open`] asking for `optional_features` instead of
/// [`DeviceDesc::for_adapter`]'s.
///
/// The null preset *has* more than the default request asks for, and a
/// granted feature set is the intersection of the two — so this is how a test
/// reaches a device with something the ordinary one lacks. What it exists for
/// is [`Features::POLYGON_MODE_LINE`]: with the default request, `open`'s
/// device has no line fill mode, which is the other half of the wireframe
/// pair of tests below.
pub(in crate::forward) fn open_with(
    optional_features: Features,
) -> (Recorder, Box<dyn Device>, QueueHandle) {
    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    let device = instance
        .create_device(&DeviceDesc {
            optional_features,
            ..DeviceDesc::for_adapter(adapter.id)
        })
        .expect("the null backend always opens");
    let queue = device.queue(QueueKind::Graphics).expect("always present");
    (recorder, device, queue)
}

/// Puts one of [`scene::demo`]'s meshes in the frame the way a caller does.
///
/// **Insertion order is what the caller decides**, and it is load-bearing:
/// the slot an object lands in is topic 25's hysteresis key. So
/// every test below places its objects in the order the frame used to hold
/// them — the cube first, wherever there is one.
/// The label of every graphics pipeline `recorder`'s device has created, in
/// creation order — so `labels[handle.index()]` names the pipeline a bind
/// of `handle` bound.
///
/// What lets two renderers' bind streams be compared: `build` compiles only
/// the mesh pipelines its scene draws with, so two scenes' renderers hand
/// out different handle values for the same pipeline, and a label is what
/// stays the same. Valid only while no graphics pipeline was destroyed,
/// since the pool reuses a freed slot — which this asserts.
pub(in crate::forward) fn graphics_pipeline_labels(recorder: &Recorder) -> Vec<String> {
    let events = recorder.events();
    assert!(
        !events.iter().any(|event| matches!(
            event,
            Event::Destroyed {
                kind: ObjectKind::GraphicsPipeline
            }
        )),
        "a graphics pipeline was destroyed, so a handle's index is no longer its creation \
         order"
    );
    events
        .into_iter()
        .filter_map(|event| match event {
            Event::Created {
                kind: ObjectKind::GraphicsPipeline,
                label,
            } => Some(label.unwrap_or_default()),
            _ => None,
        })
        .collect()
}

pub(in crate::forward) fn place_demo(
    renderer: &mut ForwardRenderer,
    mesh: usize,
    material: usize,
    transform: Mat4,
) -> InstanceHandle {
    renderer
        .add_instance(&InstanceDesc {
            mesh,
            material,
            transform,
        })
        .expect("a pool of thousands has room for a handful of objects")
}

/// [`scene::demo`]'s cube, placed **first** so it takes the pool slot it has
/// always had.
///
/// `begin_frame` used to write this object for every caller; the tests below
/// that are about a frame with something in it place it themselves now.
pub(in crate::forward) fn place_cube(
    renderer: &mut ForwardRenderer,
    transform: Mat4,
) -> InstanceHandle {
    place_demo(renderer, DEMO_CUBE, DEMO_UNTINTED, transform)
}

/// Serialises the two checks that move
/// [`r_debug_draw`](crate::debug_draw::r_debug_draw), and puts it back
/// afterwards.
///
/// A [`ConVar`](crcbl_console::ConVar) is process-global by design, and
/// `cargo test` runs a crate's tests as threads of *one* process: two checks
/// that move the switch are then two writers to one cell, which shows up as
/// a flake rather than as a failure anybody can read.
/// `crcbl::debug_view::for_test` is the same shape one crate up and there
/// for the same reason; this one is smaller because nothing outside these
/// two tests ever writes the cell.
pub(in crate::forward) fn debug_draw_switch() -> DebugDrawSwitch {
    let guard = DEBUG_DRAW_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let switch = DebugDrawSwitch { _guard: guard };
    switch.set(false);
    switch
}

/// What [`debug_draw_switch`] hands back: the switch is this thread's until
/// it drops, and it goes back off when it does.
pub(in crate::forward) struct DebugDrawSwitch {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl DebugDrawSwitch {
    /// Moves the switch.
    pub(in crate::forward) fn set(&self, on: bool) {
        crate::debug_draw::r_debug_draw
            .set(&crcbl_console::Value::Bool(on))
            .expect("`r_debug_draw` is a writable bool");
    }
}

impl Drop for DebugDrawSwitch {
    fn drop(&mut self) {
        // Off at both ends, so a check that panicked mid-way does not hand
        // the next holder a switched-on layer.
        self.set(false);
    }
}

/// [`debug_draw_switch`]'s lock.
///
/// **First of the two**, when a test takes this and [`ssao_blur_switch`]
/// both — see that function for what the opposite order cost.
static DEBUG_DRAW_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes `r_ssao_blur_passes` for this thread and puts it back at its
/// default when the guard drops.
///
/// [`debug_draw_switch`]'s shape exactly, for its reason: a plain
/// `cargo test` run shares one process between tests, and a variable this
/// one left moved is a frame the next test did not ask for.
///
/// **Every test whose assertion depends on the shape of a frame takes this,
/// not only the one that moves the count.** The variable is a process
/// global and `cargo test` runs this module's tests on threads that share
/// it, so a frame built while
/// [`a_second_occlusion_blur_is_a_pass_the_frame_records`] holds two blurs
/// carries an `ssao-blur-2` pass, a full-screen triangle and a pipeline bind
/// that the test building it never asked for. Taking the guard both
/// serialises against that test and pins the count for the frames this one
/// builds.
///
/// Two shapes need it, and the second is easy to miss. A test comparing a
/// frame against a **literal pass list** breaks whenever the count is two.
/// A test comparing **two frames it built itself** — a difference in draws,
/// an equality between pass lists, a "one pass longer" claim — breaks only
/// when the count *moves between them*, which is a narrower window and why
/// this reproduced at roughly one run in eight rather than every run.
///
/// Both were established by experiment on 2026-09-01 rather than by
/// reading: pinning the count at two reddens the first shape, and making
/// `crate::ssao::blur_passes` alternate reddens the second.
///
/// **A test taking this and [`debug_draw_switch`] takes that one first.**
/// These are two plain mutexes with no ordering between them, so two tests
/// acquiring both in opposite orders deadlock — which is not a hazard this
/// comment is guessing at: adding the guard to the two debug-draw tests
/// above their existing one did exactly that on 2026-09-01, and turned a
/// 0.2 second suite into one that had not finished in ten minutes. It is
/// invisible in a single-threaded run, where the same suite passes in a
/// second, so `--test-threads=1` is not a check for it.
///
/// [`a_second_occlusion_blur_is_a_pass_the_frame_records`]: fn@a_second_occlusion_blur_is_a_pass_the_frame_records
pub(in crate::forward) fn ssao_blur_switch() -> SsaoBlurSwitch {
    let guard = SSAO_BLUR_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let switch = SsaoBlurSwitch { _guard: guard };
    switch.set(1);
    switch
}

/// What [`ssao_blur_switch`] hands back.
pub(in crate::forward) struct SsaoBlurSwitch {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl SsaoBlurSwitch {
    /// Asks for `passes` of them.
    pub(in crate::forward) fn set(&self, passes: i64) {
        crate::ssao::r_ssao_blur_passes
            .set(&crcbl_console::Value::Int(passes))
            .expect("`r_ssao_blur_passes` is a writable int in range");
    }
}

impl Drop for SsaoBlurSwitch {
    fn drop(&mut self) {
        // Back to the shipping count at both ends, so a check that panicked
        // mid-way does not hand the next holder a three-pass frame.
        self.set(1);
    }
}

/// [`ssao_blur_switch`]'s lock.
static SSAO_BLUR_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes `r_ssao_split` for this thread and puts it back when the guard
/// drops.
///
/// [`ssao_blur_switch`]'s shape exactly, for its reason. The seam is what
/// makes the occlusion chain record its second march, so a test about the
/// widest frame a renderer can produce has to hold this as well as the blur
/// count — see `crate::ssao`'s `r_ssao_split`.
///
/// **Every test comparing [`ForwardRenderer::counters`]' draws with
/// [`recorded_draws`] takes this too**, because that march is a draw the
/// counters leave out (`Ssao::passes` says why): a frame built while
/// another test holds a seam records one draw more than it counts. Found
/// on 2026-11-01 by the mesh-tail test reading 13 against 14 under a
/// threaded `cargo test`, and confirmed by a seam on by default reddening
/// every such test that did not hold this.
pub(in crate::forward) fn ssao_split_switch() -> SsaoSplitSwitch {
    let guard = SSAO_SPLIT_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let switch = SsaoSplitSwitch { _guard: guard };
    switch.set(0.0);
    switch
}

/// What [`ssao_split_switch`] hands back.
pub(in crate::forward) struct SsaoSplitSwitch {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl SsaoSplitSwitch {
    /// Asks for a seam at `at`, or for none at zero.
    pub(in crate::forward) fn set(&self, at: f32) {
        crate::ssao::r_ssao_split
            .set(&crcbl_console::Value::Float(at))
            .expect("`r_ssao_split` is a writable float in range");
    }
}

impl Drop for SsaoSplitSwitch {
    fn drop(&mut self) {
        // Back to the default at both ends, so a check that panicked
        // mid-way does not hand the next holder a comparing frame.
        self.set(0.0);
    }
}

/// [`ssao_split_switch`]'s lock.
///
/// **Third in the lock order**: after [`DEBUG_DRAW_SWITCH`] and
/// [`SSAO_BLUR_SWITCH`], and before [`SSAO_SLICE_SWITCH`],
/// `crate::ssao::TECHNIQUE_SWITCH` and `crate::shadow::FILTER_SWITCH`.
static SSAO_SPLIT_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes `r_shadow_filter` and `r_shadow_split` for this thread and puts
/// them both back at their defaults when the guard drops.
///
/// [`ssao_split_switch`]'s shape, with two variables under one lock because
/// they are read into one row of one block — `crate::shadow::FILTER_SWITCH`
/// is where that is argued, and why the lock lives there rather than beside
/// this function: `crate::shadow`'s own tests move the same two.
pub(in crate::forward) fn shadow_filter_switch() -> ShadowFilterSwitch {
    let guard = crate::shadow::FILTER_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let switch = ShadowFilterSwitch { _guard: guard };
    switch.reset();
    switch
}

/// What [`shadow_filter_switch`] hands back.
pub(in crate::forward) struct ShadowFilterSwitch {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl ShadowFilterSwitch {
    /// Asks for `filter` on the near side of the seam.
    pub(in crate::forward) fn filter(&self, filter: shadow::Filter) {
        crate::shadow::r_shadow_filter
            .set(&crcbl_console::Value::Enum(filter.label()))
            .expect("`r_shadow_filter` is a writable enum in the set");
    }

    /// Asks for a seam at `at`, or for none at zero.
    pub(in crate::forward) fn seam(&self, at: f32) {
        crate::shadow::r_shadow_split
            .set(&crcbl_console::Value::Float(at))
            .expect("`r_shadow_split` is a writable float in range");
    }

    /// Asks for `texels` of constant bias.
    pub(in crate::forward) fn bias(&self, texels: f32) {
        crate::shadow::r_shadow_bias
            .set(&crcbl_console::Value::Float(texels))
            .expect("`r_shadow_bias` is a writable float in range");
    }

    /// Asks for `texels` of normal offset.
    pub(in crate::forward) fn offset(&self, texels: f32) {
        crate::shadow::r_shadow_normal_offset
            .set(&crcbl_console::Value::Float(texels))
            .expect("`r_shadow_normal_offset` is a writable float in range");
    }

    /// Back to the frame every golden was blessed as.
    pub(in crate::forward) fn reset(&self) {
        self.filter(shadow::shipped_filter());
        self.seam(0.0);
        self.bias(shipped_float(&crate::shadow::r_shadow_bias));
        self.offset(shipped_float(&crate::shadow::r_shadow_normal_offset));
    }
}

/// The float `var` declares as its default — what a frame nobody typed at
/// is drawn with, read off the variable rather than written down here.
fn shipped_float(var: &crcbl_console::ConVar) -> f32 {
    match var.default() {
        crcbl_console::Value::Float(shipped) => *shipped,
        other => panic!("`{}` defaults to {other:?}, not to a float", var.name()),
    }
}

impl Drop for ShadowFilterSwitch {
    fn drop(&mut self) {
        // Back to the defaults at both ends, so a check that panicked
        // mid-way does not hand the next holder a comparing frame.
        self.reset();
    }
}

/// Takes `r_ssao_slices` for this thread and puts it back at its default
/// when the guard drops.
///
/// [`ssao_blur_switch`]'s shape exactly, for its reason: a plain
/// `cargo test` run shares one process between tests, and a variable this
/// one left moved is a frame the next test did not ask for.
pub(in crate::forward) fn ssao_slice_switch() -> SsaoSliceSwitch {
    let guard = SSAO_SLICE_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let switch = SsaoSliceSwitch { _guard: guard };
    switch.set(i64::from(ssao::SLICE_COUNT_DEFAULT));
    switch
}

/// What [`ssao_slice_switch`] hands back.
pub(in crate::forward) struct SsaoSliceSwitch {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl SsaoSliceSwitch {
    /// Asks each pixel for `slices` of them.
    pub(in crate::forward) fn set(&self, slices: i64) {
        crate::ssao::r_ssao_slices
            .set(&crcbl_console::Value::Int(slices))
            .expect("`r_ssao_slices` is a writable int in range");
    }
}

impl Drop for SsaoSliceSwitch {
    fn drop(&mut self) {
        // Back to the shipping count at both ends, so a check that panicked
        // mid-way does not hand the next holder a four-slice frame — which
        // is a frame every golden in this workspace was blessed without.
        self.set(i64::from(ssao::SLICE_COUNT_DEFAULT));
    }
}

/// [`ssao_slice_switch`]'s lock.
static SSAO_SLICE_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes `r_ssao_technique` for this thread and puts it back at its default
/// when the guard drops.
///
/// [`ssao_blur_switch`]'s shape exactly, for its reason — and this one moves
/// a **pipeline** rather than a lane of a uniform block, so a frame that
/// picked it up from another thread's test gathers through a shader that
/// test never selected.
///
/// **Its lock lives in `crate::ssao`** rather than beside this function, and
/// it is the one switch here whose does: `ssao`'s own
/// `the_seams_other_side_is_the_technique_that_ships` moves the same
/// variable, and a second mutex would serialise neither against the other.
/// See `crate::ssao::TECHNIQUE_SWITCH` for where it sits in the order.
pub(in crate::forward) fn ssao_technique_switch() -> SsaoTechniqueSwitch {
    let guard = crate::ssao::TECHNIQUE_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let switch = SsaoTechniqueSwitch { _guard: guard };
    switch.set(shipped_technique_name());
    switch
}

/// The technique name the chain ships, and the one
/// [`ssao_technique_switch`] restores.
///
/// **Read off the variable rather than written down**, which is
/// [`the_comparison_seam_marches_twice_over_columns_that_tile_the_gather`]'s
/// rule about the slice count and for its reason: which value ships is a
/// thing that moves, and a test naming the wrong one would be comparing the
/// shipped configuration against itself.
///
/// [`the_comparison_seam_marches_twice_over_columns_that_tile_the_gather`]: fn@the_comparison_seam_marches_twice_over_columns_that_tile_the_gather
fn shipped_technique_name() -> &'static str {
    match crate::ssao::r_ssao_technique.default() {
        crcbl_console::Value::Enum(name) => name,
        other => panic!("`r_ssao_technique` defaults to {other:?}, not to a technique name"),
    }
}

/// A name from the variable's own set that is **not** the one it ships.
///
/// [`shipped_technique_name`]'s clause from the other side: the tests below
/// need a technique to move the console to, and picking it out of the
/// declared set is what keeps them from naming one the variable does not
/// offer — or, if a third arrived, from silently going on comparing the
/// same two.
pub(in crate::forward) fn other_technique_name() -> &'static str {
    let crcbl_console::Kind::Enum(names) = crate::ssao::r_ssao_technique.kind() else {
        panic!("`r_ssao_technique` is an enum variable");
    };
    let ships = shipped_technique_name();
    names
        .iter()
        .copied()
        .find(|name| *name != ships)
        .expect("`r_ssao_technique` offers a technique other than the one it ships")
}

/// What [`ssao_technique_switch`] hands back.
pub(in crate::forward) struct SsaoTechniqueSwitch {
    _guard: std::sync::MutexGuard<'static, ()>,
}

impl SsaoTechniqueSwitch {
    /// Asks for the gather `name` selects.
    pub(in crate::forward) fn set(&self, name: &'static str) {
        crate::ssao::r_ssao_technique
            .set(&crcbl_console::Value::Enum(name))
            .expect("`r_ssao_technique` is a writable enum in the set");
    }
}

impl Drop for SsaoTechniqueSwitch {
    fn drop(&mut self) {
        // Back to what ships at both ends, so a check that panicked mid-way
        // does not hand the next holder a frame gathered through the cheap
        // tier — which is a frame no golden in this workspace was blessed
        // on.
        self.set(shipped_technique_name());
    }
}

/// Every draw the recorded stream holds, whichever call recorded it.
///
/// Not scoped to a pass, unlike [`commands_in_pass`]: what
/// [`ForwardRenderer::counters`] claims is a count over the *whole* frame, so
/// the thing to compare it against is the whole frame.
pub(in crate::forward) fn recorded_draws(recorder: &Recorder) -> usize {
    use crcbl_hal::null::Command;

    recorder
        .commands()
        .into_iter()
        .filter(|command| {
            matches!(
                command,
                Command::Draw { .. }
                    | Command::DrawIndexed { .. }
                    | Command::DrawIndirect(_)
                    | Command::DrawIndexedIndirect(_)
                    | Command::DrawIndirectCount(_)
                    | Command::DrawIndexedIndirectCount(_)
                    | Command::DrawMeshTasks { .. }
                    | Command::DrawMeshTasksIndirect(_)
            )
        })
        .count()
}

/// Opens a null device offering `optional` on top of the mesh path, and
/// asserts it really selected that path.
///
/// Asked for rather than merely reported, because a device grants what it
/// enabled: leaving mesh shaders out of the optional set opens a device on
/// an indirect tail and tests nothing.
///
/// The adapter has [`Features::DRAW_INDEX`] too, which a device is granted
/// only where `optional` asks for it — so a test that does not gets the
/// mesh tail's call per bucket.
pub(in crate::forward) fn open_mesh_path(
    recorder: &Recorder,
    optional: Features,
) -> (Box<dyn Device>, QueueHandle) {
    let caps = crcbl_hal::DeviceCaps {
        features: Features::GPU_DRIVEN
            | Features::MESH_SHADER
            | Features::TASK_SHADER
            | Features::DRAW_INDEX,
        limits: crcbl_hal::Limits::desktop(),
    };
    let instance = NullInstance::new(caps).with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    assert_eq!(
        instance
            .adapter_caps(adapter.id)
            .expect("the null backend describes its adapter")
            .geometry_path(),
        GeometryPath::MeshShader,
        "a device with mesh shaders selects them, which is the case this is about"
    );
    let device = instance
        .create_device(&DeviceDesc {
            label: None,
            adapter: adapter.id,
            required_features: Features::COMPUTE,
            optional_features: Features::GPU_DRIVEN | Features::MESH_SHADER | optional,
            compatible_surface: None,
        })
        .expect("the null backend always opens");
    assert_eq!(
        device.caps().geometry_path(),
        GeometryPath::MeshShader,
        "and the opened device still selects it"
    );
    let queue = device.queue(QueueKind::Graphics).expect("always present");
    (device, queue)
}

/// A renderer with a shadowed spot beside the sun's cascades and a caster
/// for both to draw, which is the smallest scene the atlas cache has
/// anything to say about: without a light tile the only maps are the
/// cascades, and without a caster every tile is a clear.
pub(in crate::forward) fn shadow_cache_scene(
    device: &dyn Device,
    queue: QueueHandle,
) -> (ForwardRenderer, InstanceHandle) {
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    // Pinned, on `set_shadow_cadence`'s own terms: the console's two limits
    // are process-global and `the_console_moves_both_limits` holds them at
    // a four-frame hold and three faces a frame for the length of its
    // check. A cache test reading the console inside that window reports
    // "did not settle" — seen in the wild on 2026-09-04, and reproduced by
    // holding both limits at those values inside the arm's own process,
    // which the pin makes harmless.
    renderer.set_shadow_cadence(Some(shadow::Cadence::EVERY_FRAME));
    let cube = place_cube(&mut renderer, Mat4::IDENTITY);
    renderer.set_lights(&[shadowable_spot(-1.0)]);
    (renderer, cube)
}

/// Compiles one frame and names the passes it turned out to be, in order.
///
/// Compiled and not executed: what a pass costs is not the question here,
/// only which of them the frame declared. Names rather than a count since
/// the toggles landed — a count says a frame lost two passes and a list says
/// *which* two, which is the difference between "the switch did something"
/// and "the switch did the thing it is for".
pub(in crate::forward) fn passes_in_a_frame(
    device: &dyn Device,
    queue: QueueHandle,
    renderer: &mut ForwardRenderer,
    imported: ImportedImage,
    pool: &crate::TransientPool,
    extent: (u32, u32),
) -> Vec<String> {
    renderer
        .begin_frame(
            device,
            &Camera::default(),
            &DirectionalLight::default(),
            extent,
        )
        .expect("write");
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    renderer.add_passes(&mut graph, pool, target, extent);
    graph
        .compile(pool)
        .expect("a legal frame")
        .passes()
        .iter()
        .map(|pass| pass.label().to_string())
        .collect()
}

/// A spot at `x` that [`shadow::Selection`] will give a tile: finite, a
/// radius, a direction and a cone well inside the widest one allowed.
/// A shadowed point light, which is [`shadow::POINT_FACES`] maps rather
/// than one.
///
/// The spot beside it is one tile and one face, so a scene built only from
/// spots cannot tell a budget counting **faces** from one counting groups —
/// which is what this exists to give a check something to bind on.
pub(in crate::forward) fn shadowable_point(x: f32) -> Light {
    Light::Point(crate::light::PointLight {
        position: Vec3::new(x, 2.0, 0.0),
        radius: 8.0,
        color: Vec3::ONE,
        fill: false,
    })
}

pub(in crate::forward) fn shadowable_spot(x: f32) -> Light {
    Light::Spot(crate::light::SpotLight {
        position: Vec3::new(x, 2.0, 0.0),
        radius: 8.0,
        color: Vec3::ONE,
        direction: -Vec3::Y,
        inner_angle: 0.3,
        outer_angle: 0.6,
        fill: false,
    })
}

/// Every gather pipeline the frame bound, in the order the marches ran.
///
/// [`the_comparison_seam_marches_twice_over_columns_that_tile_the_gather`]'s
/// `marches` closure asking the other question of the same stream: that one
/// reads the scissor and the group, and this one reads the pipeline. Only
/// the `ssao` and `ssao-shipped` passes are looked at, because every other
/// pass in the chain binds a pipeline too and a filter over the whole stream
/// would be counting blurs.
///
/// [`the_comparison_seam_marches_twice_over_columns_that_tile_the_gather`]: fn@the_comparison_seam_marches_twice_over_columns_that_tile_the_gather
pub(in crate::forward) fn gathers_bound(
    recorder: &Recorder,
    from: usize,
) -> Vec<crcbl_hal::GraphicsPipelineHandle> {
    use crcbl_hal::null::Command;

    let mut inside = false;
    let mut found = Vec::new();
    for command in &recorder.commands()[from..] {
        if let Some((_, label)) = command.opens_pass() {
            inside = matches!(label, Some("ssao" | "ssao-shipped"));
            continue;
        }
        if matches!(command, Command::EndRenderPass | Command::EndComputePass) {
            inside = false;
            continue;
        }
        if let (true, Command::BindGraphicsPipeline(pipeline)) = (inside, command) {
            found.push(*pipeline);
        }
    }
    found
}

/// One mesh-table entry, decoded from the bytes that reached the device.
pub(in crate::forward) fn mesh_entry(
    recorder: &Recorder,
    renderer: &ForwardRenderer,
    id: u32,
) -> crcbl_shaders::mesh::GpuMesh {
    let table = recorder
        .buffer_bytes(renderer.pool.table_buffer())
        .expect("the table is live");
    let at = id as usize * crcbl_shaders::mesh::MESH_ENTRY_STRIDE;
    crcbl_shaders::mesh::GpuMesh::from_bytes(
        table[at..at + crcbl_shaders::mesh::MESH_ENTRY_STRIDE]
            .try_into()
            .expect("one whole entry"),
    )
}

// --- skinning: the seam a caller draws a skinned mesh through -----------

/// A renderer with [`scene::demo`]'s cube reserved for skinning, and a
/// [`Skinning`] built against that renderer's own vertex pool.
pub(in crate::forward) struct SkinnedFixture {
    pub(in crate::forward) renderer: ForwardRenderer,
    pub(in crate::forward) skinning: Skinning,
    pub(in crate::forward) skinned: SkinnedMesh,
    pub(in crate::forward) palette: Vec<Mat4>,
    pub(in crate::forward) bindings: Vec<crcbl_shaders::skinning::SkinBinding>,
}

impl SkinnedFixture {
    pub(in crate::forward) fn build(device: &dyn Device, queue: QueueHandle) -> Self {
        Self::build_with_scene(device, queue, &scene::demo())
    }

    /// [`SkinnedFixture::build`] over `scene` in place of
    /// [`scene::demo`], which must hold [`DEMO_CUBE`].
    pub(in crate::forward) fn build_with_scene(
        device: &dyn Device,
        queue: QueueHandle,
        scene: &SceneDesc<'_>,
    ) -> Self {
        let mut renderer =
            ForwardRenderer::with_scene(device, queue, Format::Rgba8UnormSrgb, scene)
                .expect("the null backend accepts every descriptor");
        let skinned = renderer
            .reserve_skinned(DEMO_CUBE)
            .expect("a default pool has room for two halves of a cube");
        let skinning = Skinning::new(
            device,
            &crate::skinning::SkinningDesc {
                label: Some("skinned fixture"),
                frames: FRAMES_IN_FLIGHT,
                ranges: 1,
                joints: 1,
                bindings: skinned.vertex_count(),
                // The renderer's own pool, which is the whole of what makes
                // the dispatch's output reachable by its draws.
                vertices: renderer.vertex_buffer(),
                attribute_base: renderer.attribute_base(),
            },
        )
        .expect("the null backend accepts every descriptor");
        let bindings = vec![
            crcbl_shaders::skinning::SkinBinding {
                joints: [0; crcbl_shaders::skinning::JOINTS_PER_VERTEX],
                weights: [1.0, 0.0, 0.0, 0.0],
            };
            skinned.vertex_count() as usize
        ];
        Self {
            renderer,
            skinning,
            skinned,
            palette: vec![Mat4::IDENTITY],
            bindings,
        }
    }

    /// One skinned frame's `begin_skinned_frame`, with this fixture's single
    /// range.
    pub(in crate::forward) fn begin(&mut self, device: &dyn Device) {
        let range = self.skinned.skin_range(&self.palette, &self.bindings);
        self.renderer
            .begin_skinned_frame(
                device,
                &mut self.skinning,
                &[range],
                &Camera::default(),
                &DirectionalLight::default(),
                TEST_EXTENT,
            )
            .expect("a legal skinning plan");
    }

    pub(in crate::forward) fn destroy(mut self, device: &dyn Device) {
        self.renderer.release_skinned(self.skinned);
        self.skinning.destroy(device);
        self.renderer.destroy(device);
    }
}

/// The record `handle` names, out of the ring buffer **this frame draws
/// from** rather than out of the pool's host mirror.
///
/// A mirror and a buffer that disagree is exactly the defect a re-pointing
/// design can have, so every claim about a skinned instance's bases is read
/// off the bytes a shader would.
pub(in crate::forward) fn instance_record(
    recorder: &Recorder,
    renderer: &ForwardRenderer,
    handle: InstanceHandle,
) -> mesh::GpuInstance {
    let buffer = renderer.instances.buffers()[renderer.frame()];
    let bytes = recorder.buffer_bytes(buffer).expect("the ring is live");
    let index = renderer
        .instances
        .index(handle)
        .expect("the object is live") as usize;
    let at = index * mesh::INSTANCE_STRIDE;
    mesh::GpuInstance::from_bytes(
        bytes[at..at + mesh::INSTANCE_STRIDE]
            .try_into()
            .expect("one whole instance"),
    )
}

/// One frame recorded end to end: `begin_frame`, the graph, and an encoder
/// the commands land in.
///
/// Returned rather than cleaned up here because the caller reads the
/// recorder afterwards, and everything below must outlive that.
pub(in crate::forward) struct Frame {
    pub(in crate::forward) imported: ImportedImage,
    pub(in crate::forward) pool: crate::TransientPool,
    pub(in crate::forward) commands: crcbl_hal::CommandBufferHandle,
}

impl Frame {
    /// Releases the frame and the image it drew into, leaving the renderer
    /// alive for another one.
    pub(in crate::forward) fn release(self, device: &dyn Device) {
        device.destroy_command_buffer(self.commands);
        let mut pool = self.pool;
        pool.destroy(device);
        device.destroy_image_view(self.imported.view);
        device.destroy_image(self.imported.image);
    }

    /// Releases the frame, the renderer and the image it drew into.
    pub(in crate::forward) fn finish(self, device: &dyn Device, renderer: ForwardRenderer) {
        self.release(device);
        renderer.destroy(device);
    }
}

/// Everything one labelled pass recorded, and nothing any other pass did.
///
/// **Every draw assertion below is scoped through this**, and the reason is
/// topic 18: the frame now records the same indirect call the colour pass
/// records once per shadow cascade as well, out of that cascade's own
/// arguments. A test filtering the whole stream for `DrawIndexedIndirect`
/// would see one per cascade as well as the colour pass's, and could not
/// say which pass any of them belonged to — so "the forward pass records one
/// call per bucket" would become a claim about a total, which a shadow pass
/// recording the wrong thing could satisfy.
/// The compute dispatches a default frame's **resolve** records, which
/// every dispatch count in this module sees and none of them is about.
///
/// `RenderEffects::DEFAULT_STACK` carries `CMAA2`, whose edge detect and
/// shape classification are dispatches; its apply is a draw and does not
/// count here. `each_effect_toggle_removes_exactly_the_passes_it_owns` is
/// what pins the resolve's pass list itself, so a tier that grew a dispatch
/// fails there first and arrives here as a second red rather than as a
/// silent skew.
pub(in crate::forward) const RESOLVE_DISPATCHES: usize = 2;

pub(in crate::forward) fn commands_in_pass(
    recorder: &crcbl_hal::null::Recorder,
    label: &str,
) -> Vec<crcbl_hal::null::Command> {
    use crcbl_hal::null::Command;

    let mut inside = false;
    let mut out = Vec::new();
    for command in recorder.commands() {
        if let Some((_, recorded)) = command.opens_pass() {
            inside = recorded == Some(label);
            continue;
        }
        if matches!(command, Command::EndRenderPass | Command::EndComputePass) {
            inside = false;
            continue;
        }
        if inside {
            out.push(command);
        }
    }
    assert!(!out.is_empty(), "no pass labelled `{label}` recorded work");
    out
}

/// The extent every helper frame in this module is drawn at.
///
/// Named since the bloom chain, whose length is a function of it — see
/// [`crate::bloom`] — so a test comparing a pass count against
/// [`fullscreen_passes`] has to ask about the same size the frame was drawn
/// at. Small on purpose: two chain levels is enough for every arm here, and
/// [`the_pass_bound_is_the_widest_frame_the_renderer_records`] is the one
/// test that needs a frame large enough for six.
///
/// [`the_pass_bound_is_the_widest_frame_the_renderer_records`]: fn@the_pass_bound_is_the_widest_frame_the_renderer_records
pub(in crate::forward) const TEST_EXTENT: (u32, u32) = (64, 48);

/// The effects a caller has to ask for, because the default stack leaves
/// them out — see [`RenderEffects::DEFAULT_STACK`].
///
/// Named rather than written out at each of the three sites that force them
/// on, because the point of those sites is "every effect there is" and the
/// bug they exist to catch is a new effect joining the set and one site
/// still measuring the old one while calling it the whole stack. They are
/// held out of the default for different reasons — [`crate::effects`] gives
/// each, and [`RenderEffects::CONTACT_SHADOWS`]'s is the only one that is a
/// pending re-bless rather than a decision — and share only that a test
/// wanting the widest frame must ask.
///
/// **Named for what it is rather than for what most of it is**: the set held
/// four post passes and a resolve when it was `POST_EFFECTS`, and the contact
/// march is neither.
pub(in crate::forward) const OUTSIDE_THE_DEFAULT: RenderEffects = RenderEffects::BLOOM
    .union(RenderEffects::ANTIALIASING)
    .union(RenderEffects::VOLUMETRIC_FOG)
    .union(RenderEffects::AUTO_EXPOSURE)
    .union(RenderEffects::CMAA2)
    .union(RenderEffects::CONTACT_SHADOWS);

/// The default sun, turned a little further round for each `lap`.
///
/// Topic 45's static-caching rung means a second frame over
/// a scene nothing moved in records **no shadow pass at all** — see
/// [`ForwardRenderer::shadow_atlas_cached`]. That is the feature, and it is
/// a difference that every A/B drawing two frames from one renderer would
/// otherwise be measuring on top of the one it is about. Turning the sun is
/// the smallest input the atlas depends on: the cascades are refitted, so
/// the atlas is redrawn, and no pass, pipeline or draw of the frame moves
/// with it.
///
/// Lap zero is [`DirectionalLight::default`] exactly, so a test whose first
/// frame is the ordinary one keeps the frame every other test draws.
pub(in crate::forward) fn moving_sun(lap: u32) -> DirectionalLight {
    let sun = DirectionalLight::default();
    // A degree a lap, about the axis the default direction is not parallel
    // to. Small enough that every cascade still sees the scene, and large
    // enough that the snapped cascade origin actually moves.
    let turn = Mat4::from_rotation_y(
        f32::from(u16::try_from(lap).expect("a handful of laps")) * std::f32::consts::PI / 180.0,
    );
    DirectionalLight {
        direction: turn.transform_vector3(sun.direction).normalize(),
        ..sun
    }
}

/// [`frame`] drawn under [`moving_sun`], so this frame's shadow atlas is
/// not the one the lap before it left in the image.
pub(in crate::forward) fn frame_moving_the_sun(
    device: &dyn Device,
    renderer: &mut ForwardRenderer,
    queue: QueueHandle,
    lap: u32,
) -> Frame {
    frame_lit_by(device, renderer, queue, &moving_sun(lap))
}

pub(in crate::forward) fn frame(
    device: &dyn Device,
    renderer: &mut ForwardRenderer,
    queue: QueueHandle,
) -> Frame {
    frame_lit_by(device, renderer, queue, &DirectionalLight::default())
}

fn frame_lit_by(
    device: &dyn Device,
    renderer: &mut ForwardRenderer,
    queue: QueueHandle,
    sun: &DirectionalLight,
) -> Frame {
    frame_seen_from(device, renderer, queue, &Camera::default(), sun)
}

pub(in crate::forward) fn frame_seen_from(
    device: &dyn Device,
    renderer: &mut ForwardRenderer,
    queue: QueueHandle,
    camera: &Camera,
    sun: &DirectionalLight,
) -> Frame {
    renderer
        .begin_frame(device, camera, sun, TEST_EXTENT)
        .expect("write");
    let imported = swapchain_image(device);
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    let mut pool = crate::TransientPool::new();
    renderer.add_passes(&mut graph, &pool, target, TEST_EXTENT);
    let compiled = graph.compile(&pool).expect("a legal frame");
    let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
        label: Some("forward frame"),
        queue,
    });
    compiled
        .execute(device, &mut pool, encoder.as_mut(), None)
        .expect("the graph executed");
    let commands = encoder.finish().expect("recording succeeded");
    Frame {
        imported,
        pool,
        commands,
    }
}

/// A stand-in for the acquired swapchain image the frame normally ends in,
/// at [`TEST_EXTENT`].
pub(in crate::forward) fn swapchain_image(device: &dyn Device) -> ImportedImage {
    swapchain_image_at(device, TEST_EXTENT)
}

/// The same, at an extent of the caller's choosing.
///
/// A frame's attachments must all be one size — the graph refuses a pass
/// whose colour target and depth disagree — so a test drawing at anything
/// but [`TEST_EXTENT`] has to import a target of that size too.
pub(in crate::forward) fn swapchain_image_at(
    device: &dyn Device,
    extent: (u32, u32),
) -> ImportedImage {
    let format = Format::Rgba8UnormSrgb;
    let image = device
        .create_image(&crcbl_hal::ImageDesc {
            label: Some("fake swapchain image"),
            image_type: crcbl_hal::ImageType::D2,
            extent: crcbl_hal::Extent3d::d2(extent.0, extent.1),
            format,
            mip_levels: 1,
            samples: 1,
            usage: crcbl_hal::ImageUsage::COLOR_ATTACHMENT | crcbl_hal::ImageUsage::PRESENT,
        })
        .expect("an image");
    let view = device
        .create_image_view(&crcbl_hal::ImageViewDesc {
            label: Some("fake swapchain view"),
            image,
            view_type: crcbl_hal::ImageViewType::D2,
            format,
            range: crcbl_hal::ImageSubresourceRange::all(format),
        })
        .expect("a view");
    ForwardRenderer::present_target(image, view, format, extent)
}
