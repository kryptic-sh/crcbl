// Texture format, aspect, dimension, and subresource-range translation.

/**
 * Every `crcbl_hal::Format` as WebGPU spells it, and the `GPUFeatureName` that
 * gates it where one does.
 *
 * Keyed by the names `gpu-stream.js` decodes a format code into — `gpu-reply.js`'s
 * `FORMAT` spelling, `RGBA8_UNORM` rather than the HAL's `Rgba8Unorm` — because
 * that is what arrives in a command.
 *
 * EVERY SEAM FORMAT HAS A WEBGPU NAME, AND ONE OF THEM IS INEXACT.
 * `D24_UNORM_S8_UINT` becomes `depth24plus-stencil8`, which is not the same
 * claim: WebGPU deleted `depth24unorm-stencil8` from the specification and what
 * is left promises *at least* 24 bits of unsigned-normalised depth beside 8 bits
 * of stencil, leaving the implementation free to back it with a 32-bit float.
 * It is taken rather than refused for {@link MEMORY_LOCATION_USAGE}'s
 * `HostUpload` reason — it widens what the caller gets rather than narrowing it,
 * so it can cost memory and never correctness — and the seam has no call that
 * could see the difference: there is no image mapping and no subresource layout
 * on it, so no caller can read the depth plane's bytes and find the layout it
 * did not expect.
 *
 * THE GATED ONES ARE THE TEN A DEVICE MAY NOT HAVE. `texture-compression-bc`
 * gates every BC format and `depth32float-stencil8` gates the one whose name it
 * shares; a device that did not enable the feature cannot use the format, and
 * {@link webgpuTextureFormatFor} is where that is decided.
 *
 * `R11G11B10_FLOAT` is `rg11b10ufloat` and is deliberately **not** listed as
 * gated. The format itself is core; `rg11b10ufloat-renderable` is a feature
 * about using it as a *render attachment*, which is a property of the usage
 * rather than of the format, and refusing every such image would refuse the
 * sampled ones a core device can make perfectly well. A render attachment a
 * device cannot render to is refused by the browser, which is where a
 * usage-dependent rule belongs.
 *
 * THE DEPTH ROWS ALSO CARRY WHICH PLANES THEY HAVE, because
 * {@link attachmentPlanesFor} needs that and nothing else in this file knows it.
 * A colour row carries neither flag and answers "no depth, no stencil", which is
 * what a colour format is for the attachment rule. It lives on the rows rather
 * than in a second table keyed by `GPUTextureFormat` name so there is one place
 * that says which seam formats are depth formats — two would be free to drift.
 *
 * `storage` IS THE THIRD SUCH FLAG, and it rides here for the same reason: it
 * says whether {@link webgpuBindingLayoutFor} may put the format in a
 * `GPUStorageTextureBindingLayout`. **Seven of the twenty-nine may.** WebGPU's
 * storage-binding list is short and this seam meets it in exactly `rgba8unorm`,
 * `rgba16float`, `r32float`, `rg32float`, `rgba32float`, `r32uint` and
 * `rg32uint`; the specification's remaining storage formats — the snorm, sint
 * and uint widths, and `rgba32sint` — have no seam spelling to reach them from.
 *
 * WHAT IS REFUSED, AND IT IS NOT AN OVERSIGHT. Every sRGB row: a storage write
 * has no encode step, so the specification allows no `-srgb` format as a storage
 * texture at all. Every depth and stencil row, and every BC row, for the same
 * flat reason — neither is in the list. `bgra8unorm` is the one that is only
 * *nearly* allowed: WebGPU gates it behind the `bgra8unorm-storage` feature,
 * which {@link FEATURE_MAP} does not carry because `crcbl_hal::Features` has no
 * bit for it, so no device this replayer opens has ever enabled it and a row
 * claiming it would promise a layout every such device refuses. The narrower
 * formats — `r8unorm`, `rg8unorm`, `r16float`, `rg16float`, `rgb10a2unorm`,
 * `rg11b10ufloat` — are storage only under the `texture-formats-tier1` feature,
 * which is the same story with a different name.
 */
export const TEXTURE_FORMAT = Object.freeze({
  R8_UNORM: { name: 'r8unorm' },
  RG8_UNORM: { name: 'rg8unorm' },
  RGBA8_UNORM: { name: 'rgba8unorm', storage: true },
  RGBA8_UNORM_SRGB: { name: 'rgba8unorm-srgb' },
  BGRA8_UNORM: { name: 'bgra8unorm' },
  BGRA8_UNORM_SRGB: { name: 'bgra8unorm-srgb' },
  RGB10A2_UNORM: { name: 'rgb10a2unorm' },
  R11G11B10_FLOAT: { name: 'rg11b10ufloat' },
  R16_FLOAT: { name: 'r16float' },
  RG16_FLOAT: { name: 'rg16float' },
  RGBA16_FLOAT: { name: 'rgba16float', storage: true },
  R32_FLOAT: { name: 'r32float', storage: true },
  RG32_FLOAT: { name: 'rg32float', storage: true },
  RGBA32_FLOAT: { name: 'rgba32float', storage: true },
  R32_UINT: { name: 'r32uint', storage: true },
  RG32_UINT: { name: 'rg32uint', storage: true },
  D32_FLOAT: { name: 'depth32float', depth: true },
  D32_FLOAT_S8_UINT: {
    name: 'depth32float-stencil8',
    feature: 'depth32float-stencil8',
    depth: true,
    stencil: true,
  },
  D24_UNORM_S8_UINT: {
    name: 'depth24plus-stencil8',
    depth: true,
    stencil: true,
  },
  D16_UNORM: { name: 'depth16unorm', depth: true },
  BC1_RGBA_UNORM: { name: 'bc1-rgba-unorm', feature: 'texture-compression-bc' },
  BC1_RGBA_UNORM_SRGB: {
    name: 'bc1-rgba-unorm-srgb',
    feature: 'texture-compression-bc',
  },
  BC3_RGBA_UNORM: { name: 'bc3-rgba-unorm', feature: 'texture-compression-bc' },
  BC3_RGBA_UNORM_SRGB: {
    name: 'bc3-rgba-unorm-srgb',
    feature: 'texture-compression-bc',
  },
  BC4_R_UNORM: { name: 'bc4-r-unorm', feature: 'texture-compression-bc' },
  BC5_RG_UNORM: { name: 'bc5-rg-unorm', feature: 'texture-compression-bc' },
  BC6H_RGB_UFLOAT: {
    name: 'bc6h-rgb-ufloat',
    feature: 'texture-compression-bc',
  },
  BC7_RGBA_UNORM: { name: 'bc7-rgba-unorm', feature: 'texture-compression-bc' },
  BC7_RGBA_UNORM_SRGB: {
    name: 'bc7-rgba-unorm-srgb',
    feature: 'texture-compression-bc',
  },
});

/**
 * The `GPUTextureFormat` a decoded `Format` names on **this device**, or why it
 * names none.
 *
 * THE DEVICE'S FEATURES AND NOT THE ADAPTER'S, for `halFeaturesFor`'s reason
 * with a consequence one step sharper: a device reports what was actually
 * granted, so an adapter that *could* have given `texture-compression-bc` to a
 * device nobody asked for it for says nothing about whether this texture can be
 * created.
 *
 * **REFUSED HERE RATHER THAN LEFT TO THE BROWSER**, which is the decision this
 * function exists to make, and it is the shape `#createBuffer` already set for
 * `BufferUsage::DEVICE_ADDRESS` rather than a new one. The difference between
 * the two cases is worth stating: that flag has no WebGPU spelling *at all*,
 * while these formats have one this device may not use — so this is not "WebGPU
 * cannot express it" but "the device this stream opened cannot". Both are
 * refused for the same reason, which is what happens to the handle otherwise.
 * WebGPU answers an unusable format with a `GPUTexture` object and a validation
 * error a turn of the event loop later, so passing it on would file an *invalid*
 * texture under the handle and every command naming it afterwards would fail
 * again, one error per use, none of them naming the creation that was wrong.
 * Refusing leaves the slot empty and produces exactly one error, at the command
 * that asked, naming the format and the feature.
 *
 * A format with no row at all is the third case and is a different fault: this
 * file and `gpu-reply.js`'s `FORMAT` table having drifted. It is refused too,
 * because a nearby format is a colour-space or precision bug nothing downstream
 * could attribute.
 *
 * @param {string} format A `crcbl_hal::Format` name, as `gpu-stream.js` decodes
 *   it.
 * @param {ReadonlySet<string> | undefined} features The **device's** own
 *   `features`.
 * @returns {{ name: string | null, reason: string | null }} `reason` is a phrase
 *   for the message a person reads, and is `null` exactly when `name` is not.
 */
export function webgpuTextureFormatFor(format, features) {
  const row = TEXTURE_FORMAT[format];
  if (row === undefined) {
    return {
      name: null,
      reason: `asks for Format::${format}, which this backend has no GPUTextureFormat for`,
    };
  }
  if (row.feature !== undefined && !features?.has(row.feature)) {
    return {
      name: null,
      reason:
        `asks for Format::${format}, which WebGPU spells ${row.name} and gates ` +
        `behind the ${row.feature} feature this device did not enable`,
    };
  }
  return { name: row.name, reason: null };
}

/**
 * The `GPUTextureAspect` a decoded `ImageAspect` names, or why it names none.
 *
 * A BITFLAGS SET MEETING A THREE-VALUED ENUM, which is the whole of this
 * translation. `crcbl_hal::ImageAspect` can spell eight combinations and
 * `GPUTextureAspect` has three words, so four of the eight have no spelling and
 * two of them share one:
 *
 *   * `COLOR` alone is `'all'`. A colour format has one plane, and `'all'` is
 *     the only aspect WebGPU accepts for it.
 *   * `DEPTH | STENCIL` is `'all'` too, **and that is not a collision**: the
 *     texture's format already says which planes exist, so `'all'` means "the
 *     colour plane" on a colour format and "both planes" on a depth-stencil one.
 *     The seam's two values carry the same information the format does — which
 *     is what `ImageAspect::of` is — so nothing is lost.
 *   * `DEPTH` alone is `'depth-only'` and `STENCIL` alone is `'stencil-only'`,
 *     the two views WGSL needs to sample a depth-stencil image at all.
 *   * Everything else — the empty set, and any combination pairing `COLOR` with
 *     a depth or stencil plane — is refused. WebGPU has no word for "the colour
 *     plane beside the depth one", and no format on this seam has both.
 *
 * @param {readonly string[]} aspect `crcbl_hal::ImageAspect` flag names, as
 *   `gpu-stream.js` decodes them.
 * @returns {{ aspect: string | null, reason: string | null }}
 */
export function webgpuTextureAspectFor(aspect) {
  const color = aspect.includes('COLOR');
  const depth = aspect.includes('DEPTH');
  const stencil = aspect.includes('STENCIL');
  if (color && !depth && !stencil) return { aspect: 'all', reason: null };
  if (!color && depth && stencil) return { aspect: 'all', reason: null };
  if (!color && depth && !stencil)
    return { aspect: 'depth-only', reason: null };
  if (!color && !depth && stencil)
    return { aspect: 'stencil-only', reason: null };
  return {
    aspect: null,
    reason:
      `names aspect ${aspect.length === 0 ? '(none)' : aspect.join(' | ')}, ` +
      "which is no GPUTextureAspect: WebGPU has 'all', 'depth-only' and " +
      "'stencil-only' and no way to spell a colour plane beside a depth or " +
      'stencil one, or no plane at all',
  };
}

/**
 * Which planes a view of `format` restricted to `aspect` presents to a render
 * pass — the two facts WebGPU decides a depth-stencil attachment's load and
 * store ops by.
 *
 * **A PLANE THE ATTACHMENT DOES NOT HAVE MUST HAVE ITS OPS ABSENT**, not set to
 * some harmless-looking value, and a plane it does have must have both unless
 * that plane is read-only. WebGPU rejects the whole `finish()` otherwise — not
 * the pass, the command buffer — so a `stencilLoadOp` on a `depth32float`
 * attachment costs every command in the frame, including the ones nowhere near
 * it. `crcbl_hal::DepthStencilAttachment` carries all four ops whatever the
 * format, because a HAL that names `Format::D32Float` has already said which
 * planes exist; this is where that gets put back together.
 *
 * IT TAKES THE ASPECT AS WELL AS THE FORMAT because the view narrows the
 * format: a `'depth-only'` view of `depth24plus-stencil8` is an attachment with
 * no stencil plane, exactly as a `depth32float` one is, and answering from the
 * format alone would set stencil ops on it.
 *
 * Neither fact survives into the `GPUTextureView` — WebGPU puts no `format` or
 * `aspect` on a view object — so a caller that wants this must ask while it
 * still has the descriptor, which is what {@link Replayer} does at creation.
 *
 * A format with no row answers no planes. That is a refusal
 * {@link webgpuTextureFormatFor} has already made by the time any view exists,
 * so it is unreachable through a created view rather than a case with a
 * meaningful answer.
 *
 * @param {string} format A `crcbl_hal::Format` name, as `gpu-stream.js` decodes
 *   it.
 * @param {string} aspect The `GPUTextureAspect` the view was created with, as
 *   {@link webgpuTextureAspectFor} answers one.
 * @returns {{ depth: boolean, stencil: boolean }}
 */
export function attachmentPlanesFor(format, aspect) {
  const row = TEXTURE_FORMAT[format];
  return {
    depth: (row?.depth ?? false) && aspect !== 'stencil-only',
    stencil: (row?.stencil ?? false) && aspect !== 'depth-only',
  };
}

/**
 * `crcbl_hal::ImageType` as `GPUTextureDescriptor.dimension`.
 *
 * One to one, and the *other* half of the pair is where the care goes:
 * `Extent3d::depth_or_layers` is the depth for `D3` and the array-layer count
 * otherwise, and `GPUExtent3D.depthOrArrayLayers` is defined with exactly that
 * rule — the depth of a `'3d'` texture, the layer count of a `'1d'` or `'2d'`
 * one. **So the pass-through is a real translation and not a coincidence**: both
 * vocabularies fold the same two meanings into one number and split them on the
 * same field, which is why the byte that says which is the one
 * `image_type_from_code` refuses to guess at.
 *
 * The two rules differ in one place, and it is a narrowing rather than a
 * disagreement: WebGPU permits no array layers on a `'1d'` texture at all, so a
 * `D1` image asking for more than one is refused by the browser. Nothing here
 * refuses it, because that is a device rule about a descriptor rather than
 * something this seam cannot express — the same judgement `#createBuffer` makes
 * about a size the device will not allocate.
 */
export const TEXTURE_DIMENSION = Object.freeze({
  D1: '1d',
  D2: '2d',
  D3: '3d',
});

/**
 * `crcbl_hal::ImageViewType` as `GPUTextureViewDescriptor.dimension`.
 *
 * One to one again, and this time WebGPU has every one of the six — including
 * the two pairs `image_view_type_from_code` warns about, which is what makes a
 * decoder that folded one into its neighbour produce a *valid* view of the wrong
 * shape rather than a refusal.
 *
 * **THE LAYER COUNT IS PART OF THE DIMENSION HERE**, which is why this table is
 * never read without {@link Replayer#createImageView} resolving the range beside
 * it. WebGPU validates `arrayLayerCount` against the dimension: exactly `1` for
 * `'1d'`, `'2d'` and `'3d'`, exactly `6` for `'cube'`, and a multiple of `6` for
 * `'cube-array'`. A range that disagrees is refused by the browser — and the
 * defaults it applies when the count is absent are dimension-aware in the same
 * way, which is the reason `ImageSubresourceRange::ALL` must reach it as an
 * absence. See {@link subresourceCount}.
 */
export const VIEW_DIMENSION = Object.freeze({
  D1: '1d',
  D2: '2d',
  D2Array: '2d-array',
  Cube: 'cube',
  CubeArray: 'cube-array',
  D3: '3d',
});

/**
 * `ImageSubresourceRange::ALL`, which is `u32::MAX` on the wire.
 *
 * `docs/browser.md` fixes the rule this is half of: a sentinel
 * meaning "all of it" crosses verbatim, because resolving one is answering a
 * question only the replayer has the information to answer.
 */
const SUBRESOURCE_ALL = 0xffff_ffff;

/**
 * A `mip_count` or `layer_count` as `GPUTextureViewDescriptor` wants it.
 *
 * **THE SENTINEL BECOMES AN ABSENCE, WHICH IS HOW WEBGPU SPELLS "THE REST".**
 * The wire carries {@link SUBRESOURCE_ALL} and this is the one place with enough
 * information to resolve it — and the resolution is not a subtraction. Passing
 * `4294967295` on would be refused outright, and computing
 * `texture.mipLevelCount - baseMipLevel` here would be right for the mip count
 * and wrong for the layers: WebGPU's default for an absent `arrayLayerCount`
 * depends on the view's *dimension*, and is `6` for a `'cube'` and `1` for a
 * `'2d'` however many layers the texture has. Omitting the member is what gets
 * every one of those, and it is the only thing that does.
 *
 * @param {number} count
 * @returns {number | undefined} `undefined` for the sentinel, which is what a
 *   caller spreads into a descriptor as an absent member.
 */
export function subresourceCount(count) {
  return count === SUBRESOURCE_ALL ? undefined : count;
}
