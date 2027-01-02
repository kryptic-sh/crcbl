//! Fixed-function graphics pipeline state: rasterisation, depth/stencil, blending, and viewports.

use crate::Format;

/// How vertices assemble into primitives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PrimitiveTopology {
    /// Independent points.
    PointList,
    /// Independent line segments.
    LineList,
    /// Connected line segments.
    LineStrip,
    /// Independent triangles. The engine's default and, with vertex pulling,
    /// effectively the only one used for geometry.
    #[default]
    TriangleList,
    /// Connected triangles.
    TriangleStrip,
}

/// Which winding is front-facing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FrontFace {
    /// Counter-clockwise in framebuffer space.
    #[default]
    Ccw,
    /// Clockwise in framebuffer space.
    Cw,
}

/// Which faces to discard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CullMode {
    /// Keep everything.
    #[default]
    None,
    /// Discard front faces.
    Front,
    /// Discard back faces.
    Back,
}

/// Fill mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PolygonMode {
    /// Solid.
    #[default]
    Fill,
    /// Wireframe. Requires
    /// [`Features::POLYGON_MODE_LINE`](crate::Features::POLYGON_MODE_LINE).
    Line,
}

/// Rasteriser and primitive-assembly state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PrimitiveState {
    /// Assembly mode.
    pub topology: PrimitiveTopology,
    /// Winding treated as front-facing.
    pub front_face: FrontFace,
    /// Faces discarded.
    pub cull_mode: CullMode,
    /// Fill mode.
    pub polygon_mode: PolygonMode,
    /// Clamp depth instead of clipping at the near/far planes. Requires
    /// [`Features::DEPTH_CLAMP`](crate::Features::DEPTH_CLAMP); shadow passes
    /// want it so casters behind the near plane still write depth.
    pub depth_clamp: bool,
}

/// A comparison function.
///
/// Named by the **comparison performed**, never by what it means for
/// visibility: `Greater` means `Greater`. Under this engine's reversed-Z that
/// happens to be the "closer" test, but a name like `CloserOrEqual` would bake a
/// depth convention into the vocabulary and become a lie the day someone writes
/// a stencil or shadow comparison. See [`crate::depth`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CompareOp {
    /// Always fails.
    Never,
    /// Passes when the incoming value is less than the stored one.
    Less,
    /// Passes on equality.
    Equal,
    /// Passes when less than or equal.
    LessOrEqual,
    /// Passes when greater. **The engine's depth test** under reversed-Z.
    #[default]
    Greater,
    /// Passes on inequality.
    NotEqual,
    /// Passes when greater than or equal. The depth test for a second pass that
    /// must match a prepass exactly under reversed-Z.
    GreaterOrEqual,
    /// Always passes.
    Always,
}

/// Stencil operation on a test outcome.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StencilOp {
    /// Leave the value alone.
    #[default]
    Keep,
    /// Write zero.
    Zero,
    /// Write the reference value the pass last set with
    /// [`set_stencil_reference`](crate::CommandEncoder::set_stencil_reference).
    Replace,
    /// Bitwise invert.
    Invert,
    /// Increment, clamping at the maximum.
    IncrementClamp,
    /// Decrement, clamping at zero.
    DecrementClamp,
    /// Increment, wrapping.
    IncrementWrap,
    /// Decrement, wrapping.
    DecrementWrap,
}

/// Stencil state for one facing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct StencilFaceState {
    /// Comparison against the reference value the pass last set with
    /// [`set_stencil_reference`](crate::CommandEncoder::set_stencil_reference).
    pub compare: CompareOp,
    /// Applied when the stencil test fails.
    pub fail_op: StencilOp,
    /// Applied when the stencil test passes but depth fails.
    pub depth_fail_op: StencilOp,
    /// Applied when both pass.
    pub pass_op: StencilOp,
}

/// Stencil state.
///
/// # There is no reference value here, deliberately
///
/// The value [`StencilFaceState::compare`] tests against — and the value
/// [`StencilOp::Replace`] writes — is **pass state**, set with
/// [`set_stencil_reference`](crate::CommandEncoder::set_stencil_reference).
/// This struct carries no field for it, because two of the four APIs behind
/// this seam have no pipeline member to fill: WebGPU sets the reference on the
/// render pass encoder and Metal on the command encoder. A pipeline field would
/// therefore be honoured by D3D12 and Vulkan and dropped by the other two, and
/// the same recorded command stream would draw differently depending on which
/// backend replayed it.
///
/// The rule every backend implements instead:
///
/// * A render pass opens holding
///   [`stencil::INITIAL_REFERENCE`](crate::stencil::INITIAL_REFERENCE).
/// * **Binding a graphics pipeline does not disturb the current reference** — a
///   `set_stencil_reference` before a bind is still in force after it.
///
/// [`Capability::StencilReference`](crate::Capability::StencilReference) is the
/// backend's declaration that it does both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct StencilState {
    /// Front-facing primitives.
    pub front: StencilFaceState,
    /// Back-facing primitives.
    pub back: StencilFaceState,
    /// Bits read by the comparison.
    pub read_mask: u32,
    /// Bits the operations may write.
    pub write_mask: u32,
}

/// Polygon depth offset.
///
/// # Reversed-Z changes the sign
///
/// With depth increasing towards the viewer, pushing a polygon *away* from the
/// camera — the usual shadow-acne fix — needs a **negative** `constant`, the
/// opposite of every conventional-Z code sample. The magnitude also differs: a
/// float depth buffer's precision varies across the range, so a constant bias
/// tuned for a unorm buffer is meaningless here. Tune against the reversed-Z
/// buffer, not against a tutorial.
///
/// # The constant counts units, so it is an `i32`
///
/// `constant` is a *count* of the depth buffer's minimum resolvable
/// difference, and the two backends that name that count in their own API name
/// it as an integer: D3D12's `D3D12_RASTERIZER_DESC::DepthBias` and WebGPU's
/// `GPUDepthBias` are both signed 32-bit. WebGPU will not even take a
/// non-integer — its `[EnforceRange] long` conversion throws rather than
/// rounding — so a fraction is not a smaller nudge there, it is a refused
/// pipeline. Vulkan and Metal spell the same count as a float
/// (`depthBiasConstantFactor`, `setDepthBias:slopeScale:clamp:`), and an `f32`
/// represents every integer up to its 24-bit significand exactly, so widening
/// an `i32` bias for those two loses nothing at any magnitude a depth bias is
/// tuned to. [`slope_scale`](Self::slope_scale) is the knob that varies
/// continuously; this one steps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DepthBias {
    /// Constant offset, counted in the depth buffer's minimum resolvable
    /// differences. See the type docs on why this is not a float.
    pub constant: i32,
    /// Offset scaled by the polygon's depth slope.
    pub slope_scale: f32,
    /// Maximum magnitude. Requires
    /// [`Features::DEPTH_BIAS_CLAMP`](crate::Features::DEPTH_BIAS_CLAMP);
    /// `0.0` disables clamping.
    pub clamp: f32,
}

/// Depth and stencil state.
///
/// [`Default`] is **reversed-Z**: [`CompareOp::Greater`] against a
/// [`Format::D32Float`] buffer cleared to [`depth::CLEAR`](crate::depth::CLEAR)
/// = `0.0`, with depth writes on. Getting this default wrong is exactly the
/// class of mistake that is free to prevent now and costs a re-bless of every
/// golden image later.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthStencilState {
    /// Depth attachment format.
    pub format: Format,
    /// Whether depth is written.
    pub depth_write: bool,
    /// Depth comparison. `Greater` under reversed-Z.
    pub depth_compare: CompareOp,
    /// Stencil state, if the attachment has a stencil plane.
    pub stencil: Option<StencilState>,
    /// Polygon depth offset; see [`DepthBias`] on the sign.
    pub bias: DepthBias,
}

impl Default for DepthStencilState {
    /// Reversed-Z: `D32_SFLOAT`, depth writes on, `GREATER`, no stencil.
    fn default() -> Self {
        Self {
            format: Format::D32Float,
            depth_write: true,
            depth_compare: CompareOp::Greater,
            stencil: None,
            bias: DepthBias::default(),
        }
    }
}

impl DepthStencilState {
    /// Depth-test-only state for a pass drawing against an existing prepass.
    ///
    /// [`CompareOp::GreaterOrEqual`] with writes off, which is the correct pair
    /// under reversed-Z: the fragment's depth must *equal* the prepass value to
    /// survive, and equality is only reachable through the `OrEqual`.
    #[must_use]
    pub fn equal_depth_read_only(format: Format) -> Self {
        Self {
            format,
            depth_write: false,
            depth_compare: CompareOp::GreaterOrEqual,
            stencil: None,
            bias: DepthBias::default(),
        }
    }
}

/// Multisampling state.
///
/// # Every sample is covered, and there is no knob to say otherwise
///
/// Vulkan's `pSampleMask`, D3D12's `SampleMask` and WebGPU's
/// `GPUMultisampleState.mask` all suppress individual samples per pipeline;
/// `MTLRenderPipelineDescriptor` has no counterpart at all, and Metal's only
/// related knob — `alphaToCoverageEnabled`, which this struct does carry —
/// *derives* coverage from the shader rather than masking it. A seam field one
/// parity backend cannot honour is a field whose meaning changes with the
/// backend, so there is none: every pipeline rasterises with all of its samples
/// covered, and the three backends that have a mask pass "all bits set"
/// explicitly. Coverage a caller wants to vary belongs in the shader, where
/// [`alpha_to_coverage`](Self::alpha_to_coverage) already puts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MultisampleState {
    /// Samples per pixel; `1` disables MSAA.
    pub samples: u32,
    /// Derive coverage from the fragment shader's alpha output.
    pub alpha_to_coverage: bool,
}

impl Default for MultisampleState {
    /// No multisampling. The engine antialiases with a resolve filter (FXAA or
    /// CMAA2), and MSAA is opt-in, never the default (`docs/rendering.md`).
    fn default() -> Self {
        Self {
            samples: 1,
            alpha_to_coverage: false,
        }
    }
}

/// A blend factor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlendFactor {
    /// `0`.
    Zero,
    /// `1`.
    One,
    /// Source colour.
    Src,
    /// `1 - source colour`.
    OneMinusSrc,
    /// Source alpha.
    SrcAlpha,
    /// `1 - source alpha`.
    OneMinusSrcAlpha,
    /// Destination colour.
    Dst,
    /// `1 - destination colour`.
    OneMinusDst,
    /// Destination alpha.
    DstAlpha,
    /// `1 - destination alpha`.
    OneMinusDstAlpha,
}

/// How blended terms combine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BlendOp {
    /// `src * src_factor + dst * dst_factor`.
    #[default]
    Add,
    /// `src * src_factor - dst * dst_factor`.
    Subtract,
    /// `dst * dst_factor - src * src_factor`.
    ReverseSubtract,
    /// Component-wise minimum; factors are ignored.
    Min,
    /// Component-wise maximum; factors are ignored.
    Max,
}

/// Blend state for one colour target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlendState {
    /// Colour source factor.
    pub color_src: BlendFactor,
    /// Colour destination factor.
    pub color_dst: BlendFactor,
    /// Colour combine operation.
    pub color_op: BlendOp,
    /// Alpha source factor.
    pub alpha_src: BlendFactor,
    /// Alpha destination factor.
    pub alpha_dst: BlendFactor,
    /// Alpha combine operation.
    pub alpha_op: BlendOp,
}

impl BlendState {
    /// Straight alpha blending: `src * a + dst * (1 - a)`.
    #[must_use]
    pub const fn alpha() -> Self {
        Self {
            color_src: BlendFactor::SrcAlpha,
            color_dst: BlendFactor::OneMinusSrcAlpha,
            color_op: BlendOp::Add,
            alpha_src: BlendFactor::One,
            alpha_dst: BlendFactor::OneMinusSrcAlpha,
            alpha_op: BlendOp::Add,
        }
    }

    /// Premultiplied alpha: `src + dst * (1 - a)`. The correct mode for
    /// composited UI and for particle atlases authored premultiplied.
    #[must_use]
    pub const fn premultiplied() -> Self {
        Self {
            color_src: BlendFactor::One,
            color_dst: BlendFactor::OneMinusSrcAlpha,
            color_op: BlendOp::Add,
            alpha_src: BlendFactor::One,
            alpha_dst: BlendFactor::OneMinusSrcAlpha,
            alpha_op: BlendOp::Add,
        }
    }

    /// Additive: `src + dst`.
    #[must_use]
    pub const fn additive() -> Self {
        Self {
            color_src: BlendFactor::One,
            color_dst: BlendFactor::One,
            color_op: BlendOp::Add,
            alpha_src: BlendFactor::One,
            alpha_dst: BlendFactor::One,
            alpha_op: BlendOp::Add,
        }
    }
}

bitflags::bitflags! {
    /// Which colour channels a target writes.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct ColorWrites: u32 {
        /// Red.
        const R = 1 << 0;
        /// Green.
        const G = 1 << 1;
        /// Blue.
        const B = 1 << 2;
        /// Alpha.
        const A = 1 << 3;
        /// All four.
        const ALL = Self::R.bits() | Self::G.bits() | Self::B.bits() | Self::A.bits();
    }
}

/// One colour attachment's pipeline state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorTargetState {
    /// Attachment format. For the engine's main pass this is
    /// [`Format::Rgba16Float`] — HDR.
    pub format: Format,
    /// Blend state; `None` disables blending.
    pub blend: Option<BlendState>,
    /// Channels written.
    pub write_mask: ColorWrites,
}

impl ColorTargetState {
    /// An opaque target with all channels written and no blending.
    #[must_use]
    pub const fn opaque(format: Format) -> Self {
        Self {
            format,
            blend: None,
            write_mask: ColorWrites::ALL,
        }
    }
}

/// The viewport transform.
///
/// # `depth` is a range, not a direction
///
/// [`Default`] keeps `depth_min: 0.0, depth_max: 1.0` even though the engine is
/// reversed-Z. Reversed depth is produced by the **projection matrix** (swap the
/// near and far terms, infinite far plane), *not* by setting `depth_min: 1.0,
/// depth_max: 0.0`. Flipping the viewport instead is a well-known trap: it
/// produces visually similar output while throwing away the entire precision
/// benefit, because the float depth buffer's dense exponent range near 0.0 ends
/// up mapped to the far plane again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Left edge in pixels.
    pub x: f32,
    /// Top edge in pixels.
    pub y: f32,
    /// Width in pixels.
    pub width: f32,
    /// Height in pixels.
    pub height: f32,
    /// Near end of the depth range. See the type docs before changing it.
    pub depth_min: f32,
    /// Far end of the depth range. See the type docs before changing it.
    pub depth_max: f32,
}

impl Viewport {
    /// A viewport covering a `width` × `height` target with the standard
    /// `0.0..=1.0` depth range.
    #[must_use]
    pub fn from_size(width: u32, height: u32) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            width: width as f32,
            height: height as f32,
            depth_min: 0.0,
            depth_max: 1.0,
        }
    }
}

impl Default for Viewport {
    fn default() -> Self {
        Self::from_size(0, 0)
    }
}
