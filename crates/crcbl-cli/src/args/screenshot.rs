//! `crcbl screenshot`: its help text, arguments, scene names and parser.

use super::*;

/// `crcbl screenshot --help`.
pub const SCREENSHOT_USAGE: &str = "\
crcbl screenshot — offscreen render to PNG

USAGE:
    crcbl screenshot [OPTIONS]

Renders one frame using the auto-selected GPU backend through an offscreen
swapchain, reads the pixels back, and writes a PNG.

OPTIONS:
        --scene <SCENE>  What to draw. Each name is the file stem of the golden
                         the render e2e blesses for it, so a frame taken here
                         and the one CI compares are the same scene under the
                         same name:
                           cube (the default)  lit cube, three pyramids
                           dunes               the cluster-DAG height field
                           lights              the cube scene under three
                                               coloured point lights
                           spot                one spot cone on a floor
                           spot_shadow         that cone with a caster in it
                           point_shadow        one point light, two casters
                           area_light          a strip light and a fill strip
                                               over a dark glossy floor
                           fill_light          a point pair and a spot pair on
                                               that floor, each mirrored and
                                               each half of it a fill light
                           alpha_mask          a masked plate over a floor, and
                                               the hole in its shadow
                           double_sided        three quads facing away from the
                                               camera, one of them double-sided
                           specular_aa         a corrugated conductor plate
                                               beside a flat one, under one sun
                           ao                  the inside of a box, ambient only
                           ssr                 a pyramid reflected in a smooth
                                               floor
                           atmosphere_mirror   a mirror floor under a low sun,
                                               reflecting the sky-view LUT
                           gradient_mirror     the same mirror floor under a
                                               gradient sky and no atmosphere
                           bloom               one very bright patch and its
                                               halo
                           aa                  a slab whose silhouette runs
                                               diagonally, resolved
                           probes              a room lit by irradiance probes
                           still_pool          a still pool over a deep and a
                                               shallow basin, a shore and a post
                           meadow              a hillside of card grass over a
                                               bare path, half of it in wind
                           meadow_shells       that hillside's field drawn as
                                               stylised shells with fins
                           meadow_blades       that hillside under clumped mesh
                                               blades at two levels of detail
                           occluders           two walls hiding a field of
                                               crates and rows of pyramids
                           sprite              four sprites over three batches
                           ui                  text, a rect and an outline
                           ui_primitives       rounded rects, a clipped image
                                               and a nine-slice
                           ui_tree             a flex panel laid out by the
                                               element tree
                           ui_style            a panel themed by a stylesheet,
                                               one button hovered
                           ui_text             wrapped, kerned and centred
                                               text in the UI font
                           ui_focus            a pad-driven focus ring in a
                                               modal's scrolled list
                           ui_widgets          every widget, clicked, dragged
                                               and stepped by a script
                           ui_text_input       text inputs: scrolled to the
                                               caret, selected, masked
                           ui_layout           an outliner, tabs and a
                                               dockable splitter layout
                           ui_inspector        a property panel over a
                                               component's reflected fields
        --size WxH       Output dimensions. Default: 1920x1080. Each edge must
                         be between 1 and 16384.
    -o, --output <FILE>  Write the PNG here. Default: screenshot.png.
        --json           Emit one JSON object instead of human output.
    -h, --help           Print this text.";

/// `crcbl screenshot`.
///
/// The scene is `crcbl::screenshot`'s own enum rather than a parallel one, for
/// the reason [`CrpixArgs`] gives about the nine-slice: a second enum meaning
/// the same thing is a translation layer that can only ever drift.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenshotArgs {
    /// Output width.
    pub width: u32,
    /// Output height.
    pub height: u32,
    /// What to draw.
    pub scene: crcbl::screenshot::Scene,
    /// Output PNG path.
    pub output: std::path::PathBuf,
    /// Machine-readable output.
    pub json: bool,
}

/// What `--scene` accepts, and what each name draws.
///
/// The name is the **golden's file stem** rather than a spelling of its own:
/// `crates/crcbl/tests/render_e2e.rs` blesses one PNG per scene under exactly
/// these stems, so a frame taken by hand and the one CI compares are reachable
/// by the same word. A second vocabulary would be a translation step, and the
/// place a typo turns into "the cube twice, and every shader agrees".
///
/// **A [`Scene`](crcbl::screenshot::Scene) variant absent from this table is
/// unreachable from the command line.** Nothing here can notice that on its own;
/// what points at it is [`scene_name`], whose match is exhaustive, so a new
/// variant stops this crate compiling until somebody comes to this file.
pub const SCENES: &[crcbl::screenshot::Scene] = {
    use crcbl::screenshot::Scene;
    &[
        Scene::Cube,
        Scene::Dunes,
        Scene::Lights,
        Scene::Spot,
        Scene::SpotShadow,
        Scene::PointShadow,
        Scene::AreaLight,
        Scene::FillLight,
        Scene::AlphaMask,
        Scene::DoubleSided,
        Scene::SpecularAa,
        Scene::Ao,
        Scene::Ssr,
        Scene::AtmosphereMirror,
        Scene::GradientMirror,
        Scene::Bloom,
        Scene::Aa,
        Scene::Probes,
        Scene::StillPool,
        Scene::Meadow,
        Scene::MeadowShells,
        Scene::MeadowBlades,
        Scene::Occluders,
        Scene::Sprite,
        Scene::Ui,
        Scene::UiPrimitives,
        Scene::UiTree,
        Scene::UiStyle,
        Scene::UiText,
        Scene::UiFocus,
        Scene::UiWidgets,
        Scene::UiTextInput,
        Scene::UiLayout,
        Scene::UiInspector,
    ]
};

/// The `--scene` name for a scene.
///
/// Exhaustive on purpose — no wildcard arm — so adding a
/// [`Scene`](crcbl::screenshot::Scene) variant is a compile error here rather
/// than a scene the CLI silently cannot draw. See [`SCENES`].
pub const fn scene_name(scene: crcbl::screenshot::Scene) -> &'static str {
    use crcbl::screenshot::Scene;
    match scene {
        Scene::Cube => "cube",
        Scene::Dunes => "dunes",
        Scene::Lights => "lights",
        Scene::Spot => "spot",
        Scene::SpotShadow => "spot_shadow",
        Scene::PointShadow => "point_shadow",
        Scene::AreaLight => "area_light",
        Scene::FillLight => "fill_light",
        Scene::AlphaMask => "alpha_mask",
        Scene::DoubleSided => "double_sided",
        Scene::SpecularAa => "specular_aa",
        Scene::Ao => "ao",
        Scene::Ssr => "ssr",
        Scene::AtmosphereMirror => "atmosphere_mirror",
        Scene::GradientMirror => "gradient_mirror",
        Scene::Bloom => "bloom",
        Scene::Aa => "aa",
        Scene::Probes => "probes",
        Scene::StillPool => "still_pool",
        Scene::Meadow => "meadow",
        Scene::MeadowShells => "meadow_shells",
        Scene::MeadowBlades => "meadow_blades",
        Scene::Occluders => "occluders",
        Scene::Sprite => "sprite",
        Scene::Ui => "ui",
        Scene::UiPrimitives => "ui_primitives",
        Scene::UiTree => "ui_tree",
        Scene::UiStyle => "ui_style",
        Scene::UiText => "ui_text",
        Scene::UiFocus => "ui_focus",
        Scene::UiWidgets => "ui_widgets",
        Scene::UiTextInput => "ui_text_input",
        Scene::UiLayout => "ui_layout",
        Scene::UiInspector => "ui_inspector",
    }
}

/// The scene `name` selects, or `None` if no scene answers to it.
fn scene_from_name(name: &str) -> Option<crcbl::screenshot::Scene> {
    SCENES
        .iter()
        .copied()
        .find(|&scene| scene_name(scene) == name)
}

/// Every name `--scene` takes, for the rejection message.
///
/// Built from [`SCENES`] rather than written out, so the list a user is shown
/// after a typo cannot name a scene the parser does not accept.
fn scene_names() -> String {
    SCENES
        .iter()
        .map(|&scene| scene_name(scene))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn parse_screenshot(mut args: impl Iterator<Item = OsString>) -> Invocation {
    let mut parsed = ScreenshotArgs {
        width: 1920,
        height: 1080,
        scene: crcbl::screenshot::Scene::default(),
        output: std::path::PathBuf::from("screenshot.png"),
        json: false,
    };

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => return Invocation::Help(SCREENSHOT_USAGE),
            Some("--json") => parsed.json = true,
            Some("--scene") => {
                let Some(value) = args.next() else {
                    return bad("--scene needs a value");
                };
                match value.to_str().and_then(scene_from_name) {
                    Some(scene) => parsed.scene = scene,
                    None => {
                        return Invocation::BadUsage(format!(
                            "unknown scene `{}` (known: {})",
                            value.to_string_lossy(),
                            scene_names()
                        ));
                    }
                }
            }
            Some("--size") => {
                let Some(value) = args.next() else {
                    return bad("--size needs a value");
                };
                let raw = value.to_string_lossy().into_owned();
                match value.to_str().map(parse_size) {
                    Some(Ok((width, height))) => {
                        parsed.width = width;
                        parsed.height = height;
                    }
                    Some(Err(reason)) => return Invocation::BadUsage(reason),
                    None => return Invocation::BadUsage(size_syntax(&raw)),
                }
            }
            // A path, so it stays an `OsString` all the way to `PathBuf`.
            Some("-o" | "--output") => match args.next() {
                Some(value) => parsed.output = std::path::PathBuf::from(value),
                None => return bad("--output needs a path"),
            },
            Some(other) => {
                return Invocation::BadUsage(format!("`screenshot` has no argument `{other}`"));
            }
            None => {
                return Invocation::BadUsage(format!(
                    "`screenshot` has no argument `{}`",
                    arg.to_string_lossy()
                ));
            }
        }
    }
    Invocation::Command(Command::Screenshot(parsed))
}

/// `WxH`, bounded on both ends.
///
/// The upper bound is [`crcbl::screenshot::MAX_DIMENSION`] and it is enforced
/// *here*, at parse time, so `--size 4000000000x4000000000` and `--size
/// 100000x100000` are bad invocations (exit 2) rather than a 40 GB allocation
/// or an overflowed byte count several layers down. The engine checks the same
/// bound again for callers that never went through this parser.
fn parse_size(raw: &str) -> Result<(u32, u32), String> {
    const MAX: u32 = crcbl::screenshot::MAX_DIMENSION;

    let Some((width, height)) = raw.split_once('x') else {
        return Err(size_syntax(raw));
    };
    let (Ok(width), Ok(height)) = (width.parse::<u32>(), height.parse::<u32>()) else {
        return Err(size_syntax(raw));
    };
    if width == 0 || height == 0 {
        return Err(format!(
            "`--size` needs a non-zero width and height; got `{raw}`"
        ));
    }
    if width > MAX || height > MAX {
        return Err(format!(
            "`--size` is capped at {MAX}x{MAX} (a {MAX}x{MAX} frame is already a gibibyte of \
             pixels); got `{raw}`"
        ));
    }
    Ok((width, height))
}

fn size_syntax(raw: &str) -> String {
    format!("`--size` expects WxH, e.g. 1920x1080; got `{raw}`")
}
