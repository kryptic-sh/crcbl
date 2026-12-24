// Bind-group layout and shader-stage translation.

import { TEXTURE_FORMAT, VIEW_DIMENSION } from './format.js';

// ─────────────────────────────────────────────────────────────────────────────
// A bind-group layout's vocabulary, in WebGPU's
// ─────────────────────────────────────────────────────────────────────────────
//
// THE TRANSLATION WITH THE MOST THE FAR SIDE CANNOT SAY, and the first where
// what a field means is *which member exists* rather than what a member holds.
// `crcbl_hal::BindGroupLayoutEntry` has five fields and
// `GPUBindGroupLayoutEntry` has `binding`, `visibility` and exactly one of
// `buffer`, `sampler`, `texture`, `storageTexture` or `externalTexture` — so
// three of the seam's five fields land somewhere WebGPU has no room for at all:
//
//   * `count` — WebGPU CORE HAS NO BINDING ARRAYS. There is no `count` member on
//     a layout entry, and no `GPUBindGroup` syntax for filling one. Every count
//     but `1` is refused by {@link Replayer#createBindGroupLayout}, the
//     `u32::MAX` sentinel loudest of all.
//   * `flags` — all three `BindingFlags` require
//     `Features::DESCRIPTOR_INDEXING`, which this backend never reports because
//     WebGPU has no bindless model. Any flag at all is refused.
//   * `visibility` — three of the seam's five `ShaderStages` have a
//     `GPUShaderStage` bit; `MESH` and `TASK` have none, because WebGPU has no
//     mesh pipeline. Refused rather than dropped, which is the `PRESENT` usage
//     bit's decision applied to a stage.
//
// EACH OF THOSE IS A REFUSAL AND NOT A NARROWING, and the `count` one is the
// case worth stating on its own: silently accepting a bindless declaration and
// creating a single-descriptor binding would be the worst outcome available,
// because every later write to slot 1 upward would target a descriptor that does
// not exist and the browser would name the *bind group* rather than the layout
// that was wrong.
//
// WHAT THIS FILE DOES NOT CHECK, stated here so nobody assumes it does.
// `BindGroupLayoutDesc::check_entries` in `crcbl-hal` enforces the seam's own
// rules — a zero `count`, a binding number declared twice, the `VARIABLE_COUNT`
// ordering, the bindless ceiling, a stage the device has not got — and **this
// replayer cannot call it**: it has no `DeviceCaps` and no `crcbl-hal`. So the
// division is:
//
//   * The **ordering rule** — a `VARIABLE_COUNT` entry must be both last in the
//     slice and highest-numbered — is not re-checked here, and needs no
//     re-check, because `VARIABLE_COUNT` is refused outright above: no layout
//     carrying it ever reaches `createBindGroupLayout`, so there is no position
//     left to get wrong. What this file *does* keep is the order itself —
//     `gpu-stream.js` decodes the entries in slice order and the loop below
//     preserves it — because the encoder's caller is entitled to have run
//     `check_entries` against the list it wrote.
//   * **Duplicate binding numbers** are left to the browser, deliberately.
//     WebGPU validates them itself and reports on `uncapturederror`, which is
//     the same queue `Device::take_error` drains, so the refusal is real and
//     lands where a person will read it. Re-checking here would duplicate a rule
//     that is already enforced twice — by `check_entries` before the encode and
//     by the browser after the replay — and a third copy is a third thing to
//     drift.
//
// AND WHAT COMES BACK REPORTS ITS LABEL AND NOTHING ELSE, exactly as a
// `GPUSampler` does: a `GPUBindGroupLayout` exposes no entries, no bindings and
// no visibility. So every decision here is one no inspection of the result can
// check afterwards, and the two things that can are the browser refusing the
// descriptor on the device's error channel and `web/tools/gpu-replay.mjs`
// reading the descriptor this file built before it is handed over.

/**
 * The `GPUShaderStage` bits, from the WebGPU specification.
 *
 * Written out rather than read off the global, because this file is driven under
 * node where there is no `GPUShaderStage` at all — {@link GPU_BUFFER_USAGE}'s
 * reason exactly, and `browser-e2e.mjs` is what holds these three against a real
 * browser's own namespace object.
 */
const GPU_SHADER_STAGE = Object.freeze({
  VERTEX: 0x1,
  FRAGMENT: 0x2,
  COMPUTE: 0x4,
});

/**
 * Every `crcbl_hal::ShaderStages` flag with a `GPUShaderStage` bit behind it.
 *
 * TWO OF THE FIVE ARE MISSING AND ARE REFUSED RATHER THAN DROPPED. `MESH` and
 * `TASK` are stages WebGPU does not have — there is no mesh pipeline, and
 * `crcbl_hal::MeshPipelineDesc` has no WebGPU counterpart to be visible to — so
 * a binding declared visible to one of them cannot be built here at all. Dropping
 * the bit would produce a layout narrower than the caller asked for, and a
 * narrower layout does not fail at creation: it fails at the draw, as a shader
 * reading a binding the pipeline layout says it may not see.
 */
const SHADER_STAGE_MAP = Object.freeze({
  VERTEX: GPU_SHADER_STAGE.VERTEX,
  FRAGMENT: GPU_SHADER_STAGE.FRAGMENT,
  COMPUTE: GPU_SHADER_STAGE.COMPUTE,
});

/**
 * The `GPUShaderStageFlags` word a decoded `visibility` amounts to, and whatever
 * in it WebGPU has no bit for.
 *
 * {@link webgpuTextureUsageFor}'s twin, in shape and in what `unsatisfiable`
 * means: seam names rather than a word, because it is for a message a person
 * reads, and empty for every visibility this backend can honour.
 *
 * @param {readonly string[]} visibility `crcbl_hal::ShaderStages` flag names, as
 *   `gpu-stream.js` decodes them.
 * @returns {{ bits: number, unsatisfiable: string[] }}
 */
export function webgpuShaderStageFor(visibility) {
  let bits = 0;
  const unsatisfiable = [];
  for (const name of visibility) {
    const bit = SHADER_STAGE_MAP[name];
    if (bit === undefined) unsatisfiable.push(`ShaderStages::${name}`);
    else bits |= bit;
  }
  return { bits, unsatisfiable };
}

/**
 * `crcbl_hal::SampleType` as `GPUTextureBindingLayout.sampleType`.
 *
 * `Float` is `'float'` — filterable — because that is what the variant means:
 * `SampleType`'s own docs call it "ordinary filterable colour texels".
 * `UnfilterableFloat` is `'unfilterable-float'`, and it is the row a
 * `rg32float` view needs: without the `float32-filterable` feature — which
 * `FEATURE_MAP` in `features.js` does not request — such a view is refused against a
 * `'float'` slot however the shader reads it. `Depth` is `'depth'`: a
 * depth-format view is bindable only through a slot that says `'depth'`, and a
 * comparison sampler is bindable only beside one.
 *
 * WebGPU's other two — `'sint'` and `'uint'` — have no seam variant, which is
 * `SampleType`'s own decision rather than a gap here: "integer and multisampled
 * sampled images are things no shader in this engine declares, and a variant
 * nothing constructs is a variant no backend's mapping was ever checked
 * against."
 */
const SAMPLE_TYPE = Object.freeze({
  Float: 'float',
  Depth: 'depth',
  UnfilterableFloat: 'unfilterable-float',
});

/**
 * The `GPUStorageTextureAccess` a `BindingKind::StorageImage`'s `read_only`
 * names.
 *
 * **A `bool` meeting a three-valued enum, and the missing value is the one the
 * seam arguably means.** WebGPU spells the access `'write-only'`, `'read-only'`
 * or `'read-write'`; the seam carries one flag, so `read_only: true` is
 * `'read-only'` and `false` is `'write-only'`. `'read-write'` is unreachable
 * from here, and that is a deliberate narrowing rather than an oversight, so say
 * what it costs: `crcbl_hal::BindingKind::StorageImage` calls itself "a
 * read/write storage image", so a `false` permits a shader that reads as well as
 * writes, and this maps it to a layout that permits only writing.
 *
 * It is the safe direction of the two. WebGPU allows `'read-write'` on a much
 * shorter format list than the storage list itself — `r32uint`, `r32sint` and
 * `r32float` in core — so mapping `false` to it would refuse the `rgba8unorm`
 * and `rgba16float` layouts this seam actually asks for. What the narrowing
 * costs instead is a *loud* failure and never a silent one: a WGSL module that
 * reads through a `write` binding is rejected at pipeline creation naming the
 * binding, so nothing reads garbage. Widening it means a second seam field
 * distinguishing "writes" from "reads and writes", which nothing declares yet.
 *
 * Keyed by the two booleans as strings, so a value that is neither is
 * `undefined` rather than falling through to whichever member `false` indexes.
 */
const STORAGE_TEXTURE_ACCESS = Object.freeze({
  true: 'read-only',
  false: 'write-only',
});

/**
 * The `GPUTextureViewDimension`s a storage texture may not be.
 *
 * WebGPU validates a `GPUStorageTextureBindingLayout` by rejecting `'cube'` and
 * `'cube-array'` outright — a cube face is addressed through a sampler's
 * direction vector, and a storage write takes integer texel coordinates — while
 * accepting the other four. Refused here by name for
 * {@link webgpuTextureFormatFor}'s reason: the browser answers a bad layout with
 * an object and a validation error a turn of the event loop later, so passing it
 * on files an invalid layout under the handle and every bind group made against
 * it fails again, none of them naming the layout that was wrong.
 */
const STORAGE_TEXTURE_FORBIDDEN_DIMENSIONS = Object.freeze([
  'cube',
  'cube-array',
]);

/**
 * The `count` that means "as many descriptors as this device can", which is
 * `u32::MAX` on the wire.
 *
 * `BindGroupLayoutEntry::count` documents it as the value the portable bindless
 * declaration is written with, because a caller cannot know a device's ceiling
 * before it opens one, and every backend resolves it through `resolved_count`.
 * **This backend resolves it to a refusal**, which is a resolution and not an
 * omission: WebGPU has no binding arrays, so there is no number it could become.
 */
export const BINDING_COUNT_DEVICE_MAX = 0xffff_ffff;

/**
 * `BindingResource::WHOLE_BUFFER`, which is `u64::MAX` on the wire.
 *
 * **THE SENTINEL BECOMES AN ABSENCE, AND THIS TIME THAT IS THE RIGHT
 * RESOLUTION** — the opposite of `lod_max`, which is why the rule
 * `docs/browser.md` sets is that the *encoder* never resolves and
 * the replayer works it out per field. WebGPU's absent `GPUBufferBinding.size`
 * means "to the end of the buffer", which is exactly what `WHOLE_BUFFER` means,
 * so omitting the member is the faithful translation. `lodMaxClamp` absent means
 * a *number* rather than "the rest", so there the sentinel had to be written out;
 * here writing `18446744073709551615` out would be refused by the browser
 * outright. A `BigInt` because it is a `u64` and a `Number` would round it.
 */
export const BUFFER_BINDING_WHOLE = 0xffff_ffff_ffff_ffffn;

/**
 * The largest byte offset or size a `GPUSize64` carries exactly.
 *
 * A buffer binding's `offset` and `size` are `u64` on the wire and
 * `GPUSize64`s — JavaScript numbers — in WebGPU, so a value past this would be
 * passed on rounded, binding a range nobody asked for. Refused with the number
 * written out, which is `#createBuffer`'s judgement about a size no `GPUSize64`
 * holds exactly.
 */
export const MAX_BUFFER_BINDING = BigInt(Number.MAX_SAFE_INTEGER);

/**
 * The `GPUBindGroupLayoutEntry` member a decoded `BindingKind` becomes, or why
 * it becomes none.
 *
 * **A MEMBER AND NOT A VALUE**, which is the whole shape of this translation and
 * the reason it is not a table of strings. WebGPU has no flat binding type: an
 * entry carries exactly one of `buffer`, `sampler`, `texture`, `storageTexture`
 * or `externalTexture`, each an object with its own fields, so this decides
 * *which member exists* as well as what goes in it. The five seam variants land
 * as:
 *
 *   * `UniformBuffer` → `buffer: { type: 'uniform', hasDynamicOffset }`. The
 *     dynamic offset is the seam's substitute for push constants, which WebGPU
 *     has none of, so it is the member that matters most here.
 *   * `StorageBuffer` → `buffer: { type: 'read-only-storage' | 'storage',
 *     hasDynamicOffset }`. `read_only` is a *type* in WebGPU rather than a flag
 *     beside one.
 *   * `SampledImage` → `texture: { sampleType, viewDimension, multisampled:
 *     false }`. Both of the seam's fields are here because WebGPU puts them in
 *     the layout, which is why `crcbl_hal::BindingKind::SampledImage` carries
 *     them at all. `multisampled` is written explicitly and always `false`:
 *     `SampleType` has no multisampled variant — deliberately, per its own docs
 *     — so there is nothing this seam could set it from, and an omitted member
 *     would be the same `false` arrived at by accident.
 *   * `Sampler` → `sampler: { type: 'comparison' | 'filtering' }`. WebGPU's
 *     third value, `'non-filtering'`, has no seam variant.
 *   * `StorageImage` → `storageTexture: { access, format, viewDimension }`.
 *     **This used to be the one WebGPU could not express**, and the gap was the
 *     seam's descriptor rather than the API's:
 *     `GPUStorageTextureBindingLayout.format` is a *required* member with no
 *     default, and `crcbl_hal::BindingKind::StorageImage` carried `read_only`
 *     and nothing else, because Vulkan, Metal and D3D12 take the format off the
 *     bound view. The variant now names a `view_type` and a `format` for the
 *     same reason `SampledImage` does, so all three members come off the wire
 *     and none is guessed. `access` is the one that is *derived*: the seam has a
 *     flag where WebGPU has three words — see {@link STORAGE_TEXTURE_ACCESS}.
 *     Two shapes are still refused rather than passed on, each named: a format
 *     WebGPU does not allow as a storage texture, and the two view dimensions it
 *     forbids.
 *
 * `externalTexture` is the fifth WebGPU member and nothing on this seam maps to
 * it: a `GPUExternalTexture` is a video frame, which `crcbl-hal` has no concept
 * of.
 *
 * @param {{ name: string, dynamic?: boolean, readOnly?: boolean,
 *           viewType?: string, sampleType?: string, format?: string,
 *           comparison?: boolean }} kind
 *   A `crcbl_hal::BindingKind`, as `gpu-stream.js` decodes it.
 * @returns {{ layout: object | null, reason: string | null }} `reason` is a
 *   phrase for the message a person reads, and is `null` exactly when `layout`
 *   is not.
 */
export function webgpuBindingLayoutFor(kind) {
  switch (kind.name) {
    case 'UniformBuffer':
      return {
        layout: {
          buffer: { type: 'uniform', hasDynamicOffset: kind.dynamic },
        },
        reason: null,
      };
    case 'StorageBuffer':
      return {
        layout: {
          buffer: {
            type: kind.readOnly ? 'read-only-storage' : 'storage',
            hasDynamicOffset: kind.dynamic,
          },
        },
        reason: null,
      };
    case 'SampledImage': {
      const viewDimension = VIEW_DIMENSION[kind.viewType];
      if (viewDimension === undefined) {
        return {
          layout: null,
          reason: `is a SampledImage of ImageViewType::${kind.viewType}, which is no GPUTextureViewDimension`,
        };
      }
      const sampleType = SAMPLE_TYPE[kind.sampleType];
      if (sampleType === undefined) {
        return {
          layout: null,
          reason: `is a SampledImage of SampleType::${kind.sampleType}, which is no GPUTextureSampleType`,
        };
      }
      return {
        layout: {
          texture: { sampleType, viewDimension, multisampled: false },
        },
        reason: null,
      };
    }
    case 'StorageImage': {
      const viewDimension = VIEW_DIMENSION[kind.viewType];
      if (viewDimension === undefined) {
        return {
          layout: null,
          reason: `is a StorageImage of ImageViewType::${kind.viewType}, which is no GPUTextureViewDimension`,
        };
      }
      if (STORAGE_TEXTURE_FORBIDDEN_DIMENSIONS.includes(viewDimension)) {
        return {
          layout: null,
          reason: `is a StorageImage of ImageViewType::${kind.viewType}, which WebGPU spells ${viewDimension} and forbids on a GPUStorageTextureBindingLayout`,
        };
      }
      // The device's features are deliberately not consulted: every row this
      // table marks `storage` is core WebGPU, and the ones it does not are
      // gated behind features `FEATURE_MAP` cannot ask for, so there is no
      // device on which the answer would differ. Refusing by name here is
      // `webgpuTextureFormatFor`'s rule applied to a second member.
      const row = TEXTURE_FORMAT[kind.format];
      if (row === undefined) {
        return {
          layout: null,
          reason: `is a StorageImage of Format::${kind.format}, which this backend has no GPUTextureFormat for`,
        };
      }
      if (row.storage !== true) {
        return {
          layout: null,
          reason: `is a StorageImage of Format::${kind.format}, which WebGPU spells ${row.name} and does not allow as a storage texture`,
        };
      }
      const access = STORAGE_TEXTURE_ACCESS[String(kind.readOnly)];
      if (access === undefined) {
        return {
          layout: null,
          reason: `is a StorageImage whose read_only decoded as ${JSON.stringify(kind.readOnly)}, which is no GPUStorageTextureAccess`,
        };
      }
      return {
        layout: {
          storageTexture: { access, format: row.name, viewDimension },
        },
        reason: null,
      };
    }
    case 'Sampler':
      return {
        layout: {
          sampler: { type: kind.comparison ? 'comparison' : 'filtering' },
        },
        reason: null,
      };
    // A kind with no case at all is this file and `gpu-stream.js`'s BINDING_KIND
    // table having drifted, and is refused for `webgpuTextureFormatFor`'s
    // reason: a nearby member would build a layout describing a different kind
    // of resource, and every bind group made against it would be refused
    // naming the group rather than the layout.
    default:
      return {
        layout: null,
        reason: `is a BindingKind::${kind.name}, which this backend has no GPUBindGroupLayoutEntry member for`,
      };
  }
}
