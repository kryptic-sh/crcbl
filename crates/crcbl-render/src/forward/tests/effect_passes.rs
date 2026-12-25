//! Effect toggles, occlusion, reflections, contact shadows, grid, and debug draw.

use super::*;

/// **A toggle reaches the recorded frame, and takes exactly its own passes
/// with it.**
///
/// The observable is the compiled pass list, because the thing that could
/// otherwise be true is that the switch is stored and read by nothing: a
/// renderer holding `SHADOWS` clear and recording every shadow cull anyway
/// draws a frame that looks right, reports the right effect set, and has not
/// switched anything off.
///
/// So each arm compares the whole list rather than its length. Two passes
/// fewer is satisfied by removing the wrong two, and it is satisfied by a
/// frame that lost its tonemap.
///
/// The shadow arm is the one that cannot be written by name — a cascade's
/// cull passes are labelled exactly as the camera's are — so it is written as
/// its two halves instead: the count moves by a cull's worth per cascade and
/// per filled light slot, and everything from the `shadow` pass onwards is
/// unchanged. The `shadow` pass itself **stays**, because it is what writes
/// the clear that reads as "fully lit".
#[test]
fn each_effect_toggle_removes_exactly_the_passes_it_owns() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    place_cube(&mut renderer, Mat4::IDENTITY);
    // One shadowed light beside the cascades, so the shadow arm below covers
    // a light slot's cull as well as a cascade's.
    renderer.set_lights(&[shadowable_spot(-1.0)]);
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    // [`OUTSIDE_THE_DEFAULT`] forced on and then `off` forced off, on
    // [`frame_switching_off`]'s terms exactly: the default camera stack
    // leaves both of them out — see [`RenderEffects::DEFAULT_STACK`] — so a
    // control built on the default alone would have nothing for their arms
    // to remove. `force` clears the other side, so an arm whose `off` is one
    // of them still resolves to off.
    //
    // [`frame_switching_off`]: fn@frame_switching_off
    let without = |renderer: &mut ForwardRenderer, off: RenderEffects| {
        renderer.set_effect_request(EffectRequest {
            programmatic: EffectOverride::none()
                .force(OUTSIDE_THE_DEFAULT, Some(true))
                .force(off, Some(false)),
            ..EffectRequest::default()
        });
        passes_in_a_frame(device, queue, renderer, imported, &pool, TEST_EXTENT)
    };

    let all_on = without(&mut renderer, RenderEffects::empty());
    assert_eq!(
        renderer.effects(),
        RenderEffects::all(),
        "the control frame has to be the every-effect one"
    );
    assert_eq!(
        renderer
            .shadow
            .shadow_lights
            .slots()
            .iter()
            .flatten()
            .count(),
        1,
        "the spot must actually hold a slot, or the shadow arm below is only about cascades"
    );

    // **None of the three leaves anything behind it**, and for the same
    // reason: nothing reads what it would have written. The occlusion pair's
    // reader binds the 1×1 white placeholder instead — `mesh.slang` clamps
    // its `Load` into it — and the reflection pair's and the chain's readers
    // both tonemap whatever image they would have read anyway.
    //
    // The chain's labels are written out rather than built from
    // `crate::bloom`'s arithmetic, because a table generated from the code
    // under test cannot fail: it is `TEST_EXTENT`'s two levels — two
    // downsamples, the one upsample between them, and the composite — and if
    // that extent moves this is the assertion that says so.
    for (off, gone) in [
        (
            RenderEffects::AMBIENT_OCCLUSION,
            ["ssao", "ssao-blur", "ssao-upsample"].as_slice(),
        ),
        (
            RenderEffects::CONTACT_SHADOWS,
            // One pass and no blur — `crate::contact_shadows`'s header says
            // why the occlusion pair's second pass has no counterpart here.
            ["contact-shadows"].as_slice(),
        ),
        (
            RenderEffects::REFLECTIONS,
            // **The pyramid goes with the march**, which is the whole of
            // what makes it an optimisation rather than a resource: it is
            // recorded on the frames that reflect and on no others. Two
            // levels at `TEST_EXTENT`, written out on the chain's terms
            // above.
            ["hiz-1", "hiz-2", "ssr", "ssr-blur"].as_slice(),
        ),
        (
            RenderEffects::BLOOM,
            [
                "bloom-down-1",
                "bloom-down-2",
                "bloom-up-1",
                "bloom-composite",
            ]
            .as_slice(),
        ),
        (
            RenderEffects::AUTO_EXPOSURE,
            // All three go together and the tonemap stays: the pass reads
            // the measurement only when the block says to, and the block
            // says so on exactly the frames these three ran on.
            ["exposure-clear", "exposure-histogram", "exposure-reduce"].as_slice(),
        ),
    ] {
        let labels = without(&mut renderer, off);
        assert_eq!(
            renderer.effects(),
            RenderEffects::all().difference(off),
            "{off:?}: the frame must have resolved to the set the request asked for"
        );
        // **The control frame has to contain what this arm removes**, and
        // that is not a restatement of the comparison below: the comparison
        // builds `expected` by filtering `gone` out of `all_on`, so an arm
        // naming a pass the control never recorded filters nothing, matches,
        // and passes whether the effect draws anything or not. Removing the
        // resolve pass entirely left this loop green until this assertion
        // existed.
        for label in gone {
            assert!(
                all_on.iter().any(|recorded| recorded == label),
                "{off:?}: the every-effect frame does not record `{label}`, so removing it \
                 below proves nothing: {all_on:#?}"
            );
        }
        let expected: Vec<String> = all_on
            .iter()
            .filter(|label| !gone.contains(&label.as_str()))
            .cloned()
            .collect();
        assert_eq!(
            labels, expected,
            "{off:?}: the frame must lose {gone:?}, gain nothing in their place, and keep \
             every other pass"
        );
    }

    // **The two antialiasing tiers share one resolve slot**, so neither is
    // a plain removal and neither belongs in the loop above: switching
    // CMAA2 off while FXAA stays on swaps three passes for one rather than
    // losing three, and the loop's "gain nothing in their place" comparison
    // is exactly what that violates. Three frames say it instead.
    let both = all_on.clone();
    let cheap = without(&mut renderer, RenderEffects::CMAA2);
    let neither = without(
        &mut renderer,
        RenderEffects::CMAA2.union(RenderEffects::ANTIALIASING),
    );
    const CMAA2_PASSES: [&str; 3] = ["cmaa2-edges", "cmaa2-shapes", "cmaa2-apply"];
    let resolve_of = |labels: &[String]| -> Vec<String> {
        labels
            .iter()
            .filter(|label| *label == "fxaa" || CMAA2_PASSES.contains(&label.as_str()))
            .cloned()
            .collect()
    };
    let without_resolve = |labels: &[String]| -> Vec<String> {
        labels
            .iter()
            .filter(|label| *label != "fxaa" && !CMAA2_PASSES.contains(&label.as_str()))
            .cloned()
            .collect()
    };
    assert_eq!(
        resolve_of(&both),
        CMAA2_PASSES.map(str::to_string).to_vec(),
        "with both bits set the higher tier takes the slot and the cheap one \
         records nothing"
    );
    assert_eq!(
        resolve_of(&cheap),
        vec!["fxaa".to_string()],
        "with only the cheap bit set the slot is FXAA's"
    );
    assert!(
        resolve_of(&neither).is_empty(),
        "with neither bit set the frame has no resolve at all: {neither:#?}"
    );
    // And nothing else moved: the tiers swap in one slot rather than
    // rebuilding the frame around themselves.
    assert_eq!(without_resolve(&both), without_resolve(&cheap));
    assert_eq!(without_resolve(&both), without_resolve(&neither));
    // The slot is where the ordering argument puts it — directly after the
    // last pass that writes the display image, which at this extent is the
    // tonemap.
    for labels in [&both, &cheap] {
        let at = labels
            .iter()
            .position(|label| label == "tonemap")
            .expect("a frame has to reach the swapchain");
        assert_eq!(
            &labels[at + 1..=at + resolve_of(labels).len()],
            resolve_of(labels).as_slice(),
            "the resolve must follow the tonemap: {labels:#?}"
        );
    }

    let no_shadows = without(&mut renderer, RenderEffects::SHADOWS);
    assert_eq!(
        renderer.effects(),
        RenderEffects::all().difference(RenderEffects::SHADOWS),
    );
    assert_eq!(
        all_on.len() - no_shadows.len(),
        DrawGen::MAX_PASSES as usize * (shadow::CASCADES + 1),
        "shadows off must drop a cull's passes per cascade and per filled slot"
    );
    let from_the_atlas = |labels: &[String]| {
        let at = labels
            .iter()
            .position(|label| label == "shadow")
            .expect("the atlas pass is recorded whether or not anything draws into it");
        labels[at..].to_vec()
    };
    assert_eq!(
        from_the_atlas(&no_shadows),
        from_the_atlas(&all_on),
        "only the culls go: the atlas pass and everything after it are unchanged"
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The contact march is a pass a frame records only when it was asked
/// for, and the mask it writes is what the forward pass then reads.**
///
/// Two observables, because either alone is satisfied by a mistake the other
/// one catches:
///
/// * **The compiled pass list.** `contact-shadows` appears between the
///   prepass whose depth it marches and the forward pass that binds it, and
///   appears at all only on the frame that asked. The toggle test above
///   already says a frame loses this pass and nothing else; what is added
///   here is *where* it sits, which is the half a set comparison cannot see
///   — a march recorded after the pass that reads it compiles and draws a
///   mask nothing ever looks at.
/// * **The forward pass's own barriers.** On the frame that marched, one
///   more image is transitioned into [`ResourceState::ShaderRead`] before
///   the forward pass opens than on the frame that did not — which is the
///   mask leaving the colour attachment it was written as. That is what says
///   the pass's output reaches the shading, rather than being written into a
///   transient and dropped while the shader goes on reading the 1×1
///   placeholder. The placeholder is imported in `ShaderRead` already and
///   needs no transition, so it contributes nothing to this count and the
///   difference is exactly the mask.
///
/// [`RenderEffects::CONTACT_SHADOWS`] is out of the default camera stack
/// while its re-bless is pending — see that constant — so the `on` frame has
/// to force it and the `off` frame is what a view saying nothing draws.
#[test]
fn the_contact_march_is_recorded_only_when_asked_and_its_mask_reaches_the_forward_pass() {
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    let frame = |renderer: &mut ForwardRenderer, on: bool| -> (Vec<String>, usize) {
        renderer.set_effect_request(EffectRequest {
            programmatic: EffectOverride::none().force(RenderEffects::CONTACT_SHADOWS, Some(on)),
            ..EffectRequest::default()
        });
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                TEST_EXTENT,
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, TEST_EXTENT);
        let compiled = graph.compile(&pool).expect("a legal frame");
        let labels: Vec<String> = compiled
            .passes()
            .iter()
            .map(|pass| pass.label().to_string())
            .collect();
        let readable = compiled
            .passes()
            .iter()
            .find(|pass| pass.label() == "forward")
            .expect("every frame draws its geometry")
            .barriers()
            .images
            .iter()
            .filter(|barrier| barrier.to == ResourceState::ShaderRead)
            .count();
        (labels, readable)
    };

    let (marched, marched_reads) = frame(&mut renderer, true);
    assert!(
        renderer.effects().contains(RenderEffects::CONTACT_SHADOWS),
        "the forced frame has to have resolved with the bit set"
    );
    let (bare, bare_reads) = frame(&mut renderer, false);
    assert!(
        !renderer.effects().contains(RenderEffects::CONTACT_SHADOWS),
        "and the control frame without it"
    );

    assert!(
        !bare.iter().any(|label| label == "contact-shadows"),
        "a frame that did not ask must record no march at all: {bare:#?}"
    );
    let at = |labels: &[String], wanted: &str| {
        labels
            .iter()
            .position(|label| label == wanted)
            .unwrap_or_else(|| panic!("no `{wanted}` pass in {labels:#?}"))
    };
    let march = at(&marched, "contact-shadows");
    assert!(
        march > at(&marched, "depth-prepass"),
        "the march reads the prepass's depth, so it cannot precede it: {marched:#?}"
    );
    assert!(
        march < at(&marched, "forward"),
        "and the forward pass binds what it wrote, so it cannot follow it: {marched:#?}"
    );

    assert_eq!(
        marched_reads,
        bare_reads + 1,
        "the forward pass has to take one more image into `ShaderRead` on the frame that \
         marched — the mask. Equal counts mean the pass wrote a transient the shading \
         never reads."
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The ground grid is off until a caller asks, and then it is the last
/// pass of the frame — after the tonemap.**
///
/// Three claims and each is a separate way to get this wrong. Off by default
/// is what keeps every sample and every golden image where they were. *After
/// the tonemap* is the placement decision: added a line earlier it would
/// draw into the HDR scene colour and be tonemapped like geometry, which
/// compiles, draws a grid, and gives it a colour that moves with the
/// exposure. And switching it off again has to remove the pass, not merely
/// stop reporting it.
///
/// The whole list is compared rather than its length, for the reason the
/// effect-toggle test gives: one more pass is satisfied by gaining the wrong
/// one.
#[test]
fn the_ground_grid_is_opt_in_and_lands_after_the_tonemap() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    let off = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert!(
        renderer.ground_grid().is_none(),
        "a renderer nobody asked has no grid"
    );
    assert!(
        !off.contains(&"grid".to_string()),
        "the grid must not be in a frame nobody asked for it in: {off:#?}"
    );

    renderer
        .set_ground_grid(device, Some(GridStyle::default()))
        .expect("the null backend builds every pipeline");
    assert_eq!(renderer.ground_grid(), Some(&GridStyle::default()));
    let on = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);

    let mut expected = off.clone();
    // The statistics copy is added after every render pass and stays last —
    // see `add_passes`. So the grid goes in front of it, which is directly
    // after the tonemap.
    let tonemap = expected
        .iter()
        .position(|label| label == "tonemap")
        .expect("a frame has to reach the swapchain");
    expected.insert(tonemap + 1, "grid".to_string());
    assert_eq!(
        on, expected,
        "the grid must be the one pass gained, and it must sit after the tonemap"
    );

    renderer
        .set_ground_grid(device, None)
        .expect("switching off builds nothing");
    assert!(renderer.ground_grid().is_none());
    assert_eq!(
        passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT),
        off,
        "switching the grid off has to remove its pass, not just stop reporting it"
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **A second occlusion blur is a pass the frame records, an image it takes
/// out of the pool, and a triangle its counter reports** — or it is a switch
/// that does nothing.
///
/// `crcbl`'s `forward_e2e::occlusion` measures what the second blur is worth
/// by driving the pipelines itself, so nothing there would notice that a
/// real frame never records it. The three things below are what a frame has
/// to do differently, and each of them fails silently on its own: a missing
/// pass draws a slightly rougher picture, a missing image is a bind of the
/// wrong one, and a counter short by one is a number nobody reads until it
/// is quoted.
///
/// **This test owns `r_ssao_blur_passes` for its duration**, through
/// [`ssao_blur_switch`] and for [`debug_draw_switch`]'s reason.
/// The id [`Ssao::add_passes`] hands back is the reconstruction's target,
/// whichever blur ran into it.
///
/// **The one thing about that chain no other check can see.** The pass list
/// is identical either way, the graph accepts a written-and-never-read
/// transient without complaint, and every golden is at one blur where the
/// two blur answers coincide — so a frame bound to the wrong image draws
/// something nobody would question, which is exactly what the function's
/// own doc warns about. Verified 2026-08-31 by returning `blurred` from the
/// two-blur arm: `crcbl-render`'s unit tests, the forward and mesh e2e
/// suites and lantern's golden all stayed green.
///
/// **Since the halving it is a second silent failure and a louder one.**
/// Every working image is [`crate::ssao::half_extent`] of the frame, so a
/// returned working id is not merely a rougher channel — it is an image a
/// quarter of the size bound where `mesh.slang` reads at `SV_Position`,
/// which its clamp turns into occlusion smeared over the top-left quarter of
/// the frame rather than into an error.
#[test]
fn the_occlusion_id_handed_back_is_the_reconstruction_target() {
    let (_recorder, device, queue) = open();
    let device = device.as_ref();
    let mut ssao = Ssao::new(device, 1, ForwardRenderer::build_fullscreen).expect("built");
    let gathered = crate::ssao::half_extent(TEST_EXTENT);

    let one = {
        let mut graph = crate::RenderGraph::new(queue);
        let depth = graph.create_image("scene-depth", crate::targets::scene_depth(TEST_EXTENT));
        let raw = graph.create_image("ssao", crate::targets::ambient_occlusion(gathered));
        let blurred =
            graph.create_image("ssao-blurred", crate::targets::ambient_occlusion(gathered));
        let upsampled = graph.create_image(
            "ssao-upsampled",
            crate::targets::ambient_occlusion(TEST_EXTENT),
        );
        let got = ssao.add_passes(
            &mut graph,
            0,
            TEST_EXTENT,
            depth,
            crate::ssao::OcclusionImages {
                raw,
                blurred,
                again: None,
                upsampled,
            },
        );
        (got == upsampled, got == blurred || got == raw)
    };
    assert!(one.0, "one blur finishes in the reconstruction's image");
    assert!(
        !one.1,
        "and never in one of the half-extent images the chain worked in"
    );

    let two = {
        let mut graph = crate::RenderGraph::new(queue);
        let depth = graph.create_image("scene-depth", crate::targets::scene_depth(TEST_EXTENT));
        let raw = graph.create_image("ssao", crate::targets::ambient_occlusion(gathered));
        let blurred =
            graph.create_image("ssao-blurred", crate::targets::ambient_occlusion(gathered));
        let again = graph.create_image(
            "ssao-blurred-2",
            crate::targets::ambient_occlusion(gathered),
        );
        let upsampled = graph.create_image(
            "ssao-upsampled",
            crate::targets::ambient_occlusion(TEST_EXTENT),
        );
        let got = ssao.add_passes(
            &mut graph,
            0,
            TEST_EXTENT,
            depth,
            crate::ssao::OcclusionImages {
                raw,
                blurred,
                again: Some(again),
                upsampled,
            },
        );
        (got == upsampled, got == again || got == blurred)
    };
    assert!(
        two.0,
        "two blurs finish in the reconstruction's image as well, which is the id the forward \
         pass binds"
    );
    assert!(
        !two.1,
        "and not in a blur's own image -- a frame bound to one of those is a frame nobody \
         would question"
    );
}

/// **The gather runs at half the frame and the reconstruction runs at all
/// of it** — or the halving is a description nobody rendered into.
///
/// The pass list cannot see this: three passes with the right labels in the
/// right order is exactly what a chain that halved nothing would record. The
/// **render area** is where the halving is observable, and the graph derives
/// it from each pass's colour attachment — so this is the check that the
/// transients [`ForwardRenderer::add_passes`] created are the ones
/// [`crate::ssao::half_extent`] sized, and that the reconstruction was given
/// the frame-sized one.
///
/// Neither mistake is an error anywhere else. Working images at the frame's
/// extent are four times the march and a reconstruction reading the corner
/// of its input; a frame-sized image handed to the march and a half-sized
/// one to the forward pass is occlusion smeared over a quarter of the
/// picture by `mesh.slang`'s clamp. Both are pictures.
///
/// **This test owns `r_ssao_blur_passes` for its duration**, through
/// [`ssao_blur_switch`] and for that function's second reason: it looks the
/// occlusion chain's passes up by name, and a second blur arriving from
/// another thread's switch is a pass this frame did not ask for.
#[test]
fn the_occlusion_chain_gathers_at_half_the_frame_and_reconstructs_at_all_of_it() {
    let _switch = ssao_blur_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();
    renderer
        .begin_frame(
            device,
            &Camera::default(),
            &DirectionalLight::default(),
            TEST_EXTENT,
        )
        .expect("write");
    let mut graph = crate::RenderGraph::new(queue);
    let target = graph.import_image("target", imported);
    renderer.add_passes(&mut graph, &pool, target, TEST_EXTENT);
    let compiled = graph.compile(&pool).expect("a legal frame");
    let area_of = |label: &str| {
        let pass = compiled
            .passes()
            .iter()
            .find(|pass| pass.label() == label)
            .unwrap_or_else(|| panic!("the frame records no `{label}` pass at all"));
        let area = pass.render_area();
        (area.width, area.height)
    };

    let gathered = crate::ssao::half_extent(TEST_EXTENT);
    assert_ne!(
        gathered, TEST_EXTENT,
        "the fixture extent has to halve to something else, or every assertion below holds \
         of a chain that halved nothing"
    );
    assert_eq!(
        area_of("ssao"),
        gathered,
        "the march has to run over the gather extent"
    );
    assert_eq!(
        area_of("ssao-blur"),
        gathered,
        "and so does the blur over what the march wrote"
    );
    assert_eq!(
        area_of("ssao-upsample"),
        TEST_EXTENT,
        "the reconstruction writes the channel `mesh.slang` reads at `SV_Position`, so it \
         runs at the frame's own extent"
    );

    drop(compiled);
    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// [`ssr_resolution_switch`]'s lock.
static SSR_RESOLUTION_SWITCH: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Takes `r_ssr_resolution` for this thread and puts full resolution back
/// when the guard drops, on [`ssao_blur_switch`]'s terms.
fn ssr_resolution_switch() -> std::sync::MutexGuard<'static, ()> {
    SSR_RESOLUTION_SWITCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// **The reflection march runs at its share of the frame and the composite
/// at all of it**, at every share a quality tier writes.
///
/// On the occlusion chain's terms just above: the pass list is the same at
/// every share, so the **render area** is where the scale is observable. A
/// march image left at the frame's extent would be a march that saved
/// nothing, and a composite at the march's extent would tonemap a truncated
/// frame.
#[test]
fn the_reflection_march_runs_at_its_share_and_composites_at_the_frame() {
    let _switch = ssr_resolution_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();
    for share in [1.0, 0.75, 0.5, 0.25] {
        crate::ssr::r_ssr_resolution
            .set(&crcbl_console::Value::Float(share))
            .expect("every tier's share is in the variable's range");
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                TEST_EXTENT,
            )
            .expect("write");
        let mut graph = crate::RenderGraph::new(queue);
        let target = graph.import_image("target", imported);
        renderer.add_passes(&mut graph, &pool, target, TEST_EXTENT);
        let compiled = graph.compile(&pool).expect("a legal frame");
        let area_of = |label: &str| {
            let pass = compiled
                .passes()
                .iter()
                .find(|pass| pass.label() == label)
                .unwrap_or_else(|| panic!("the frame records no `{label}` pass at all"));
            let area = pass.render_area();
            (area.width, area.height)
        };
        let marched = crate::ssr::march_extent(TEST_EXTENT, share);
        assert_eq!(
            area_of("ssr"),
            marched,
            "at {share} the march has to run over its own share of the frame"
        );
        assert_eq!(
            area_of("ssr-blur"),
            TEST_EXTENT,
            "at {share} the composite replaces the scene colour, so it runs at the frame's \
             own extent"
        );
        drop(compiled);
    }
    crate::ssr::r_ssr_resolution
        .set(&crcbl_console::Value::Float(1.0))
        .expect("full resolution is in range");

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The comparison seam records a second march, scissored to the columns
/// the first one was kept off.**
///
/// `crate::split`'s geometry, read off the encoder rather than off the code
/// that drove it: two passes, and two `SetScissor` rectangles that tile the
/// gather extent between them.
///
/// **What this cannot see is which block each march bound.** The reference
/// backend records a bind group as a handle and a layout, not as the
/// resources behind it, so pointing both marches at one buffer leaves this
/// test green — measured, by doing exactly that. The group inequality below
/// is kept because it is free and would catch the two marches sharing a
/// cache, which is a different fault; what covers the blocks is
/// `crate::ssao`'s `the_seams_other_side_is_what_the_chain_ships`, and what
/// is not covered at all is the wiring between them.
/// `docs/backlog/rendering-ao-test-gaps.md` carries that gap.
///
/// **The control is the same frame without a seam**, and it is what makes
/// the assertions mean anything: a chain that scissored unconditionally
/// would satisfy every claim below and change every golden in the workspace,
/// so the frame nobody asked to compare has to record one march and set no
/// rectangle at all.
///
/// Holds [`ssao_split_switch`] for [`ssao_blur_switch`]'s reason: the seam
/// is process-wide state and a frame that picked one up from another
/// thread's test is a frame with a pass this one did not ask for.
#[test]
fn the_comparison_seam_marches_twice_over_columns_that_tile_the_gather() {
    use crcbl_hal::null::Command;

    let _blurs = ssao_blur_switch();
    let split = ssao_split_switch();
    // Third, after the two above: the only other test that takes this one
    // takes it alone, so this is the whole order and there is no cycle in
    // it. Moved below, because two blocks holding the same scalars are
    // equal whatever the seam did.
    let slices = ssao_slice_switch();
    // The count the seam's far side reads, and one that is not it. Read off
    // the variable rather than written down: which end of the range ships
    // has changed once already, and a test naming the wrong end would be
    // comparing the shipped configuration against itself.
    let ships = match crate::ssao::r_ssao_slices.default() {
        crcbl_console::Value::Int(count) => *count,
        other => panic!("`r_ssao_slices` defaults to {other:?}, which is not a count"),
    };
    let moved = if ships == i64::from(ssao::SLICE_COUNT_MAX) {
        i64::from(ssao::SLICE_COUNT_DEFAULT)
    } else {
        i64::from(ssao::SLICE_COUNT_MAX)
    };
    assert_ne!(
        ships, moved,
        "the two slice counts this compares are one count, so the blocks below would differ \
         by nothing whatever the seam did"
    );
    slices.set(ships);

    let gathered = crate::ssao::half_extent(TEST_EXTENT);
    // One entry per march the frame recorded: the last rectangle that pass
    // left the scissor at, and the group it bound.
    //
    // **The last and not the only one.** The graph opens every pass with a
    // scissor over the whole render area, so a march that sets none of its
    // own still records one — which is why "did it scissor at all" is not
    // the question and "what did it end up cropped to" is.
    let marches = |recorder: &Recorder, from: usize| {
        let mut inside = false;
        let mut found: Vec<(crcbl_hal::Rect2d, crcbl_hal::BindGroupHandle)> = Vec::new();
        let mut rect = None;
        let mut group = None;
        for command in &recorder.commands()[from..] {
            if let Some((_, label)) = command.opens_pass() {
                inside = matches!(label, Some("ssao" | "ssao-shipped"));
                (rect, group) = (None, None);
                continue;
            }
            if matches!(command, Command::EndRenderPass | Command::EndComputePass) {
                if let (true, Some(rect), Some(group)) = (inside, rect, group) {
                    found.push((rect, group));
                }
                inside = false;
                continue;
            }
            if !inside {
                continue;
            }
            match command {
                Command::SetScissor(at) => rect = Some(*at),
                Command::BindGroup { group: bound, .. } => group = Some(*bound),
                _ => {}
            }
        }
        found
    };

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    split.set(0.0);
    let alone = frame_seen_from(
        device,
        &mut renderer,
        queue,
        &Camera::default(),
        &DirectionalLight::default(),
    );
    let plain = marches(&recorder, 0);
    let after = recorder.commands().len();
    let (console, shipped) = renderer
        .primary
        .ssao
        .as_ref()
        .expect("the default stack builds the occlusion pair")
        .blocks(renderer.frame);
    let (uncompared_console, uncompared_shipped) = (
        recorder.buffer_bytes(console).expect("the console's block"),
        recorder.buffer_bytes(shipped).expect("the seam's block"),
    );
    alone.release(device);

    split.set(0.5);
    slices.set(moved);
    let frame = frame_seen_from(
        device,
        &mut renderer,
        queue,
        &Camera::default(),
        &DirectionalLight::default(),
    );
    let compared = marches(&recorder, after);
    let (console, shipped) = renderer
        .primary
        .ssao
        .as_ref()
        .expect("the default stack builds the occlusion pair")
        .blocks(renderer.frame);
    let (compared_console, compared_shipped) = (
        recorder.buffer_bytes(console).expect("the console's block"),
        recorder.buffer_bytes(shipped).expect("the seam's block"),
    );
    frame.finish(device, renderer);

    assert_eq!(
        plain.len(),
        1,
        "a frame comparing nothing recorded {} march(es); the seam is off, so there is one",
        plain.len()
    );
    assert_eq!(
        (
            plain[0].0.x,
            plain[0].0.y,
            plain[0].0.width,
            plain[0].0.height
        ),
        (0, 0, gathered.0, gathered.1),
        "a frame comparing nothing left its march cropped to something other than the whole \
         gather extent {gathered:?} — so the chain crops whether or not anybody asked it to, \
         and every golden in this workspace was blessed on a frame that does not"
    );

    assert_eq!(
        compared.len(),
        2,
        "a frame comparing two configurations recorded {} march(es)",
        compared.len()
    );
    let (left, right) = (compared[0].0, compared[1].0);
    assert_eq!(
        (left.x, left.y, right.y),
        (0, 0, 0),
        "both halves start at the top and the left one at the edge"
    );
    assert_eq!(
        i64::from(right.x),
        i64::from(left.width),
        "the second march starts where the first one ended, or a column is drawn twice"
    );
    assert_eq!(
        (left.width + right.width, left.height, right.height),
        (gathered.0, gathered.1, gathered.1),
        "the two rectangles have to cover the gather extent {gathered:?} exactly"
    );
    assert!(
        left.width < gathered.0 && right.width < gathered.0,
        "one half covers the whole extent, so the other draws over it and the seam is a \
         rectangle that crops nothing"
    );
    assert_ne!(
        compared[0].1, compared[1].1,
        "the two marches bound one group, so they cannot be reading two blocks"
    );

    // How far the reference backend can follow the far side. It will say
    // what bytes a buffer holds and it will not say which buffer a group
    // names, so the two together are "there are two blocks, and they differ
    // by the knob that was moved" — not "the right march read the right
    // one". Pointing both marches at one buffer still passes; see
    // `docs/backlog/rendering-ao-test-gaps.md`.
    assert_eq!(
        uncompared_console, uncompared_shipped,
        "the console sat at its defaults and the two blocks still differ, so the seam's far \
         side is not this frame with the shipped scalars — it is another frame"
    );
    assert_ne!(
        compared_console, compared_shipped,
        "one slice count was moved off the shipped one and both blocks still hold the same \
         bytes, so a comparison shows the same picture twice"
    );

    recorder.assert_valid();
}

/// **`r_ssao_technique` decides which shader the gather runs**, read off the
/// pipeline the `ssao` pass bound.
///
/// The observable the uniform block cannot give. The reference backend
/// records a bind group as a handle and a layout rather than as the
/// resources behind it, so nothing can ask which *block* a march read — but
/// a pipeline is recorded as itself, so which *technique* a march ran is a
/// question this backend answers. `Ssao::gathers` is what names the two, so
/// this is an equality against the pipeline built from each shader rather
/// than an inequality that any two handles would satisfy.
///
/// **The default arm is the load-bearing half.** A selector that read the
/// wrong variable, or a `pipeline_for` whose arms were swapped, would still
/// change the frame when the console moved; what would go with it is every
/// golden in this workspace, which is blessed on the technique that ships.
///
/// Holds [`ssao_blur_switch`] for its own reason and
/// [`ssao_technique_switch`] third, after it and [`ssao_split_switch`] —
/// see `crate::ssao::TECHNIQUE_SWITCH` on the order.
#[test]
fn the_occlusion_technique_picks_the_gathers_pipeline() {
    let _blurs = ssao_blur_switch();
    let _seam = ssao_split_switch();
    let technique = ssao_technique_switch();
    // The name to move to, taken out of the variable's own set — see
    // `other_technique_name`.
    let other = other_technique_name();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let (ships, cheap) = renderer
        .primary
        .ssao
        .as_ref()
        .expect("the default stack builds the occlusion pair")
        .gathers();
    assert_ne!(
        ships, cheap,
        "the renderer built one gather pipeline for both techniques, so nothing below can \
         tell them apart"
    );

    let shipped = frame_seen_from(
        device,
        &mut renderer,
        queue,
        &Camera::default(),
        &DirectionalLight::default(),
    );
    let by_default = gathers_bound(&recorder, 0);
    let after = recorder.commands().len();
    shipped.release(device);

    technique.set(other);
    let moved_frame = frame_seen_from(
        device,
        &mut renderer,
        queue,
        &Camera::default(),
        &DirectionalLight::default(),
    );
    let moved = gathers_bound(&recorder, after);
    moved_frame.finish(device, renderer);

    assert_eq!(
        by_default,
        vec![ships],
        "a frame nobody has touched the console on gathered through something other than \
         `ssao.slang`'s pipeline, which is what every golden in this workspace was blessed on"
    );
    assert_eq!(
        moved,
        vec![cheap],
        "`r_ssao_technique {other}` left the frame gathering through the pipeline \
         it gathered through before, so the selector reaches nothing"
    );
    recorder.assert_valid();
}

/// **The comparison seam's two marches run two techniques**, which is what
/// the seam was built for.
///
/// Alcove's second milestone is SSAO and GTAO in
/// one frame, and this is that claim as a pair of pipeline handles: with the
/// technique moved the near side runs the cheap tier and the far side the
/// one that ships, and with it at its default both marches run the same
/// shader and the seam separates nothing.
///
/// **The control is the frame at the default**, and it is what makes the
/// first half mean anything: a far side that always ran `ssao.slang` would
/// satisfy the inequality below whatever `shipped_technique` did, and a
/// chain that had simply forgotten to pass the far side a pipeline of its
/// own would too.
#[test]
fn the_comparison_seam_marches_through_two_techniques() {
    let _blurs = ssao_blur_switch();
    let seam = ssao_split_switch();
    let technique = ssao_technique_switch();
    let other = other_technique_name();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let (ships, cheap) = renderer
        .primary
        .ssao
        .as_ref()
        .expect("the default stack builds the occlusion pair")
        .gathers();

    seam.set(0.5);
    let compared = frame_seen_from(
        device,
        &mut renderer,
        queue,
        &Camera::default(),
        &DirectionalLight::default(),
    );
    let one_technique = gathers_bound(&recorder, 0);
    let after = recorder.commands().len();
    compared.release(device);

    technique.set(other);
    let frame = frame_seen_from(
        device,
        &mut renderer,
        queue,
        &Camera::default(),
        &DirectionalLight::default(),
    );
    let two_techniques = gathers_bound(&recorder, after);
    frame.finish(device, renderer);

    assert_eq!(
        one_technique,
        vec![ships, ships],
        "a seam with the technique at its default has to march the shipped gather twice — \
         both sides read `shipped`'s configuration, and the picture is one technique either \
         side of a line"
    );
    assert_eq!(
        two_techniques,
        vec![cheap, ships],
        "with `r_ssao_technique {other}` the near side has to run the cheap tier \
         and the far side what ships; the far side follows the variable's *default*, exactly \
         as the four scalars do"
    );
    recorder.assert_valid();
}

/// **The frame block carries the console's shadow filter on the near side
/// of the seam, the shipped one on the far side, and the column
/// [`crate::split::halves`] counted.**
///
/// [`the_comparison_seam_marches_through_two_techniques`]'s claim for the
/// other seam, and it has to be a claim about *bytes* rather than about
/// pass handles: the occlusion chain compares two pipelines and this
/// compares two arms of one, so there is nothing in the pass list to look
/// at. What a person sees is decided entirely by the row this asserts.
///
/// **The frame at the default is the control**, and it is what makes the
/// rest mean anything: a block that always wrote the shipped filter into
/// both lanes would satisfy the third case's far side whatever
/// `shipped_filter` did, and one that copied the near lane into the far one
/// would satisfy the first two.
///
/// The column is compared against `halves`' own answer rather than against
/// a number written here, which is the seam module's whole point: a test
/// that multiplied the fraction by the width itself would be a second
/// opinion about the rounding, and the floor is exactly what that module's
/// `the_seam_takes_the_floor_of_the_column_it_asks_for` exists to pin.
///
/// [`the_comparison_seam_marches_through_two_techniques`]: fn@the_comparison_seam_marches_through_two_techniques
#[test]
fn the_frame_block_carries_a_shadow_filter_for_each_side_of_the_seam() {
    let switch = shadow_filter_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    // The seam is counted over the extent the scene is *drawn* at, which is
    // what `SV_Position.x` is denominated in — not the caller's window.
    let internal = renderer.internal_extent(TEST_EXTENT);
    let (left, _) = crate::split::halves(internal, 0.5).expect("a seam down the middle");
    assert!(
        left.width > 0,
        "a seam with no columns on one side would make every assertion below hold of a \
         frame that compares nothing"
    );

    let ships = shadow::shipped_filter();
    let other = shadow::Filter::Box;
    assert_ne!(
        other.mode(),
        ships.mode(),
        "the filter this test moves the console to is the one that ships, so the seam it \
         asks for compares one kernel against itself"
    );

    let draw = |renderer: &mut ForwardRenderer| {
        renderer
            .begin_frame(
                device,
                &Camera::default(),
                &DirectionalLight::default(),
                TEST_EXTENT,
            )
            .expect("write");
        let bytes = recorder
            .buffer_bytes(renderer.primary.uniforms[renderer.frame])
            .expect("this frame's uniform block is live");
        let at = mesh::FRAME_UNIFORMS_SIZE - 16;
        core::array::from_fn(|lane| {
            u32::from_le_bytes(
                bytes[at + lane * 4..at + lane * 4 + 4]
                    .try_into()
                    .expect("four bytes"),
            )
        })
    };

    let shipped: [u32; 4] = draw(&mut renderer);
    assert_eq!(
        shipped,
        [ships.mode(), ships.mode(), 0, 0],
        "a frame nobody has touched the console on must carry the shipped filter in both \
         lanes and no column, which is the row every golden in this workspace was blessed \
         under"
    );

    switch.filter(other);
    let unsplit: [u32; 4] = draw(&mut renderer);
    assert_eq!(
        unsplit,
        [other.mode(), other.mode(), 0, 0],
        "`r_shadow_filter {}` with no seam has to reach every pixel, so both lanes carry it",
        other.label()
    );

    switch.seam(0.5);
    let compared: [u32; 4] = draw(&mut renderer);
    assert_eq!(
        compared,
        [other.mode(), ships.mode(), left.width, 0],
        "a seam at 0.5 has to put the console's filter left of `halves`' column and the \
         shipped one right of it; the far side follows the variable's *default*, exactly \
         as the occlusion chain's does"
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

#[test]
fn a_second_occlusion_blur_is_a_pass_the_frame_records() {
    let switch = ssao_blur_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let pool = crate::TransientPool::new();

    let once = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    let counted_once = renderer.counters().instances;
    assert!(
        once.contains(&"ssao-blur".to_string()),
        "the shipping frame has to blur once, or the arm below is about a frame with no \
         occlusion in it at all: {once:#?}"
    );
    assert!(
        !once.contains(&"ssao-blur-2".to_string()),
        "a frame nobody moved the switch for must record one blur: {once:#?}"
    );

    switch.set(2);
    let twice = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    let counted_twice = renderer.counters().instances;
    assert!(
        twice.contains(&"ssao-blur-2".to_string()),
        "`r_ssao_blur_passes 2` must put a second blur in the frame: {twice:#?}"
    );
    assert_eq!(
        twice.len(),
        once.len() + 1,
        "the second blur is the only pass that may join the frame: {twice:#?}"
    );
    assert_eq!(
        counted_twice,
        counted_once + FULLSCREEN_DRAWS,
        "the frame recorded a full-screen triangle its counter did not report"
    );

    // The pass has to write somewhere the forward pass then reads, and the
    // graph is what would refuse a frame that bound an image nothing wrote.
    // `passes_in_a_frame` compiles rather than executes, so this is the
    // check that the third transient was requested at all.
    assert!(
        twice.iter().any(|pass| pass == "forward"),
        "the frame still has to reach its forward pass: {twice:#?}"
    );
    recorder.assert_valid();
}

/// Every host-written buffer at the end of a whole ring of frames, keyed by
/// the handle written and holding what that handle last held.
///
/// A whole ring rather than one frame, because the blocks a frame writes are
/// themselves rings — a buffer per frame in flight, [`Ssao`]'s among them —
/// so one frame touches one slot of each and two single-frame batches would
/// be comparing different buffers. A ring writes every slot, so two batches'
/// keys line up and a difference between them is a difference in *bytes*.
///
/// Only the events this call appends are read, so a caller can take one
/// batch after another off the same recorder.
fn host_buffers_over_a_ring(
    recorder: &Recorder,
    device: &dyn Device,
    renderer: &mut ForwardRenderer,
    queue: QueueHandle,
) -> std::collections::BTreeMap<u64, Vec<u8>> {
    let from = recorder.events().len();
    for _ in 0..FRAMES_IN_FLIGHT {
        frame(device, renderer, queue).release(device);
    }
    recorder.events()[from..]
        .iter()
        .filter_map(|event| match event {
            Event::BufferWritten { buffer, .. } => Some(*buffer),
            _ => None,
        })
        .map(|buffer| {
            let bytes = recorder
                .buffer_bytes(buffer)
                .expect("the stream only names buffers this recorder created");
            (buffer.to_bits(), bytes)
        })
        .collect()
}

/// **`r_ssao_slices` reaches the block `ssao.slang` reads, on every frame of
/// the ring, and moves nothing else in the frame.**
///
/// The device test drives the two occlusion pipelines directly and
/// [`a_second_occlusion_blur_is_a_pass_the_frame_records`] moves the *blur*
/// count, so until this the slice count was a variable with a `get_i64` and
/// no evidence that a rendered frame ever carried it: `slice_count` could
/// have returned its default unconditionally and every check in this
/// workspace would still be green.
///
/// So the observable is the bytes, taken off the null recorder's write log
/// after a whole ring of frames at each setting and compared **by handle**.
/// Two claims come out of that comparison and both are load-bearing:
///
/// * **Some block moved** — every ring slot, in fact, which is what says the
///   count reaches the frame at all rather than only the slot the last frame
///   happened to land in.
/// * **Every block that moved, moved only there.** A frame is a few dozen
///   host writes and the slice count has business with exactly one word of
///   one of them; a setting that perturbed a matrix, an instance or a shadow
///   view would be drawing a different frame for a reason nobody asked for,
///   and the "at least one differs" half alone would pass on it happily.
///
/// **Holds every switch whose row is in a block it compares**, in the lock
/// order: the two batches are compared byte for byte over every host
/// buffer the frame writes, so any console row another test moves between
/// them — the blur count, the seam, the technique, the shadow filter, or
/// `crate::ssao`'s own mover of the params block — reads here as "some
/// other write moving". [`ssao_technique_switch`] is the one that
/// serialises against that mover.
#[test]
fn four_slices_reach_the_frame_the_shader_reads() {
    let _blurs = ssao_blur_switch();
    let _seam = ssao_split_switch();
    let switch = ssao_slice_switch();
    let _technique = ssao_technique_switch();
    let _filter = shadow_filter_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    // A ring rendered before either batch is taken, because the two below
    // are compared by handle and the renderer's opening frame writes blocks
    // no later frame writes again: it fills a cold shadow atlas, so the
    // shadow views' uniform blocks and the draw-generation blocks of the
    // cascades that were drawn are written once and never again while the
    // cache holds. Those would be in the first batch and missing from the
    // second, and a key that is only in one of them is a difference this
    // test cannot say anything about.
    for _ in 0..FRAMES_IN_FLIGHT {
        frame(device, &mut renderer, queue).release(device);
    }
    let shipping = host_buffers_over_a_ring(&recorder, device, &mut renderer, queue);
    switch.set(i64::from(ssao::SLICE_COUNT_MAX));
    let asked = host_buffers_over_a_ring(&recorder, device, &mut renderer, queue);
    assert_eq!(
        shipping.keys().collect::<Vec<_>>(),
        asked.keys().collect::<Vec<_>>(),
        "the two batches must write the same buffers, or they are not comparable",
    );

    // Which bytes moving the count alone is allowed to move, asked of
    // `SsaoParams::to_bytes` rather than written here as an offset: the
    // block's layout is `crcbl_shaders::ssao`'s, and a field inserted ahead
    // of the count would leave a number spelled here pointing at the radius.
    let block_of = |slices| {
        ssao::SsaoParams {
            inv_proj: [0.0; 16],
            proj: [0.0; 16],
            inv_view: [0.0; 16],
            radius: 0.0,
            slices,
            intensity: ssao::INTENSITY_DEFAULT,
            bent_normals: crate::ssao::bent_normals(),
        }
        .to_bytes()
    };
    let at_shipping = block_of(ssao::SLICE_COUNT_DEFAULT);
    let at_max = block_of(ssao::SLICE_COUNT_MAX);
    let count_word: Vec<usize> = (0..ssao::PARAMS_BYTES)
        .filter(|at| at_shipping[*at] != at_max[*at])
        .collect();

    let mut moved = 0;
    for (handle, before) in &shipping {
        let after = &asked[handle];
        if before == after {
            continue;
        }
        moved += 1;
        let mut only_the_count = before.clone();
        for at in &count_word {
            assert_eq!(
                before[*at], at_shipping[*at],
                "buffer {handle} differs between the batches but did not go in holding the \
                 shipping slice count, so this is some other write moving",
            );
            only_the_count[*at] = at_max[*at];
        }
        assert_eq!(
            after, &only_the_count,
            "buffer {handle} moved somewhere other than the slice count's word: the setting \
             is perturbing a block it has no business in",
        );
    }
    assert_eq!(
        moved, FRAMES_IN_FLIGHT,
        "`r_ssao_slices 4` must reach every slot of the occlusion ring; a count that moved \
         none of them is a console variable no rendered frame reads",
    );

    renderer.destroy(device);
    recorder.assert_valid();
}

/// **The debug draw layer costs a frame nothing until something is appended
/// *and* the console switch is on, and then it is the pass immediately
/// before the tonemap.**
///
/// Four claims, and each is a separate way to get this wrong.
///
/// * **Off by default** is what keeps every golden image in the workspace
///   where it was blessed.
/// * **A segment appended while the switch is off records nothing**, so a
///   system may append unconditionally.
/// * **The switch on with an empty buffer records nothing either** — this is
///   the "costs nothing when empty" claim as a check rather than a sentence:
///   the compiled pass list is compared whole against the frame drawn before
///   the layer was switched on, so a pass that clears, blits or barriers
///   anything would show up here.
/// * **Before the tonemap**, which is the overlay rule of
///   `docs/rendering.md` and the opposite of the ground grid above.
///   Recorded a line later it would draw into the display-space target and
///   be free of the exposure, which compiles and draws lines and is the
///   wrong picture.
///
/// And the fifth, which is what "immediate mode" means: the frame *after*
/// the one that appended records nothing again, because
/// [`ForwardRenderer::begin_frame`] cleared the buffer.
///
/// The whole list is compared rather than its length, for the ground grid
/// test's reason: one more pass is satisfied by gaining the wrong one.
///
/// **This test owns `r_debug_draw` for its duration**, through
/// [`debug_draw_switch`]: a plain `cargo test` run shares one process
/// between tests, so the two checks here that move it have to take turns.
/// `cargo nextest`, which CI runs, gives each a process of its own and needs
/// none of it.
#[test]
fn the_debug_draw_layer_is_off_by_default_and_lands_before_the_tonemap() {
    let switch = debug_draw_switch();
    let _blurs = ssao_blur_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    assert!(
        !crate::DebugDraw::enabled(),
        "the layer must be off before anything switches it on, or every claim below is \
         about a different default"
    );
    let off = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    assert!(
        !off.contains(&"debug-draw".to_string()),
        "the layer must not be in a frame nobody switched it on for: {off:#?}"
    );

    renderer
        .debug_draw()
        .line(Vec3::ZERO, Vec3::X, [1.0, 1.0, 1.0, 1.0]);
    assert_eq!(
        passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT),
        off,
        "a segment appended while the switch is off must record no pass"
    );

    switch.set(true);
    assert_eq!(
        passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT),
        off,
        "the switch on with an empty buffer must record the frame the layer's absence would"
    );

    renderer
        .debug_draw()
        .aabb(-Vec3::ONE, Vec3::ONE, [0.0, 1.0, 0.0, 1.0]);
    let on = passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    let mut expected = off.clone();
    let tonemap = expected
        .iter()
        .position(|label| label == "tonemap")
        .expect("a frame has to reach the swapchain");
    expected.insert(tonemap, "debug-draw".to_string());
    assert_eq!(
        on, expected,
        "the layer must be the one pass gained, and it must sit before the tonemap"
    );

    assert_eq!(
        passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT),
        off,
        "the buffer is immediate mode: the frame after the one that appended must record \
         nothing"
    );

    switch.set(false);
    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// **The debug draw layer's own call is counted in the frame's draws.**
///
/// [`ForwardRenderer::counters`]' draw count is compared against the
/// commands the null backend actually recorded, which is the same instrument
/// `the_forward_counters_are_the_recorded_draws_and_admit_what_they_cannot_know`
/// uses — so a layer whose line list was recorded and not counted fails here
/// rather than quietly making every panel's draw row one short.
///
/// Both directions are asserted: the frame that drew a segment records one
/// more draw than the frame before it, *and* the counter moved by the same
/// one. A count wired to a constant satisfies neither.
///
/// It owns `r_debug_draw` for its duration, on
/// `the_debug_draw_layer_is_off_by_default_and_lands_before_the_tonemap`'s
/// terms.
#[test]
fn the_debug_draw_layers_call_is_counted_in_the_frames_draws() {
    let switch = debug_draw_switch();
    let _blurs = ssao_blur_switch();
    let _seam = ssao_split_switch();

    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");

    // A different sun in each of the two frames, so both of them redraw the
    // shadow atlas: the claim below is that the layer's own call is the one
    // draw the second frame gained, and a second frame that cached its
    // atlas would have lost the atlas's draws at the same time. See
    // [`moving_sun`].
    let quiet = frame_moving_the_sun(device, &mut renderer, queue, 0);
    let without = renderer.counters().draws;
    assert_eq!(
        without,
        recorded_draws(&recorder) as u64,
        "the counter and the frame's recorded draws disagree before the layer draws at all"
    );
    quiet.release(device);

    switch.set(true);
    renderer
        .debug_draw()
        .line(Vec3::ZERO, Vec3::X, [1.0, 1.0, 1.0, 1.0]);
    let drawn = frame_moving_the_sun(device, &mut renderer, queue, 1);
    let with = renderer.counters().draws;
    assert_eq!(
        with,
        without + 1,
        "the layer records one draw, so the count has to move by one"
    );
    assert_eq!(
        recorded_draws(&recorder) as u64,
        without + with,
        "the two frames' recorded draws and the two counts disagree, so the layer's call is \
         counted somewhere it was not recorded or recorded somewhere it was not counted"
    );

    switch.set(false);
    drawn.finish(device, renderer);
    recorder.assert_valid();
}

/// The grid's own full-screen triangle is counted as submitted, and only
/// while it is on.
///
/// [`FrameCounters::instances`] is the "submitted" half of the debug panel's
/// row, and every full-screen pass in the frame contributes one — so a grid
/// that drew and was not counted makes that row disagree with the frame by
/// exactly one triangle, silently.
#[test]
fn the_grids_triangle_is_counted_only_while_it_is_on() {
    let _blurs = ssao_blur_switch();
    let (recorder, device, queue) = open();
    let device = device.as_ref();
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    let imported = swapchain_image(device);
    let mut pool = crate::TransientPool::new();

    passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    let off = renderer.counters();

    renderer
        .set_ground_grid(device, Some(GridStyle::default()))
        .expect("the null backend builds every pipeline");
    passes_in_a_frame(device, queue, &mut renderer, imported, &pool, TEST_EXTENT);
    let on = renderer.counters();

    assert_eq!(
        on.draws - off.draws,
        FULLSCREEN_DRAWS,
        "the grid records exactly one draw"
    );
    assert_eq!(
        on.instances - off.instances,
        FULLSCREEN_DRAWS,
        "and exactly one submitted instance"
    );

    renderer.destroy(device);
    pool.destroy(device);
    device.destroy_image_view(imported.view);
    device.destroy_image(imported.image);
    recorder.assert_valid();
}

/// One frame on a device of its own, under an override switching `off`.
///
/// **A device of its own per arm**, because a [`Recorder`] accumulates for a
/// device's whole life: asking "did the atlas pass draw" of a recorder that
/// has seen two frames answers about both of them, and the arm that matters
/// most here is the one whose answer must be zero.
///
/// Returns what the frame reported and what its atlas pass actually drew.
fn frame_switching_off(off: RenderEffects) -> (FrameCounters, u64, usize) {
    use crcbl_hal::null::Command;

    let recorder = Recorder::new();
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    let opened = instance
        .create_device(&DeviceDesc::for_adapter(adapter.id))
        .expect("the null backend always opens");
    let device = opened.as_ref();
    let queue = opened.queue(QueueKind::Graphics).expect("always present");
    let mut renderer = ForwardRenderer::new(device, queue, Format::Rgba8UnormSrgb).expect("built");
    // A shadowed light beside the cascades, so the atlas pass has draws to
    // lose rather than being empty either way.
    renderer.set_lights(&[shadowable_spot(-1.0)]);
    // **[`OUTSIDE_THE_DEFAULT`] forced on, then `off` forced off.** The default
    // camera stack leaves both of them out — see
    // [`RenderEffects::DEFAULT_STACK`] — so a control frame built on the
    // default alone would be measuring three effects and calling it five,
    // and their arms below would be switching off something already off.
    // `force` clears the other side, so an arm whose `off` is one of them
    // still resolves to off.
    renderer.set_effect_request(EffectRequest {
        programmatic: EffectOverride::none()
            .force(OUTSIDE_THE_DEFAULT, Some(true))
            .force(off, Some(false)),
        ..EffectRequest::default()
    });

    let recorded = frame(device, &mut renderer, queue);
    assert_eq!(
        renderer.effects(),
        RenderEffects::all().difference(off),
        "the frame must have resolved to the set the request asked for"
    );
    let counters = renderer.counters();
    let instances = renderer.instances.len() as u64;
    let atlas_draws = commands_in_pass(&recorder, "shadow")
        .into_iter()
        .filter(|command| {
            matches!(
                command,
                Command::DrawIndexedIndirect(_)
                    | Command::DrawIndexedIndirectCount(_)
                    | Command::DrawMeshTasksIndirect(_)
            )
        })
        .count();
    assert_eq!(
        counters.draws,
        recorded_draws(&recorder) as u64,
        "the counter and the frame's own recorded stream must agree, whatever is switched off"
    );
    recorded.finish(device, renderer);
    recorder.assert_valid();
    (counters, instances, atlas_draws)
}

/// **A switched-off effect is work the frame did not record**, and a frame
/// that still executes with the placeholder bound in place of what it lost.
///
/// The other half of the pass-list test above, and the half a pass list
/// cannot make: the `shadow` pass is still *there* with shadows off, so the
/// question is whether it drew. That answer comes off the recorded command
/// stream, which is a different instrument from `recorded_draws` — the number
/// under test.
///
/// Executed rather than only compiled, because the occlusion switch changes
/// which image the forward pass has bound. A frame that declared a read of a
/// transient it never created, or bound a view the graph never realised,
/// fails here and compiles perfectly.
#[test]
fn a_switched_off_effect_is_work_the_frame_did_not_record() {
    let _blurs = ssao_blur_switch();
    let _seam = ssao_split_switch();
    let (control, instances, atlas_draws) = frame_switching_off(RenderEffects::empty());
    assert!(
        atlas_draws > 0,
        "with shadows on the atlas pass has to draw something, or turning it off means \
         nothing"
    );
    assert_eq!(
        control.instances,
        instances
            + fullscreen_passes(
                RenderEffects::all(),
                TEST_EXTENT,
                false,
                crate::ssao::blur_passes(),
            ) * FULLSCREEN_DRAWS,
        "the control frame submits one triangle per full-screen pass"
    );

    // Each pair is one full-screen triangle per pass, and the atlas is
    // untouched by either.
    for (off, fewer) in [
        (
            RenderEffects::AMBIENT_OCCLUSION,
            u64::from(Ssao::passes(crate::ssao::blur_passes())),
        ),
        // The contact march's one pass, and a constant rather than a
        // function of anything: it has no blur behind it and no chain.
        (
            RenderEffects::CONTACT_SHADOWS,
            u64::from(ContactShadows::PASSES),
        ),
        // The march's two passes and the reductions that feed them, which
        // is what makes this arm's number a function of the extent the way
        // the chain's below is.
        (
            RenderEffects::REFLECTIONS,
            u64::from(Ssr::PASSES) + u64::from(crate::hiz::levels_for(TEST_EXTENT)),
        ),
        // Not a constant, unlike the occlusion pair above: the chain's
        // length is a function of the extent, and this is what it is at
        // `TEST_EXTENT`.
        (
            RenderEffects::BLOOM,
            u64::from(Bloom::passes_for(TEST_EXTENT)),
        ),
    ] {
        let (counters, instances, atlas) = frame_switching_off(off);
        assert_eq!(
            counters.draws,
            control.draws - fewer * FULLSCREEN_DRAWS,
            "{off:?}: the frame must record one draw fewer per pass it did not add"
        );
        assert_eq!(
            counters.instances,
            instances
                + fullscreen_passes(
                    RenderEffects::all().difference(off),
                    TEST_EXTENT,
                    false,
                    crate::ssao::blur_passes(),
                ) * FULLSCREEN_DRAWS,
            "{off:?}: and must not report as submitted a triangle it never submitted"
        );
        assert_eq!(
            atlas, atlas_draws,
            "{off:?}: a screen-space effect must not touch the shadow atlas"
        );
    }

    // Shadows: the atlas pass survives and draws nothing at all, which is
    // the mechanism — a cleared reversed-Z atlas reads as fully lit.
    let (counters, _, atlas) = frame_switching_off(RenderEffects::SHADOWS);
    assert_eq!(
        atlas, 0,
        "with shadows off the atlas pass must record its clear and no draw"
    );
    assert_eq!(
        counters.draws,
        control.draws - atlas_draws as u64,
        "and the frame must record exactly the atlas pass's draws fewer"
    );
}

/// Every effect this renderer draws is either in the default stack or in
/// [`OUTSIDE_THE_DEFAULT`].
///
/// The guard on the three sites above: they force [`OUTSIDE_THE_DEFAULT`] on and
/// call the result "every effect", which is only true while nothing else is
/// held out. An effect added outside the default stack and not added
/// here makes this red before it makes a pass-list assertion red — which is
/// the useful order, since a pass list going red says a label moved and this
/// says what actually happened.
#[test]
fn forcing_the_post_effects_on_reaches_every_effect_there_is() {
    assert_eq!(
        RenderEffects::DEFAULT_STACK.union(OUTSIDE_THE_DEFAULT),
        RenderEffects::all(),
        "an effect outside the default stack that no test forces on is an effect \
         the every-effect frames below have never drawn"
    );
}
