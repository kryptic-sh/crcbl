//! Atmosphere LUT marching, reprojection, air compositing, and ambient writes.

use super::*;

/// A sun ten degrees or so above the horizon, and one further round: two
/// atmospheres whose LUTs are nowhere near each other, so a comparison
/// between them cannot pass by the two skies being alike.
///
/// Spelled as directions rather than as angles for
/// `crcbl_shaders::atmosphere`'s reason — nothing here takes a `sin` of its
/// own — and normalised by `Atmosphere::parameters` on the way in.
const MOVED_SUN: Atmosphere = Atmosphere {
    sun_direction: Vec3::new(1.0, 0.2, 0.0),
    ..Atmosphere::NOON
};

/// [`MOVED_SUN`] again, further round and lower.
const MOVED_AGAIN: Atmosphere = Atmosphere {
    sun_direction: Vec3::new(1.0, 0.05, 0.5),
    ..Atmosphere::NOON
};

/// Frames the striped march takes to cross the LUT.
const MARCH_FRAMES: usize = crcbl_shaders::atmosphere::SKY_VIEW_HEIGHT / SKY_VIEW_BUILD_ROWS;

/// The bytes the most recent sky-view LUT upload put on the device.
///
/// `crate::sky_pass` writes the whole buffer at offset zero on every frame
/// that has an atmosphere, into the slot that frame is using — so the last
/// write to any of the ring's buffers is the LUT the frame just recorded
/// would draw. That is the only place the presented LUT is observable: the
/// renderer's own copy is what a test could assert about instead, and it
/// would then be asserting about the thing rather than about what reached
/// the device.
fn presented_lut(recorder: &Recorder, luts: &[BufferHandle]) -> Vec<u8> {
    recorder
        .events()
        .into_iter()
        .rev()
        .find_map(|event| match event {
            crcbl_hal::null::Event::BufferWritten { buffer, .. } if luts.contains(&buffer) => {
                recorder.buffer_bytes(buffer)
            }
            _ => None,
        })
        .expect("a frame with an atmosphere uploads a sky-view LUT")
}

/// A renderer with an atmosphere set and its first LUT marched, and the
/// buffers that LUT reaches the device through.
///
/// The three tests below all start here: the first march is synchronous, so
/// one frame is what it takes to have a sky to be stale about.
fn with_marched_atmosphere(
    device: &dyn Device,
    queue: QueueHandle,
    atmosphere: Atmosphere,
) -> (ForwardRenderer, Vec<BufferHandle>) {
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb)
        .expect("the null backend builds a renderer");
    let luts = renderer.primary.sky_pass.luts().to_vec();
    renderer.set_atmosphere(Some(atmosphere));
    atmosphere_frame(&mut renderer, device);
    (renderer, luts)
}

/// One frame of the atmosphere tests: nothing is drawn, and `begin_frame`
/// is what writes the blocks and steps the march.
fn atmosphere_frame(renderer: &mut ForwardRenderer, device: &dyn Device) {
    renderer
        .begin_frame(
            device,
            &Camera::default(),
            &DirectionalLight::default(),
            (64, 48),
        )
        .expect("the frame's blocks are written");
}

/// A sun that moved is marched a stripe per frame, and every frame until it
/// is finished still uploads the LUT of the sun before it.
///
/// **The amortisation, from the device's side.** Before this, one
/// `begin_frame` marched the whole LUT, so a scene that swept its sun paid
/// tens of milliseconds of CPU in every frame. The claim now is three
/// things at once, and only the middle one is about performance: the march
/// advances by `SKY_VIEW_BUILD_ROWS` per frame, the bytes reaching the
/// device meanwhile are the *previous* sun's rather than a half-marched
/// sky, and the new sun's LUT arrives whole on the frame the march ends.
///
/// **And the aerial-perspective LUT keeps the same pace**: it rides the
/// same stripes, so it too uploads the previous sun's air on every frame
/// of the march and the new sun's on the frame that ends it — the lag
/// behind a moving sun is [`MARCH_FRAMES`] for both, and the two never
/// reach the device a sun apart.
#[test]
fn a_moving_sun_is_marched_a_stripe_per_frame() {
    let (recorder, device, queue) = open();
    let (mut renderer, luts) = with_marched_atmosphere(device.as_ref(), queue, Atmosphere::NOON);
    let aerials = renderer.primary.sky_pass.aerials().to_vec();

    let before_view = SkyView::build(&Atmosphere::NOON.parameters());
    let after_view = SkyView::build(&MOVED_SUN.parameters());
    let before = before_view.rows();
    let after = after_view.rows();
    let (air_before, air_after) = (before_view.aerial().rows(), after_view.aerial().rows());
    assert_ne!(
        before, after,
        "the two suns march to the same LUT, so nothing below distinguishes them"
    );
    assert_ne!(
        air_before, air_after,
        "the two suns march to the same air, so nothing below distinguishes them"
    );
    assert!(
        renderer.sky_view_build.is_none(),
        "the first march is synchronous, so no build is left in flight"
    );
    assert_eq!(
        presented_lut(&recorder, &luts),
        before,
        "the frame after `set_atmosphere` did not upload that sun's LUT"
    );
    assert_eq!(
        presented_lut(&recorder, &aerials),
        air_before,
        "the frame after `set_atmosphere` did not upload that sun's air"
    );

    renderer.set_atmosphere(Some(MOVED_SUN));
    for step in 1..MARCH_FRAMES {
        atmosphere_frame(&mut renderer, device.as_ref());
        assert_eq!(
            renderer
                .sky_view_build
                .as_ref()
                .map(SkyViewBuild::rows_done),
            Some(step * SKY_VIEW_BUILD_ROWS),
            "frame {step} of the march is not a stripe further along than frame {} was",
            step - 1
        );
        assert_eq!(
            presented_lut(&recorder, &luts),
            before,
            "frame {step} of the march uploaded something other than the sky it is still \
             drawing"
        );
        assert_eq!(
            presented_lut(&recorder, &aerials),
            air_before,
            "frame {step} of the march uploaded air other than the sky it is still drawing's"
        );
    }

    atmosphere_frame(&mut renderer, device.as_ref());
    assert!(
        renderer.sky_view_build.is_none(),
        "the march did not finish in the frames its own stripe says it takes"
    );
    assert_eq!(
        presented_lut(&recorder, &luts),
        after,
        "the frame that finished the march did not upload the new sun's LUT"
    );
    assert_eq!(
        presented_lut(&recorder, &aerials),
        air_after,
        "the frame that finished the march did not upload the new sun's air"
    );
}

/// An atmosphere adds the composite for its air whether or not the fog
/// effect is on, and the block tells the composite which halves to read.
///
/// **The seam between the two volumes, on the renderer's side.** Three
/// frames of one renderer: no atmosphere and the default stack, which has
/// no fog effect in it — no composite at all, the frame drawn before the
/// air existed; an atmosphere and the same stack — the composite and
/// nothing of the column, and a block saying so; and an atmosphere with
/// the fog effect forced on — all three passes, and a block saying both.
/// The counters are held to the frame on the second: the composite is a
/// full-screen triangle, and a frame that drew it and did not count it
/// makes the debug panel's row disagree with the frame by one.
#[test]
fn an_atmosphere_composites_its_air_with_or_without_the_fog_effect() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let blocks: Vec<BufferHandle> = (0..FRAMES_IN_FLIGHT)
        .map(|frame| renderer.primary.volumetric.buffers(frame).params)
        .collect();
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();
    let block = |recorder: &Recorder| {
        let bytes: [u8; crcbl_shaders::volumetric::PARAMS_BYTES] = presented_lut(recorder, &blocks)
            .try_into()
            .expect("the block is its own size");
        crcbl_shaders::volumetric::VolumetricParams::from_bytes(&bytes)
    };
    let column = ["volumetric-scatter", "volumetric-integrate"];

    let bare = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    let before = renderer.counters();
    assert!(
        !bare.iter().any(|pass| pass.starts_with("volumetric")),
        "a frame with neither fog nor an atmosphere records {bare:?}"
    );
    let off = block(&recorder);
    assert_eq!(
        off.aerial_params,
        [0.0, 0.0, 0.0, crcbl_shaders::sky::ATMOSPHERE_OFF],
        "a frame with no atmosphere writes something into the aerial row"
    );

    renderer.set_atmosphere(Some(Atmosphere::NOON));
    let air = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert!(
        air.iter().any(|pass| pass == "volumetric-composite")
            && !air.iter().any(|pass| column.contains(&pass.as_str())),
        "an atmosphere with the fog effect off records {air:?}, where it should composite its \
         air and run nothing of the column"
    );
    let after = renderer.counters();
    assert_eq!(
        after.draws - before.draws,
        (SkyPass::PASSES + u64::from(Volumetric::COMPOSITE_PASSES)) * FULLSCREEN_DRAWS,
        "the atmosphere's two full-screen passes — the sky and the air — are not both counted"
    );
    let aerial_only = block(&recorder);
    let sun = Atmosphere::NOON.parameters().sun_direction;
    assert_eq!(
        aerial_only.aerial_params,
        [sun[0], sun[1], sun[2], crcbl_shaders::sky::ATMOSPHERE_ON],
        "the aerial row does not carry the atmosphere's sun and its switch"
    );
    assert_eq!(
        aerial_only.fog_params[3],
        crcbl_shaders::volumetric::LOCAL_COLUMN_OFF,
        "the block tells the composite to read a column no pass filled"
    );

    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none().force(RenderEffects::VOLUMETRIC_FOG, Some(true)),
        ..EffectRequest::default()
    });
    let both = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert!(
        column
            .iter()
            .chain(&["volumetric-composite"])
            .all(|name| both.iter().any(|pass| pass == name)),
        "an atmosphere with the fog effect on records {both:?}"
    );
    assert_eq!(
        block(&recorder).fog_params[3],
        crcbl_shaders::volumetric::LOCAL_COLUMN_ON,
        "the block tells the composite to skip a column the frame filled"
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// A sun that moves while a march is in flight restarts it from row zero.
///
/// **The decision `refresh_sky_view` writes down**, and the reason a sun
/// that moves every frame shows a frozen sky rather than a stuttering one:
/// finishing a march for a sun that has already moved would swap in a LUT
/// that is wrong on arrival. What is observable is the progress counter —
/// a build that kept its rows would be two stripes along here rather than
/// one — and the sun the build in flight names.
#[test]
fn a_sun_that_moves_mid_march_restarts_it() {
    let (recorder, device, queue) = open();
    let (mut renderer, luts) = with_marched_atmosphere(device.as_ref(), queue, Atmosphere::NOON);
    let before = SkyView::build(&Atmosphere::NOON.parameters()).rows();

    renderer.set_atmosphere(Some(MOVED_SUN));
    atmosphere_frame(&mut renderer, device.as_ref());
    atmosphere_frame(&mut renderer, device.as_ref());
    assert_eq!(
        renderer
            .sky_view_build
            .as_ref()
            .map(SkyViewBuild::rows_done),
        Some(2 * SKY_VIEW_BUILD_ROWS),
        "two frames of marching did not leave two stripes marched"
    );

    renderer.set_atmosphere(Some(MOVED_AGAIN));
    atmosphere_frame(&mut renderer, device.as_ref());
    assert_eq!(
        renderer
            .sky_view_build
            .as_ref()
            .map(SkyViewBuild::rows_done),
        Some(SKY_VIEW_BUILD_ROWS),
        "the march kept the rows it had marched for a sun that has since moved"
    );
    assert_eq!(
        renderer
            .sky_view_build
            .as_ref()
            .map(SkyViewBuild::atmosphere),
        Some(MOVED_AGAIN.parameters()),
        "the build in flight is marching a sun the caller has moved away from"
    );
    assert_eq!(
        presented_lut(&recorder, &luts),
        before,
        "a restart uploaded something other than the last LUT that finished"
    );
}

/// A frame whose sun has not moved marches nothing and re-takes neither
/// projection.
///
/// **What `PresentedSky` is for.** `gradient_fit` and `irradiance` used to
/// be taken from the LUT in every `begin_frame`, which is host work a still
/// sun has no reason to pay. Both are now taken once, where the march
/// finishes — so a sentinel written over the cached gradient survives a
/// frame if and only if that frame took neither the march nor the
/// projection again, and the same sentinel's bytes turn up in what the
/// frame wrote, which is what says the cache is the thing being read.
#[test]
fn a_still_sun_marches_nothing_and_reprojects_nothing() {
    let (recorder, device, queue) = open();
    let (mut renderer, _luts) = with_marched_atmosphere(device.as_ref(), queue, Atmosphere::NOON);

    let sentinel = crcbl_shaders::sky::SkyGradient {
        zenith: [0.125, 0.25, 0.375],
        horizon: [0.5, 0.625, 0.75],
        ground: [0.875, 1.125, 1.375],
    };
    let presented = renderer
        .sky_view
        .as_mut()
        .expect("the first frame marched a LUT");
    assert_ne!(
        presented.gradient, sentinel,
        "the sentinel is what the real projection already returns, so it proves nothing"
    );
    presented.gradient = sentinel;

    let before = recorder.events().len();
    atmosphere_frame(&mut renderer, device.as_ref());
    assert_eq!(
        renderer
            .sky_view
            .as_ref()
            .map(|presented| presented.gradient),
        Some(sentinel),
        "a frame under a sun that has not moved re-took the projections"
    );
    assert!(
        renderer.sky_view_build.is_none(),
        "a frame under a sun that has not moved started a march"
    );

    let wanted: Vec<u8> = sentinel
        .rows()
        .iter()
        .flatten()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let used = recorder
        .events()
        .into_iter()
        .skip(before)
        .filter_map(|event| match event {
            crcbl_hal::null::Event::BufferWritten { buffer, .. } => recorder.buffer_bytes(buffer),
            _ => None,
        })
        .any(|bytes| {
            bytes
                .windows(wanted.len())
                .any(|window| window == wanted.as_slice())
        });
    assert!(
        used,
        "the cached gradient reached no block this frame wrote, so the frame is not reading \
         the cache at all"
    );
}

/// **The frame block's ambient rows carry the marched LUT's own L1
/// projection**, and not the three-band fit's.
///
/// `begin_frame` writes [`PresentedSky::irradiance`] into
/// [`FrameUniforms::sky_sh_r`] and the two rows beside it, and until this
/// test nothing read them back. The only reader of those rows is arithmetic
/// in `mesh.slang`'s fragment stage, and no frame in the tree draws a
/// surface under an atmosphere — `crcbl`'s
/// `an_atmosphere_frame_is_the_host_lut` puts no geometry in its scene at
/// all — so `PresentedSky::new` handed `view.gradient_fit().irradiance()`
/// instead, the three-band fit's projection rather than the LUT's, was a
/// swap that passed every suite in the tree on 2026-09-06.
///
/// **Both halves are needed and the second is the sabotage's.** The rows
/// equalling the LUT's projection is the wiring; the rows *differing* from
/// the fit's is what makes the equality a claim about which projection
/// arrived rather than about two numbers that happen to agree. The
/// `assert_ne` above them is the anti-vacuity: a sun for which the two
/// projections coincide would make this test pass under the swap.
///
/// [`FrameUniforms::sky_sh_r`]: crcbl_shaders::mesh::FrameUniforms::sky_sh_r
#[test]
fn an_atmosphere_writes_the_luts_own_ambient_term() {
    /// The three rows, as the little-endian bytes `FrameUniforms::to_bytes`
    /// puts in the block.
    fn rows(probe: &crcbl_shaders::probe::GpuProbe) -> Vec<u8> {
        [probe.sh_r, probe.sh_g, probe.sh_b]
            .iter()
            .flatten()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    }

    let (recorder, device, queue) = open();
    let (renderer, _luts) = with_marched_atmosphere(device.as_ref(), queue, MOVED_SUN);

    let view = SkyView::build(&MOVED_SUN.parameters());
    let marched = rows(&view.irradiance());
    let fitted = rows(&view.gradient_fit().irradiance());
    assert_ne!(
        marched, fitted,
        "this sun's LUT and its three-band fit project to the same rows, so a block \
         carrying either would satisfy the check below and the swap it exists for would \
         pass"
    );

    let block = recorder
        .buffer_bytes(renderer.primary.uniforms[renderer.frame])
        .expect("a frame with an atmosphere writes its uniform block");
    let at = mesh::SKY_SH_R_OFFSET;
    assert_eq!(
        &block[at..at + marched.len()],
        marched.as_slice(),
        "the frame block's sky rows are not `SkyView::irradiance` of the LUT this frame \
         marched, so the ambient term the fragment stage evaluates comes from somewhere \
         else"
    );
    assert_ne!(
        &block[at..at + fitted.len()],
        fitted.as_slice(),
        "the frame block's sky rows are the gradient fit's projection — the LUT was \
         marched and then thrown away for the three-band approximation of it"
    );

    renderer.destroy(device.as_ref());
}
