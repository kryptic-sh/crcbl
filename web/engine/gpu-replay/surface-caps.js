// Canvas surface formats, alpha modes, and capability queries.

import {
  COMPOSITE_ALPHA,
  FORMAT,
  PRESENT_MODE,
  SURFACE_CAPS_FAILURE,
} from '../gpu-reply.js';
import { SurfaceCapsError } from './errors.js';

/**
 * The sentinel a `CreateOffscreenSurface` files under its handle, where a
 * `CreateSurface` files a `GPUCanvasContext`.
 *
 * An offscreen surface has no context to resolve — it names no canvas — so its
 * slot holds this shared marker rather than per-surface state: the ring that
 * replaces `getCurrentTexture()` is sized and allocated at swapchain creation,
 * not here, so there is nothing per-surface to keep. A frozen object rather than
 * a boolean so a lookup that returns it is unambiguous against a real context,
 * which never carries an `offscreen` property.
 */
export const OFFSCREEN_SURFACE = Object.freeze({ offscreen: true });

/**
 * The formats a `GPUCanvasContext` may be configured with, and their seam codes.
 *
 * THE SPECIFICATION'S SET, not this browser's, because there is no query for the
 * latter: `getPreferredCanvasFormat()` answers exactly one of these two and
 * nothing anywhere reports the rest. Both are required of every WebGPU
 * implementation — a canvas configured with either is valid by the specification
 * — so listing both is a fact rather than a guess, and it is the same kind of
 * fact as `MAX_SAMPLE_COUNT` in `limits.js`.
 *
 * `rgba16float` IS DELIBERATELY ABSENT. It is a supported context format in the
 * current specification and was not always one, and nothing a browser reports
 * distinguishes an implementation that takes it from one that does not. A
 * `SurfaceCaps::formats` entry is a promise that a swapchain can be created with
 * it, so an entry that might be refused at `configure()` is worse than a shorter
 * list: the caller has no way to find out which it was.
 *
 * EACH ROW ALSO CARRIES ITS `-srgb` COUNTERPART, AND THAT IS WHAT KEEPS THE
 * BROWSER BUILD FROM BEING DARK. `GPUCanvasContext.configure` refuses an `-srgb`
 * format outright, so a canvas is *configured* linear and always will be — but
 * `GPUCanvasConfiguration.viewFormats` exists exactly so the frames it hands
 * back can be viewed through the sRGB counterpart of the same bytes, and the two
 * differ in nothing else. Every pass above the seam writes display-referred
 * values and leaves the encode to the hardware, so a linear *view* skips the
 * encode and the whole frame presents a transfer function too dark.
 * {@link surfaceCapsFor} offers the counterparts and
 * {@link Replayer#configureSwapchain} is what makes the offer good.
 */
const CANVAS_FORMAT = Object.freeze({
  bgra8unorm: {
    code: FORMAT.BGRA8_UNORM,
    srgb: 'bgra8unorm-srgb',
    srgbCode: FORMAT.BGRA8_UNORM_SRGB,
  },
  rgba8unorm: {
    code: FORMAT.RGBA8_UNORM,
    srgb: 'rgba8unorm-srgb',
    srgbCode: FORMAT.RGBA8_UNORM_SRGB,
  },
});

/**
 * The `GPUCanvasConfiguration.format` each canvas sRGB view format is a view of.
 *
 * Derived from {@link CANVAS_FORMAT} rather than written out a second time: a
 * hand-kept reverse table is one edit away from naming the wrong base format,
 * and a canvas configured `rgba8unorm` and viewed `bgra8unorm-srgb` swaps the
 * red and blue channels of every frame with no error anywhere.
 */
export const CANVAS_BASE_FORMAT = Object.freeze(
  Object.fromEntries(
    Object.entries(CANVAS_FORMAT).map(([base, row]) => [row.srgb, base])
  )
);

/**
 * The `GPUCanvasAlphaMode` a decoded `CompositeAlpha` names, or why it names
 * none.
 *
 * TWO OF THE SEAM'S FOUR HAVE A CANVAS SPELLING AND TWO DO NOT. `GPUCanvasContext`
 * offers only `'opaque'` and `'premultiplied'`, which is exactly the pair
 * `surfaceCapsFor` reports a canvas surface accepts — so `Opaque` and
 * `PreMultiplied` map, and `PostMultiplied` and `Inherit` are refused *by name*
 * rather than folded onto the nearest legal value. A silent fold would composite
 * the canvas differently from what was asked with nothing reporting it, the same
 * class of quiet wrong this file refuses everywhere else; and the caller was
 * promised only the two `SurfaceCaps` listed, so a swapchain asking for either of
 * the other two is a far-side bug that has to surface.
 *
 * The decoded name is the reply direction's spelling (`PRE_MULTIPLIED`), because
 * `gpu-stream.js` inverts `gpu-reply.js`'s `COMPOSITE_ALPHA` table to read it.
 *
 * @param {string} compositeAlpha A `crcbl_hal::CompositeAlpha` code's name.
 * @returns {{ mode: string | null, reason: string | null }} `reason` is a phrase
 *   for the message a person reads, and is `null` exactly when `mode` is not.
 */
export function webgpuAlphaModeFor(compositeAlpha) {
  const mode = ALPHA_MODE[compositeAlpha];
  if (mode === undefined) {
    return {
      mode: null,
      reason:
        `asks for CompositeAlpha::${compositeAlpha}, which a GPUCanvasContext has no ` +
        'alphaMode for — a browser canvas offers only opaque and premultiplied',
    };
  }
  return { mode, reason: null };
}

/**
 * `crcbl_hal::CompositeAlpha` code names to the `GPUCanvasAlphaMode` strings, for
 * the two a canvas can express. Keyed by the reply direction's spelling, which is
 * how {@link webgpuAlphaModeFor}'s argument arrives; `POST_MULTIPLIED` and
 * `INHERIT` are absent on purpose, so a lookup answers `undefined` and the
 * swapchain is refused.
 */
const ALPHA_MODE = Object.freeze({
  OPAQUE: 'opaque',
  PRE_MULTIPLIED: 'premultiplied',
});

/**
 * The image count a WebGPU canvas offers, as a range of exactly one.
 *
 * `crcbl_hal::SurfaceCaps` records the decision this implements: the fields are
 * WSI vocabulary and stay, and "a WebGPU backend reports the range its platform
 * actually offers (`2..=2` for a WebGPU canvas, which has one implicit ring)".
 * WebGPU exposes no swapchain image count at all, so this is not a number read
 * off anything — it is the statement that there is exactly one configuration
 * available and a caller's clamp has nothing to choose between. A wider range
 * would offer a knob that does not exist.
 */
const CANVAS_IMAGE_COUNT = 2;

/**
 * What a canvas surface will accept, in the seam's vocabulary.
 *
 * FIELD BY FIELD, BECAUSE ONLY ONE OF THEM IS SOMETHING THE BROWSER SAYS:
 *
 *   * `formats` — `getPreferredCanvasFormat()` answers one format, and its
 *     **sRGB counterpart** is the one to put first. `preferred_format()` takes
 *     the first sRGB entry and falls through to the first entry of all when
 *     there is none, so leading with the counterpart is what hands the engine a
 *     display-referred target: every pass above the seam writes display-referred
 *     values and leaves the encode to the hardware, and a linear one skips the
 *     encode and presents a transfer function too dark. The counterpart is not a
 *     format a canvas can be *configured* with — no `-srgb` one is — and it does
 *     not have to be: {@link Replayer#configureSwapchain} configures the base
 *     format and reaches it through `viewFormats`, so the browser's own
 *     preference is still what the canvas is configured with and there is still
 *     no full-canvas copy per present. The two linear formats follow, because a
 *     canvas can be configured with either and they stay askable; within each
 *     pair the browser's preference leads, for the same "no extra copy" reason
 *     the ordering has always carried.
 *   * `presentModes` — `[FIFO]`, and WebGPU has **no present-mode concept at
 *     all**. This is not a gap filled with a plausible value: a canvas presents
 *     at the `requestAnimationFrame` boundary in lockstep with the display,
 *     which is what `Fifo` describes, and `SurfaceCaps` promises `Fifo` is
 *     always present. Reporting `Mailbox` or `Immediate` would offer a caller a
 *     mode that cannot be selected and would silently be `Fifo` anyway.
 *   * `compositeAlpha` — `GPUCanvasConfiguration.alphaMode` is `'opaque'` or
 *     `'premultiplied'` and those are the two reported, in that order because
 *     `'opaque'` is WebGPU's default and `CompositeAlpha::Opaque` is the
 *     engine's. `PostMultiplied` and `Inherit` have no WebGPU spelling and are
 *     never offered.
 *   * `minImageCount` / `maxImageCount` — see {@link CANVAS_IMAGE_COUNT}. WebGPU
 *     has no image count; this says there is one configuration, not that a ring
 *     of two was measured.
 *   * `currentExtent` — `null`, **and this is a field with no honest answer
 *     here.** WebGPU has no `currentExtent` query. The canvas has `width` and
 *     `height`, and they are the wrong thing twice over: the seam documents this
 *     field as what the *surface* believes, "a cross-check, never the source of
 *     truth", against the shell's own size — and a canvas's size is a number the
 *     page itself set. Answering with it would hand the shell its own request
 *     back as independent confirmation, which is the one thing a cross-check
 *     must never be. Wayland reports nothing here for the same reason and the
 *     seam already spells `None` as the answer for it.
 *
 * @param {GPU} gpu The `navigator.gpu` to ask.
 * @returns {Parameters<ReplyWriter['surfaceCaps']>[0]}
 * @throws {SurfaceCapsError} If the browser names a canvas format this seam has
 *   no `crcbl_hal::Format` for — which is a query that failed, not a surface
 *   that supports nothing.
 */
export function surfaceCapsFor(gpu) {
  const preferred = gpu.getPreferredCanvasFormat();
  const preferredRow = CANVAS_FORMAT[preferred];
  if (preferredRow === undefined) {
    throw new SurfaceCapsError(
      SURFACE_CAPS_FAILURE.BACKEND,
      `getPreferredCanvasFormat() answered ${JSON.stringify(preferred)}, ` +
        'which is not a canvas format this seam has a Format for'
    );
  }
  const rest = Object.entries(CANVAS_FORMAT)
    .filter(([name]) => name !== preferred)
    .map(([, row]) => row);
  return {
    formats: [
      // sRGB first — see the doc above: `preferred_format()` takes the first
      // sRGB entry, and this is the one the browser's own base format is viewed
      // through.
      preferredRow.srgbCode,
      ...rest.map((row) => row.srgbCode),
      preferredRow.code,
      ...rest.map((row) => row.code),
    ],
    presentModes: [PRESENT_MODE.FIFO],
    compositeAlpha: [COMPOSITE_ALPHA.OPAQUE, COMPOSITE_ALPHA.PRE_MULTIPLIED],
    minImageCount: CANVAS_IMAGE_COUNT,
    maxImageCount: CANVAS_IMAGE_COUNT,
    currentExtent: null,
  };
}
