//! Construction of the built-in screenshot scenes.

use super::*;

impl SceneState {
    /// Builds the renderer this scene needs, and uploads whatever it draws.
    pub(super) fn open(
        scene: Scene,
        device: &dyn Device,
        queue: QueueHandle,
        format: Format,
        path: Option<crate::hal::GeometryPath>,
    ) -> Result<Self, OffscreenError> {
        let path = path.unwrap_or_else(|| device.preferred_geometry_path());
        Ok(match scene {
            Scene::Cube => open_cube(device, queue, format, path)?,
            Scene::Lights => lights::open_lights(device, queue, format, path)?,
            Scene::Spot => lights::open_spot(device, queue, format, path)?,
            Scene::SpotShadow => lights::open_spot_shadow(device, queue, format, path)?,
            Scene::PointShadow => lights::open_point_shadow(device, queue, format, path)?,
            Scene::AreaLight => lights::open_area_light(device, queue, format, path)?,
            Scene::FillLight => lights::open_fill_light(device, queue, format, path)?,
            Scene::AlphaMask => materials::open_alpha_mask(device, queue, format, path)?,
            Scene::DoubleSided => materials::open_double_sided(device, queue, format, path)?,
            Scene::SpecularAa => specular::open(device, queue, format, path)?,
            Scene::Dunes => open_dunes(device, queue, format, path)?,
            Scene::Sprite => sprite_scene::open(device, queue, format)?,
            Scene::Ao => screen_space::open_ao(device, queue, format, path)?,
            Scene::Ssr => screen_space::open_ssr(device, queue, format, path)?,
            Scene::AtmosphereMirror => sky::open_atmosphere_mirror(device, queue, format, path)?,
            Scene::GradientMirror => sky::open_gradient_mirror(device, queue, format, path)?,
            Scene::StillPool => still_pool::open(device, queue, format, path)?,
            Scene::Meadow => meadow::open_meadow(device, queue, format, path)?,
            Scene::MeadowBlades => meadow::open_blades(device, queue, format, path)?,
            Scene::Occluders => occluders::open(device, queue, format, path)?,
            Scene::MeadowShells => meadow::open_shells(device, queue, format, path)?,
            Scene::Bloom => screen_space::open_bloom(device, queue, format, path)?,
            Scene::Aa => screen_space::open_aa(device, queue, format, path)?,
            Scene::Probes => probes::open(device, queue, format, path)?,
            Scene::Ui => open_ui(device, queue, format, UiContent::Widgets)?,
            Scene::UiTree => open_ui(device, queue, format, UiContent::Tree)?,
            Scene::UiStyle => open_ui(device, queue, format, UiContent::Style)?,
            #[cfg(feature = "parsed-font")]
            Scene::UiText => open_ui(device, queue, format, UiContent::Text)?,
            #[cfg(not(feature = "parsed-font"))]
            Scene::UiText => {
                return Err(OffscreenError::Unusable(
                    "the ui_text scene draws the committed parsed font, which this build \
                     leaves out: turn on crcbl's `parsed-font` feature",
                ));
            }
            Scene::UiFocus => open_ui(device, queue, format, UiContent::Focus)?,
            Scene::UiWidgets => open_ui(device, queue, format, UiContent::WidgetSet)?,
            Scene::UiTextInput => open_ui(device, queue, format, UiContent::TextInput)?,
            Scene::UiLayout => open_ui(device, queue, format, UiContent::Layout)?,
            Scene::UiInspector => open_ui(device, queue, format, UiContent::Inspector)?,
            Scene::UiPrimitives => open_ui_primitives(device, queue, format)?,
        })
    }

    /// Records the scene's render graph for one frame, compiled and ready to
    /// execute.
    ///
    /// The swapchain import is the caller's: what differs between the scene
    /// variants is which passes hang off it, not how it is presented.
    ///
    /// # Errors
    ///
    /// [`OffscreenError::Hal`] if a renderer cannot prepare its frame, and
    /// [`OffscreenError::Graph`] if the graph does not compile.
    pub(super) fn record_graph(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
        format: Format,
        pool: &TransientPool,
        acquired: crate::hal::AcquiredFrame,
    ) -> Result<crate::render::CompiledGraph<'_>, OffscreenError> {
        let extent = acquired.extent;
        let mut graph = RenderGraph::new(queue);
        // The same swapchain import for every scene: what differs between
        // them is which passes are hung off it, not how it is presented.
        let target = graph.import_image(
            "swapchain",
            ForwardRenderer::present_target(acquired.image, acquired.view, format, extent),
        );
        match self {
            Self::Forward {
                camera,
                light,
                renderer,
            } => {
                renderer.begin_frame(device, camera, light, extent)?;
                let _hdr = renderer.add_passes(&mut graph, pool, target, extent);
            }
            Self::Sprite { renderer, sheets } => {
                let sprites = sprite_scene(*sheets);
                let aspect = extent.0 as f32 / extent.1 as f32;
                renderer.begin_frame(
                    device,
                    &sprites,
                    sprite_camera().view_projection(aspect),
                    extent,
                )?;
                // Both of the passes below load rather than clear, so the
                // scene supplies the background they composite onto.
                graph
                    .add_render_pass("scene background")
                    .clear_color(target, SCENE_CLEAR)
                    .execute(|_| {});
                renderer.add_pass(&mut graph, target);
            }
            Self::Ui {
                renderer,
                atlas,
                content,
            } => {
                let list = match content {
                    UiContent::Widgets => ui_draw_list(extent),
                    UiContent::Primitives(images) => ui_primitives_draw_list(extent, images),
                    UiContent::Tree => ui_tree_draw_list(extent),
                    UiContent::Style => ui_style_draw_list(extent),
                    #[cfg(feature = "parsed-font")]
                    UiContent::Text => ui_text_draw_list(extent),
                    UiContent::Focus => ui_focus_draw_list(extent),
                    UiContent::WidgetSet => ui_widgets_draw_list(extent),
                    UiContent::TextInput => ui_text_input_draw_list(extent),
                    UiContent::Layout => ui_layout_draw_list(extent),
                    UiContent::Inspector => ui_inspector_draw_list(extent),
                };
                // `scale` is 1.0 because every size in the draw list is
                // already this frame's pixels; a second multiplier is a
                // second thing that can disagree with it.
                renderer.begin_frame(device, &list, atlas, 1.0)?;
                graph
                    .add_render_pass("scene background")
                    .clear_color(target, SCENE_CLEAR)
                    .execute(|_| {});
                // `ui_draw_list` never cuts the list, so the frame is the
                // one `ui-composite` pass it has always been.
                renderer.add_passes(&mut graph, target, extent);
            }
        }
        Ok(graph.compile(pool)?)
    }
}

/// Builds [`Scene::Cube`]: the sandbox's cube with its three pyramids.
fn open_cube(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    let mut renderer =
        forward_renderer(device, queue, format, &crate::render::scene::demo(), path)?;
    place_cube(&mut renderer, ForwardRenderer::spin(0.0));
    place_pyramids(&mut renderer);
    Ok(SceneState::Forward {
        camera: Camera::default().with_projection(Projection::Perspective {
            fov_y: std::f32::consts::FRAC_PI_3,
            near: 0.01,
        }),
        light: DirectionalLight::default(),
        renderer,
    })
}

/// Builds [`Scene::Dunes`]: the dunes patch through the level-selected path.
fn open_dunes(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    path: crate::hal::GeometryPath,
) -> Result<SceneState, OffscreenError> {
    let mut renderer =
        forward_renderer(device, queue, format, &crate::render::scene::demo(), path)?;
    place_cube(&mut renderer, ForwardRenderer::spin(0.0));
    // **Refused rather than drawn empty.** `selects_levels` says no
    // on a device that reports a mesh stage and no amplification
    // stage, where the un-amplified path would emit every cluster of
    // every level at once; every other device draws the patch, per
    // cluster or through a uniform cut. Asking before placing the
    // patch is the caller's job — `add_instance` has no vocabulary
    // for that refusal — and not asking is what made this scene a
    // frame of clear colour that a golden would have been blessed
    // from.
    if !renderer.selects_levels() {
        renderer.destroy(device);
        return Err(OffscreenError::Unusable(
            "this device reports a mesh stage and no amplification stage, so the \
             dunes patch's cluster DAG has nothing that can select a level in it",
        ));
    }
    place(
        &mut renderer,
        DEMO_DUNES,
        DEMO_UNTINTED,
        glam::Mat4::IDENTITY,
    );
    Ok(SceneState::Forward {
        camera: dunes_camera(),
        light: DirectionalLight::default(),
        renderer,
    })
}

/// Builds a [`SceneState::Ui`] with the given content.
fn open_ui(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    content: UiContent,
) -> Result<SceneState, OffscreenError> {
    Ok(SceneState::Ui {
        renderer: ui_renderer(device, queue, format)?,
        atlas: FontAtlas::built_in(),
        content,
    })
}

/// Builds [`Scene::UiPrimitives`]: the renderer with its pictures registered.
fn open_ui_primitives(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
) -> Result<SceneState, OffscreenError> {
    let mut renderer = ui_renderer(device, queue, format)?;
    // Registered after the renderer uploaded its page, so the first
    // frame's `ui-images` pass is what puts them on the GPU.
    let images = match register_ui_primitives_images(renderer.images_mut()) {
        Ok(images) => images,
        Err(error) => {
            renderer.destroy(device);
            return Err(crate::hal::HalError::InvalidDescriptor(format!(
                "the ui primitives scene's pictures: {error}"
            ))
            .into());
        }
    };
    Ok(SceneState::Ui {
        renderer,
        atlas: FontAtlas::built_in(),
        content: UiContent::Primitives(images),
    })
}

// Keep renderer construction out of the scene builders' frames. Otherwise
// debug builds reserve space for the unboxed renderer temporaries, even
// though only one scene is built.
pub(super) fn forward_renderer(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
    scene: &crate::render::scene::SceneDesc<'_>,
    path: crate::hal::GeometryPath,
) -> Result<Box<ForwardRenderer>, crate::hal::HalError> {
    ForwardRenderer::with_scene_on_path(device, queue, format, scene, path).map(Box::new)
}

fn ui_renderer(
    device: &dyn Device,
    queue: QueueHandle,
    format: Format,
) -> Result<Box<UiRenderer>, crate::hal::HalError> {
    UiRenderer::new(device, queue, format).map(Box::new)
}
