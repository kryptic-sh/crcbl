//! Shared fixture, scene builders, readback and image-comparison helpers for
//! the shadow checks.

use crate::harness::{Headless, poisoned};
use crate::mesh_scene::MESH_EXTENT;
use crcbl::hal::{
    Barriers, BufferDesc, BufferImageCopy, BufferUsage, Capability, CommandEncoderDesc, Extent3d,
    Features, Format, HalError, ImageAspect, ImageBarrier, ImageSubresourceLayers,
    ImageSubresourceRange, MemoryLocation, PresentInfo, ResourceState, SubmitInfo, Support,
};

/// Where the open box sits: at the origin, so the camera below looks straight
/// down into it.
pub(super) const BOX_AT: crcbl::math::Vec3 = crcbl::math::Vec3::ZERO;

/// Where the cube hangs: above the box and behind it in `+Z`.
///
/// Out of the box's own footprint, so a camera looking straight down into the
/// box sees the floor rather than the cube — and high enough that the sun below
/// throws its shadow far enough sideways to land on that floor rather than on
/// the cube's own feet.
pub(super) const CUBE_AT: crcbl::math::Vec3 = crcbl::math::Vec3::new(0.0, 1.2, 1.4);

/// The sun's elevation, as the `y` of a direction whose horizontal part is `1`.
///
/// **Chosen so the shadow covers about half the floor and not all of it.** A
/// caster drops `d` onto the floor and its shadow moves `d / SUN_ELEVATION`
/// sideways: too low and the whole floor is dark, so the comparison below has
/// nothing to compare; too high and the shadow lands under the cube and never
/// reaches the box.
const SUN_ELEVATION: f32 = 2.0;

/// How far the sun is towards `+Z`, on [`SUN_ELEVATION`]'s terms.
///
/// The cube is behind the box in `+Z`, so a sun with no `z` at all would throw
/// its shadow along `x` and leave it `+Z` of the floor entirely. This is what
/// walks it back over the box.
const SUN_TOWARDS_Z: f32 = 1.0;

/// A frame drawn under one sun, with its shadow atlas read back beside it.
pub(super) struct ShadowFrame {
    pub(super) image: crcbl_golden::Image,
    /// The swapchain format this frame was drawn into.
    ///
    /// Carried because the atlas viewer's check compares a **derived** grey
    /// against a readback byte, and what a fragment wrote is not what lands in
    /// the buffer where the surface preferred an sRGB format — see
    /// [`crcbl_golden::srgb_encode`]. The fixture takes whatever the
    /// surface offers, so which of the two happened is a fact about the run
    /// rather than a constant.
    pub(super) format: Format,
    /// The atlas as depth, row-major, `atlas_extent()` of them — or the reason
    /// this backend produced none, which is a declared answer rather than a
    /// failure. See [`ShadowFrame::atlas`].
    atlas: Result<Vec<f32>, &'static str>,
    /// Where each atlas slot's map went, in the shape the uniform blocks carry:
    /// a scale into the atlas in `xy` and an offset in `zw`, one row per slot.
    ///
    /// Read off the renderer rather than derived a second time, and that is the
    /// point: `ForwardRenderer::begin_frame` hands this very array to both the
    /// frame block and the atlas viewer's, so a reading placed from it is placed
    /// where the shader was told the map is. See
    /// `super::atlas_view::the_atlas_view_borders_a_subdivided_slot_at_its_own_size`.
    pub(super) rects: [[f32; 4]; crcbl::render::shadow::TILES],
}

impl ShadowFrame {
    /// The whole atlas as depths, or `None` on a backend that declares
    /// [`Capability::DepthImageCopy`] absent.
    ///
    /// **`None` is a claim, not a skip.** Reading a shadow atlas means copying
    /// a *depth* image into a buffer, which is not a copy every backend has: a
    /// depth format is two planes, a sampled one may be stored typeless, and
    /// `crcbl_hal::DIVERGENCES` lists D3D12 and the browser replayer with the
    /// reason each gives. [`render_scene`] records that copy either way — where
    /// the capability is declared present the depths come back and every tile
    /// assertion below runs against them, and where it is declared absent
    /// `render_scene` has already asserted that the recorded copy was *refused*,
    /// with [`HalError::Unsupported`] carrying the same reason
    /// `Device::supports` gave. A backend that declared the gap and then
    /// performed the copy, or that refused it as a malformed descriptor, fails
    /// there rather than arriving here.
    pub(super) fn atlas(&self) -> Option<&[f32]> {
        match &self.atlas {
            Ok(atlas) => Some(atlas),
            Err(why) => {
                eprintln!(
                    "{suite}: shadow — this backend declares no depth-image copy and refused the \
                     atlas readback as it says it does, so the tile assertions have nothing to \
                     read: {why}",
                    suite = crate::SUITE
                );
                None
            }
        }
    }
}

/// Tile `tile` of `atlas`, as depths.
pub(super) fn tile(atlas: &[f32], tile: usize) -> Vec<f32> {
    let (width, _) = crcbl::render::shadow::atlas_extent();
    let (origin_x, origin_y) = crcbl::render::shadow::tile_origin(tile);
    let side = crcbl::render::shadow::TILE;
    (0..side)
        .flat_map(|row| {
            let start = ((origin_y + row) * width + origin_x) as usize;
            atlas[start..start + side as usize].to_vec()
        })
        .collect()
}

/// What one frame of this module draws.
///
/// A struct rather than four arguments, because there are two scenes here now —
/// the sun's wall and the spot's caster — and every line of the plumbing below
/// is the same for both. What differs is exactly these four things.
pub(super) struct ShadowScene<'a> {
    /// What goes in the frame besides the cube: the box for the sun's scene, the
    /// pyramid for the spot's.
    pub(super) prepare: &'a dyn Fn(&mut crcbl::render::ForwardRenderer),
    pub(super) camera: crcbl::render::Camera,
    pub(super) sun: crcbl::render::DirectionalLight,
    /// Where the caller puts the cube — the wall's hanging caster in the sun's
    /// scene, the floor in the spot's.
    pub(super) model: crcbl::math::Mat4,
}

/// The device this module's frames are drawn on, opened once and kept.
///
/// A fixture rather than a local, for `tests/mesh_e2e/skinned_motion.rs`'s
/// reason: the shadow atlas is state the renderer carries **between** frames —
/// `Selection::lay_out` keeps every slot's rectangle and hands one back to
/// `AtlasAllocator::release` only when that slot's map is gone or has changed
/// size — so a helper that opened a device per frame draws every frame against
/// an allocator that has never handed anything out. [`render_scene`] is the
/// one-frame caller and [`render_scenes`] the two-frame one.
pub(super) struct ShadowFixture {
    pub(super) headless: Headless,
    pub(super) renderer: crcbl::render::ForwardRenderer,
    pub(super) pool: crcbl::render::TransientPool,
}

impl ShadowFixture {
    /// Opens the device and puts `scene`'s objects in the frame.
    fn open(scene: &ShadowScene<'_>) -> Self {
        // The mesh suite's own harness, so this frame is drawn at the extent and
        // on the device every other mesh assertion is made against.
        let headless = Headless::open_for_mesh_with(
            Features::GPU_DRIVEN | Features::MESH_SHADER | Features::TASK_SHADER,
        );
        let mut renderer = crcbl::render::ForwardRenderer::new(
            headless.device.as_ref(),
            headless.queue,
            headless.format,
        )
        .expect("the forward renderer builds");
        // The cube first and whatever else the scene wants above it, which is the
        // order the pool has always been filled in.
        crate::mesh_scene::place_cube_at(&mut renderer, scene.model);
        (scene.prepare)(&mut renderer);
        Self {
            headless,
            renderer,
            pool: crcbl::render::TransientPool::new(),
        }
    }

    /// Draws one frame of `scene`'s camera and sun, and reads back both the
    /// tonemapped frame and the shadow atlas.
    pub(super) fn draw(&mut self, scene: &ShadowScene<'_>) -> ShadowFrame {
        let device = self.headless.device.as_ref();
        let (width, height) = MESH_EXTENT;

        let acquired = device
            .acquire_next_frame(self.headless.swapchain)
            .expect("the ring always has an image");
        assert_eq!(acquired.extent, MESH_EXTENT);

        let (atlas_width, atlas_height) = crcbl::render::shadow::atlas_extent();
        let color_bytes = u64::from(width) * u64::from(height) * 4;
        // `D32Float`: one channel of four bytes.
        let atlas_bytes = u64::from(atlas_width) * u64::from(atlas_height) * 4;
        let staging = |label, size| {
            device
                .create_buffer(&BufferDesc {
                    label: Some(label),
                    size,
                    usage: BufferUsage::TRANSFER_DST,
                    memory: MemoryLocation::HostReadback,
                })
                .expect("a readback buffer")
        };
        let color_staging = staging("shadow readback", color_bytes);
        let atlas_staging = staging("shadow atlas readback", atlas_bytes);

        self.renderer
            .begin_frame(device, &scene.camera, &scene.sun, MESH_EXTENT)
            .expect("the uniform buffer is writable");
        // The layout that call just spent, taken before the renderer is released:
        // these are the rectangles this frame's blocks carry, and every slot's map
        // is rendered into the one that names it.
        let rects = self.renderer.shadow_lights().atlas_rects();

        let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
            label: Some("shadow frame"),
            queue: self.headless.queue,
        });
        let compiled = {
            let mut graph = crcbl::render::RenderGraph::new(self.headless.queue);
            let target = graph.import_image(
                "swapchain",
                crcbl::render::ImportedImage {
                    image: acquired.image,
                    view: acquired.view,
                    format: self.headless.format,
                    extent: MESH_EXTENT,
                    initial: ResourceState::Undefined,
                    claim: crcbl::render::InitialClaim::Acquired,
                    final_state: ResourceState::TransferSrc,
                },
            );
            let _ = self
                .renderer
                .add_passes(&mut graph, &self.pool, target, MESH_EXTENT);
            graph.compile(&self.pool).expect("a legal frame")
        };
        compiled
            .execute(device, &mut self.pool, encoder.as_mut(), None)
            .expect("the graph executed");

        encoder.copy_image_to_buffer(&BufferImageCopy {
            buffer: color_staging,
            buffer_offset: 0,
            buffer_row_length: 0,
            buffer_image_height: 0,
            image: acquired.image,
            image_subresource: ImageSubresourceLayers {
                aspect: ImageAspect::COLOR,
                mip: 0,
                base_layer: 0,
                layer_count: 1,
            },
            image_offset: crcbl::hal::Offset3d::default(),
            image_extent: Extent3d::d2(width, height),
        });

        // **Reading the atlas is a declared capability, not a given.** The atlas is
        // `D32Float`, and copying a depth image into a buffer is
        // `Capability::DepthImageCopy` — which D3D12 and the browser replayer both
        // declare absent, each for a reason `crcbl_hal::DIVERGENCES` carries. So the
        // copy is recorded where the backend says it works and *probed on an
        // encoder of its own* where it says it does not: recording it into this one
        // would fail `finish` and take the colour readback down with it, leaving
        // every assertion in this module — including the several that never look at
        // a depth at all — unable to run.
        let atlas_copy = BufferImageCopy {
            buffer: atlas_staging,
            buffer_offset: 0,
            buffer_row_length: 0,
            buffer_image_height: 0,
            image: self.renderer.shadow_atlas(),
            image_subresource: ImageSubresourceLayers {
                aspect: ImageAspect::DEPTH,
                mip: 0,
                base_layer: 0,
                layer_count: 1,
            },
            image_offset: crcbl::hal::Offset3d::default(),
            image_extent: Extent3d::d2(atlas_width, atlas_height),
        };
        let depth_copy = device.supports(Capability::DepthImageCopy);
        if depth_copy.is_yes() {
            // **The one hand-written barrier in this module.** The atlas belongs to
            // the renderer, not to the graph, and the graph left it in `ShaderRead`
            // because that is what the colour pass wanted — so a reader outside the
            // frame has to ask for it. Every barrier *inside* the frame is still
            // the graph's.
            let range = ImageSubresourceRange::all(Format::D32Float);
            let to_source = [ImageBarrier::new(
                self.renderer.shadow_atlas(),
                range,
                ResourceState::ShaderRead,
                ResourceState::TransferSrc,
            )];
            encoder.pipeline_barrier(&Barriers {
                images: &to_source,
                ..Barriers::default()
            });
            encoder.copy_image_to_buffer(&atlas_copy);
            // **And handed straight back**, because there may be another frame
            // after this one: the graph starts each frame from the state it
            // left the atlas in, so a reader outside the frame that borrowed
            // the image owes it in that state. Skip this and the *second*
            // frame's colour pass samples a `TransferSrc` image — which
            // `run-forward-e2e.sh` reports as a `VUID-vkCmdDraw-None-09600`
            // beside a green suite rather than as a failed test.
            let to_read = [ImageBarrier::new(
                self.renderer.shadow_atlas(),
                range,
                ResourceState::TransferSrc,
                ResourceState::ShaderRead,
            )];
            encoder.pipeline_barrier(&Barriers {
                images: &to_read,
                ..Barriers::default()
            });
        }

        let commands = encoder.finish().expect("recording succeeded");
        device
            .submit(self.headless.queue, &SubmitInfo::new(&[commands]))
            .expect("submit");
        device
            .present(
                self.headless.queue,
                &PresentInfo {
                    swapchain: self.headless.swapchain,
                    waits: acquired.present_semaphore.as_slice(),
                    present_id: None,
                },
            )
            .expect("present");
        device.wait_idle().expect("idle");

        let mut color = poisoned(color_bytes as usize);
        self.headless
            .readback(color_staging, color_bytes, &mut color);
        let atlas = match depth_copy {
            Support::Yes => {
                let mut atlas_raw = poisoned(atlas_bytes as usize);
                self.headless
                    .readback(atlas_staging, atlas_bytes, &mut atlas_raw);
                Ok(atlas_raw
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|word| f32::from_le_bytes(*word))
                    .collect())
            }
            // Either refusal means the same thing here — no atlas to read. The
            // second arm is unreachable in practice, because `DepthImageCopy` has no
            // `gating_feature` and `Support::granted` is the only source of it; it
            // is written out rather than wildcarded so a gate arriving later is a
            // decision somebody makes instead of one this `_` makes for them.
            Support::No(why) | Support::NotOnThisDevice(why) => {
                Err(refused_atlas_copy(&self.headless, &atlas_copy, why))
            }
        };

        // Through the ring's own channel order rather than as raw RGBA. The Vulkan
        // original could assume the latter because its fixture only ever opened one
        // format; this fixture takes whatever the surface prefers, and wgpu prefers
        // BGRA. Every measurement below is a mean over the three colour channels, so
        // the order does not change a number — it is here so the pixels a future
        // assertion reads are the pixels it names.
        let order = match self.headless.format {
            Format::Bgra8Unorm | Format::Bgra8UnormSrgb => crcbl_golden::ChannelOrder::Bgra,
            _ => crcbl_golden::ChannelOrder::Rgba,
        };
        let image = crcbl_golden::Image::from_readback(width, height, &color, order)
            .expect("the readback is exactly one image");

        let format = self.headless.format;
        device.destroy_command_buffer(commands);
        device.destroy_buffer(color_staging);
        device.destroy_buffer(atlas_staging);
        ShadowFrame {
            image,
            format,
            atlas,
            rects,
        }
    }

    /// Releases everything in dependency order and asks the fixture what the
    /// device saw.
    pub(super) fn finish(self) {
        let Self {
            headless,
            renderer,
            mut pool,
        } = self;
        let device = headless.device.as_ref();
        renderer.destroy(device);
        pool.destroy(device);
        headless.finish();
    }
}

/// Opens a device, draws `scene`, and reads back both the tonemapped frame and
/// the shadow atlas.
pub(super) fn render_scene(scene: &ShadowScene<'_>) -> ShadowFrame {
    let mut fixture = ShadowFixture::open(scene);
    let frame = fixture.draw(scene);
    fixture.finish();
    frame
}

/// Draws `scene`, runs `between` over the renderer that drew it, and draws it
/// again — **two frames on one device**.
///
/// The arrangement [`render_scene`] cannot express, and the one an assertion
/// about a *released* atlas tile needs: every frame that opens its own device
/// lays its atlas out against an empty allocator, so nothing is ever given back
/// and `AtlasAllocator::release`'s merge never runs under a picture. `between`
/// is what moves the scene — a light re-lit, re-sized or dropped — and the
/// second frame is the one the release happened in.
pub(super) fn render_scenes(
    scene: &ShadowScene<'_>,
    between: &dyn Fn(&mut crcbl::render::ForwardRenderer),
) -> [ShadowFrame; 2] {
    let mut fixture = ShadowFixture::open(scene);
    let first = fixture.draw(scene);
    between(&mut fixture.renderer);
    let second = fixture.draw(scene);
    fixture.finish();
    [first, second]
}

/// **Holds a backend to a declared missing depth-image copy**, and hands back
/// the reason it declared so [`ShadowFrame::atlas`] can carry it.
///
/// The assertion that stands in for the tile checks on such a backend, and the
/// reason this module does not simply stop looking at the atlas when
/// [`Capability::DepthImageCopy`] is absent: a declaration nothing exercises is
/// a sentence in a match arm. Three things have to hold, and each is a distinct
/// way the declaration could be a lie:
///
/// * the copy is **refused** — a backend that declared the gap and then recorded
///   the copy anyway is claiming to be worse than it is, and the atlas readback
///   should come back;
/// * it is refused with [`HalError::Unsupported`], which is the variant the seam
///   documents for "this backend cannot" and the one a caller branches on to
///   pick a fallback. `InvalidDescriptor` here would send that caller looking
///   for a field to correct, and this whole slice exists because `crcbl-dx12`
///   answered exactly that; and
/// * the message carries the reason `Device::supports` gave, so the declaration
///   and the error a caller actually reads cannot drift apart.
///
/// The probe gets its own encoder because the frame's has already been finished
/// and submitted; nothing is submitted from this one, and `finish` failing is
/// the whole result.
fn refused_atlas_copy(
    headless: &Headless,
    copy: &BufferImageCopy,
    why: &'static str,
) -> &'static str {
    let mut probe = headless.device.create_command_encoder(&CommandEncoderDesc {
        label: Some("shadow atlas depth-copy probe"),
        queue: headless.queue,
    });
    probe.copy_image_to_buffer(copy);
    let error = probe.finish().err().unwrap_or_else(|| {
        panic!(
            "this backend declares Capability::DepthImageCopy absent ({why}) and then recorded \
             the copy without complaint. Either the declaration is stale — in which case delete \
             its crcbl_hal::DIVERGENCES entry and let this module read the atlas — or the \
             encoder dropped the copy silently, which is a shadow atlas nobody can check and a \
             frame that looks correct."
        )
    });
    assert!(
        matches!(error, HalError::Unsupported { .. }),
        "this backend refused the atlas copy with {error}, which is not the \
         HalError::Unsupported the seam documents for \"this backend cannot\". A caller branching \
         on that variant to pick a fallback would miss the refusal entirely."
    );
    let text = error.to_string();
    assert!(
        text.contains(why),
        "this backend declares Capability::DepthImageCopy absent because {why:?}, and refused the \
         copy saying {text:?} instead. The declaration a caller reads before recording and the \
         error it reads afterwards have to be the same sentence, or one of them is stale."
    );
    eprintln!(
        "{suite}: shadow — the atlas is not readable on this backend, as declared: {text}",
        suite = crate::SUITE
    );
    why
}

/// The open box under a sun at `to_light`, with the cube hanging over it.
pub(super) fn render_shadowed(to_light: crcbl::math::Vec3) -> ShadowFrame {
    render_scene(&ShadowScene {
        prepare: &|renderer| {
            crate::mesh_scene::place(
                renderer,
                crcbl::render::scene::DEMO_OPEN_BOX,
                crcbl::render::scene::DEMO_UNTINTED,
                crcbl::math::Mat4::from_translation(BOX_AT),
            );
        },
        camera: overhead_camera(),
        sun: crcbl::render::DirectionalLight {
            direction: to_light,
            ..crcbl::render::DirectionalLight::default()
        },
        model: crcbl::math::Mat4::from_translation(CUBE_AT),
    })
}

/// A camera above the box, looking down into it.
///
/// Nearly on the box's axis, so the floor is a square in the middle of the frame
/// with none of it hidden behind a wall — the floor is where every measurement
/// below is taken. Far enough up that the cube, which hangs `+Z` of the box, is
/// outside the cone that reaches the floor and hides none of it.
pub(super) fn overhead_camera() -> crcbl::render::Camera {
    crcbl::render::Camera {
        eye: BOX_AT + crcbl::math::Vec3::new(0.0, 3.0, 0.15),
        target: BOX_AT + crcbl::math::Vec3::new(0.0, -0.5, 0.0),
        up: crcbl::math::Vec3::Y,
        projection: crcbl::render::Projection::default(),
    }
}

/// The mean brightness of a horizontal band of the floor, over `x` in
/// `columns`.
///
/// A band rather than one pixel: PCF makes a shadow edge a gradient a few texels
/// wide, and a single sample lands wherever that gradient happens to be.
pub(super) fn band_brightness(image: &crcbl_golden::Image, columns: std::ops::Range<u32>) -> f32 {
    let rows = (MESH_EXTENT.1 * 7 / 16)..(MESH_EXTENT.1 * 9 / 16);
    let mut total = 0.0f32;
    let mut count = 0u32;
    for y in rows {
        for x in columns.clone() {
            let pixel = image.pixel(x, y).expect("inside the frame");
            total += f32::from(pixel[0]) + f32::from(pixel[1]) + f32::from(pixel[2]);
            count += 1;
        }
    }
    assert!(count > 0, "an empty band measures nothing");
    total / (count as f32 * 3.0)
}

/// A sun coming from `+X` or `-X` at [`SUN_ELEVATION`].
pub(super) fn sun(sign: f32) -> crcbl::math::Vec3 {
    crcbl::math::Vec3::new(sign, SUN_ELEVATION, SUN_TOWARDS_Z).normalize()
}

/// How many pixels of `a` and `b` differ at all, and by how much the worst
/// channel of any of them does.
///
/// The pair rather than one number, because they fail differently: a filter
/// that reached nothing moves *no* pixels, and one that reached the frame
/// through a lane that is almost always zero moves many pixels by one level —
/// which is the shape of a rounding difference between two drivers rather than
/// of a kernel change.
pub(super) fn difference(a: &crcbl_golden::Image, b: &crcbl_golden::Image) -> (usize, u8) {
    difference_over(a, b, 0..MESH_EXTENT.0)
}

/// [`difference`] over `columns` alone, which is how the seam's two sides are
/// asked about separately.
///
/// A count and a worst case rather than the two pixel vectors compared whole:
/// an `assert_eq!` on a quarter of a frame prints a quarter of a frame, and a
/// failure nobody can read is one nobody diagnoses.
pub(super) fn difference_over(
    a: &crcbl_golden::Image,
    b: &crcbl_golden::Image,
    columns: std::ops::Range<u32>,
) -> (usize, u8) {
    let mut moved = 0usize;
    let mut worst = 0u8;
    assert!(!columns.is_empty(), "an empty range compares nothing");
    for y in 0..MESH_EXTENT.1 {
        for x in columns.clone() {
            let (one, two) = (
                a.pixel(x, y).expect("inside the frame"),
                b.pixel(x, y).expect("inside the frame"),
            );
            let apart = one
                .iter()
                .zip(&two)
                .map(|(l, r)| l.abs_diff(*r))
                .max()
                .unwrap_or(0);
            if apart > 0 {
                moved += 1;
                worst = worst.max(apart);
            }
        }
    }
    (moved, worst)
}
