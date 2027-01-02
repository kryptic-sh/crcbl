// Shader stage & binding mappings, SurfaceCaps, WebGPU-to-HAL capability mapping, feature coverage, liveObjects, and teardown.

import { readFile } from 'node:fs/promises';
import { DEVICE_TYPE, FORMAT, ReplyWriter } from '../../engine/gpu-reply.js';
import {
  HandleTable,
  Replayer,
  halAdapterInfoFor,
  halFeaturesFor,
  halLimitsFor,
  webgpuBindingLayoutFor,
  webgpuFeaturesFor,
  webgpuShaderStageFor,
  webgpuTextureFormatFor,
} from '../../engine/gpu-replay.js';
import {
  failureReplyBytes,
  frameOf,
  handle,
  openingAdapter,
  readyForCaps,
  readyWithDevice,
  stubAdapter,
  stubDevice,
  stubGpu,
} from './stubs.mjs';
import {
  LOD_NO_LIMIT,
  check,
  checkEqual,
  decodeOneReply,
  storageBufferAt,
  openedPass,
  querySetCommand,
} from './harness.mjs';

/**
 * @param {object} ctx Shared fixture commands and helpers from `gpu-replay.mjs`.
 */
export async function runCapabilities(ctx) {
  const {
    commands,
    surfaceCaps,
    destroyBuffer,
    deviceLocalBuffer,
    hostUploadBuffer,
    hostReadbackBuffer,
    graphicsPipeline,
    rasterFrame,
  } = ctx;

  // ---- the ShaderStages → GPUShaderStage mapping, bit by bit ---------------
  //
  // Spelled out rather than compared against the table it is testing, for the
  // usage mappings' reason. Every bit on its own and then together, so one wired
  // to the wrong constant names itself instead of hiding behind a union.
  {
    const wrong = [];
    for (const [name, bit] of [
      ['VERTEX', 0x1],
      ['FRAGMENT', 0x2],
      ['COMPUTE', 0x4],
    ]) {
      const answer = webgpuShaderStageFor([name]);
      if (answer.bits !== bit || answer.unsatisfiable.length > 0) {
        wrong.push(`${name}: ${JSON.stringify(answer)}`);
      }
    }
    const all = webgpuShaderStageFor(['VERTEX', 'FRAGMENT', 'COMPUTE']);
    check(
      wrong.length === 0 && all.bits === 0x7,
      wrong[0] ??
        `every ShaderStages bit maps to its own GPUShaderStage and they or together (0x${all.bits.toString(16)})`
    );
    // …and the two with no bit at all are reported rather than dropped, which is
    // what makes the union above evidence: a mapping that answered 0 for
    // everything would satisfy neither half.
    const missing = webgpuShaderStageFor(['VERTEX', 'MESH', 'TASK']);
    check(
      missing.bits === 0x1 &&
        missing.unsatisfiable.join(',') ===
          'ShaderStages::MESH,ShaderStages::TASK',
      `MESH and TASK are reported as unsatisfiable rather than dropped (${JSON.stringify(missing)})`
    );
    // An empty visibility is a real value — `ShaderStages::empty()` — and is not
    // a refusal here. WebGPU validates a zero `visibility` itself, which is the
    // duplicate-binding judgement applied to a second rule.
    checkEqual(
      webgpuShaderStageFor([]),
      { bits: 0, unsatisfiable: [] },
      'an empty visibility is passed on for the browser to refuse'
    );
  }

  // ---- the BindingKind → GPUBindGroupLayoutEntry mapping, row by row -------
  //
  // Which *member* each variant becomes, and what goes in it. Spelled out for
  // the mappings above's reason, and every boolean both ways: `read_only` is a
  // buffer `type` rather than a flag beside one, and `comparison` is a sampler
  // `type`, so a translation that inverted either produces a layout WebGPU
  // accepts and then refuses every bind group against.
  {
    const rows = [
      [
        { name: 'UniformBuffer', dynamic: false },
        { buffer: { type: 'uniform', hasDynamicOffset: false } },
      ],
      [
        { name: 'UniformBuffer', dynamic: true },
        { buffer: { type: 'uniform', hasDynamicOffset: true } },
      ],
      [
        { name: 'StorageBuffer', readOnly: true, dynamic: false },
        { buffer: { type: 'read-only-storage', hasDynamicOffset: false } },
      ],
      [
        { name: 'StorageBuffer', readOnly: false, dynamic: true },
        { buffer: { type: 'storage', hasDynamicOffset: true } },
      ],
      [
        { name: 'Sampler', comparison: false },
        { sampler: { type: 'filtering' } },
      ],
      [
        { name: 'Sampler', comparison: true },
        { sampler: { type: 'comparison' } },
      ],
      [
        { name: 'SampledImage', viewType: 'D2', sampleType: 'Float' },
        {
          texture: {
            sampleType: 'float',
            viewDimension: '2d',
            multisampled: false,
          },
        },
      ],
      [
        { name: 'SampledImage', viewType: 'CubeArray', sampleType: 'Depth' },
        {
          texture: {
            sampleType: 'depth',
            viewDimension: 'cube-array',
            multisampled: false,
          },
        },
      ],
      // Both `read_only` values, because the seam's one flag is what the three
      // `GPUStorageTextureAccess` words are reached through and a mapping that
      // answered one of them for both would build a write-only layout for a
      // shader that reads.
      [
        {
          name: 'StorageImage',
          readOnly: false,
          viewType: 'D2',
          format: 'RGBA8_UNORM',
        },
        {
          storageTexture: {
            access: 'write-only',
            format: 'rgba8unorm',
            viewDimension: '2d',
          },
        },
      ],
      [
        {
          name: 'StorageImage',
          readOnly: true,
          viewType: 'D3',
          format: 'R32_UINT',
        },
        {
          storageTexture: {
            access: 'read-only',
            format: 'r32uint',
            viewDimension: '3d',
          },
        },
      ],
    ];
    checkEqual(
      rows.map(([kind]) => webgpuBindingLayoutFor(kind).layout),
      rows.map(([, expected]) => expected),
      'every BindingKind WebGPU can express becomes the member it names'
    );
    // …and the ones it cannot: a view dimension or a sample type no table
    // claims, a storage texture whose format WebGPU does not allow as one or
    // whose dimension it forbids, a format no table claims at all, and a kind
    // this file has no member for. Each is refused with the reason named rather
    // than defaulted, for `webgpuTextureFormatFor`'s reason.
    const refusals = [
      [
        { name: 'SampledImage', viewType: 'D4', sampleType: 'Float' },
        'GPUTextureViewDimension',
      ],
      [
        { name: 'SampledImage', viewType: 'D2', sampleType: 'Sint' },
        'GPUTextureSampleType',
      ],
      [
        {
          name: 'StorageImage',
          readOnly: false,
          viewType: 'D2',
          format: 'BGRA8_UNORM_SRGB',
        },
        'does not allow as a storage texture',
      ],
      [
        {
          name: 'StorageImage',
          readOnly: false,
          viewType: 'Cube',
          format: 'RGBA8_UNORM',
        },
        'forbids on a GPUStorageTextureBindingLayout',
      ],
      [
        {
          name: 'StorageImage',
          readOnly: false,
          viewType: 'D2',
          format: 'ASTC_4X4_UNORM',
        },
        'no GPUTextureFormat for',
      ],
      [
        {
          name: 'StorageImage',
          readOnly: false,
          viewType: 'D4',
          format: 'RGBA8_UNORM',
        },
        'GPUTextureViewDimension',
      ],
      [{ name: 'ExternalTexture' }, 'no GPUBindGroupLayoutEntry member'],
    ].map(([kind, phrase]) => {
      const answer = webgpuBindingLayoutFor(kind);
      return answer.layout === null && String(answer.reason).includes(phrase)
        ? null
        : `${kind.name}: ${JSON.stringify(answer)}`;
    });
    check(
      refusals.every((wrong) => wrong === null),
      refusals.find((wrong) => wrong !== null) ??
        'and every BindingKind WebGPU cannot express is refused with the reason named'
    );
  }

  // ---- the capability query ------------------------------------------------
  //
  // The third command with a reply and the only one answered inside the call:
  // WebGPU has no asynchronous capability query and almost nothing synchronous
  // either, so most of this record is what the replayer decided a browser can
  // honestly claim. Every field is therefore read back **out of the buffer** and
  // compared against a number spelled out here — a check that called the
  // translation again would agree with whatever it produced.
  //
  // AND ITS REFUSAL IS A REPLY. `Instance::surface_caps` is the only call that
  // says whether an adapter can present to a window, so its docs oblige a caller
  // doing selection to treat a failure as an ordinary step. A replayer that
  // threw would take the frame down over one.
  {
    const { replayer, gpu } = await readyForCaps();
    replayer.replay(frameOf(surfaceCaps, 11n));
    check(
      replayer.hasReplies && replayer.inFlight === 0,
      `the answer is queued inside the call, with nothing left in flight (queued ${replayer.hasReplies}, in flight ${replayer.inFlight})`
    );
    const answered = decodeOneReply(replayer.replies);
    check(
      answered?.tag === 'SurfaceCaps' && answered?.sequence === 11n,
      `the reply is a SurfaceCaps naming the command that asked (${answered?.tag} answering ${answered?.sequence})`
    );
    checkEqual(
      answered?.caps,
      {
        // The stub prefers `rgba8unorm`, so its sRGB counterpart `Rgba8UnormSrgb`
        // (0x03) comes first: `SurfaceCaps::preferred_format` takes the first
        // sRGB entry, and every pass above the seam writes display-referred
        // values, so a linear one presents a transfer function too dark. The
        // other counterpart `Bgra8UnormSrgb` (0x05) follows, then the two linear
        // formats a canvas can actually be *configured* with — `rgba8unorm`
        // (0x02) still ahead of `bgra8unorm` (0x04), because the browser's
        // preference is what costs no copy per present.
        formats: [0x03, 0x05, 0x02, 0x04],
        // FIFO, and only FIFO: WebGPU has no present-mode concept, and a canvas
        // presents at the `requestAnimationFrame` boundary.
        presentModes: [0x00],
        // `GPUCanvasConfiguration.alphaMode` is `'opaque' | 'premultiplied'`,
        // and nothing else in WebGPU spells the other two.
        compositeAlpha: [0x00, 0x01],
        // One implicit ring, so a range of exactly one — the answer
        // `crcbl_hal::SurfaceCaps`'s own decision note prescribes for a canvas.
        minImageCount: 2,
        maxImageCount: 2,
        // **The field with no browser answer.** There is no `currentExtent`
        // query, and the canvas's own size is a number the page set — handing it
        // back as a cross-check on the shell's size would confirm nothing.
        currentExtent: null,
      },
      'every capability field is what the browser said or the documented absence'
    );
    check(
      gpu.formatCalls === 1,
      `and the format list came from asking the browser (${gpu.formatCalls} calls)`
    );
  }
  {
    // **The same replayer against a different browser.** The one field WebGPU
    // does answer has to move when the browser's answer moves; a list written
    // out as a constant cannot.
    const { replayer } = await readyForCaps({ canvasFormat: 'bgra8unorm' });
    replayer.replay(frameOf(surfaceCaps, 12n));
    const answered = decodeOneReply(replayer.replies);
    checkEqual(
      answered?.caps?.formats,
      [0x05, 0x03, 0x04, 0x02],
      'a browser preferring bgra8unorm is answered with its sRGB counterpart first and bgra8unorm ahead of rgba8unorm'
    );
    checkEqual(
      answered?.caps?.presentModes,
      [0x00],
      'and Fifo is still the mode offered, which is the promise SurfaceCaps makes'
    );
  }
  {
    // **THE QUERY DEPENDS ON NEITHER TABLE, AND THIS IS WHERE THAT IS SHOWN.**
    // A bare replayer: nothing enumerated, no canvas registered, no surface
    // created, and nothing cleared out of the way. Answering it anyway is the
    // whole of what dropping the two ids from the command means — the surface
    // and the adapter `Instance::surface_caps` takes are an impl's to validate,
    // and this side has nothing to say about either.
    //
    // A replayer that kept its old lookups fails here rather than anywhere
    // else in this file, because every other block above has a surface and an
    // adapter in place.
    const gpu = stubGpu(async () => openingAdapter());
    const replayer = new Replayer({ gpu });
    let thrown = null;
    try {
      replayer.replay(frameOf(surfaceCaps, 13n));
    } catch (error) {
      thrown = error;
    }
    const answered = decodeOneReply(replayer.replies);
    check(
      thrown === null &&
        answered?.tag === 'SurfaceCaps' &&
        answered?.sequence === 13n,
      `a replayer with no surface and no adapter still answers the query (${String(thrown)}, ${answered?.tag} answering ${answered?.sequence})`
    );
    check(
      replayer.surfaces.size === 0 && gpu.calls === 0,
      `and it consulted neither table to do it (${replayer.surfaces.size} surfaces, ${gpu.calls} requestAdapter calls)`
    );
  }
  {
    // **A browser naming a canvas format this seam has no `Format` for.** The
    // one thing the replayer actually asks WebGPU is the one thing that can come
    // back unusable, and the honest answer is that the query failed — not a
    // format list with a plausible guess in it.
    const { replayer } = await readyForCaps({ canvasFormat: 'rgba32float' });
    let thrown = null;
    try {
      replayer.replay(frameOf(surfaceCaps, 15n));
    } catch (error) {
      thrown = error;
    }
    const answered = decodeOneReply(replayer.replies);
    check(
      thrown === null &&
        answered?.tag === 'SurfaceCapsFailed' &&
        // Spelled out rather than read off `SURFACE_CAPS_FAILURE`, for the
        // reason every expected value in this file is: a check that imported
        // the table would agree with whatever it says.
        answered?.cause === 0x00 &&
        String(answered?.reason).includes('rgba32float'),
      `an unknown canvas format is a Backend refusal naming it (${String(thrown)}, ${answered?.tag} cause ${answered?.cause}: ${answered?.reason})`
    );
    // …and the refusal is the *whole* of what is in the buffer. A record
    // abandoned part-way through and then answered again would leave a decodable
    // reply behind a stub of one, which every check above would still pass.
    check(
      replayer.replies.length === failureReplyBytes(answered?.reason),
      `and nothing else reached the buffer (${replayer.replies.length} bytes, ${failureReplyBytes(answered?.reason)} expected)`
    );
  }

  // ---- the WebGPU → seam mapping, field by field --------------------------
  //
  // NOT CIRCULAR, unlike the reply comparisons above, and deliberately kept
  // apart from them for that reason. Those build their expectation with the
  // same `halAdapterInfoFor` the replayer calls, which is fine for what they
  // assert — the choice of reply, its sequence, and when it arrives — and says
  // nothing about the mapping. Everything below spells the expected value out.
  {
    const bare = stubAdapter({});

    // The four flags core WebGPU grants with no feature name behind them:
    // COMPUTE (1<<8), OCCLUSION_QUERY (1<<7), DEPTH_BIAS_CLAMP (1<<14),
    // DEBUG_MARKERS (1<<18).
    const CORE = (1n << 8n) | (1n << 7n) | (1n << 14n) | (1n << 18n);
    checkEqual(
      halFeaturesFor(bare),
      CORE,
      'an adapter with no optional features still reports what core WebGPU grants'
    );

    // Each mapped name, one at a time, so a table row wired to the wrong bit
    // names itself instead of hiding inside a union.
    for (const [name, bit, flag] of [
      ['depth-clip-control', 1n << 13n, 'DEPTH_CLAMP'],
      ['texture-compression-bc', 1n << 16n, 'TEXTURE_COMPRESSION_BC'],
      ['timestamp-query', 1n << 5n, 'TIMESTAMP_QUERY'],
      ['indirect-first-instance', 1n << 4n, 'INDIRECT_FIRST_INSTANCE'],
    ]) {
      checkEqual(
        halFeaturesFor(stubAdapter({}, [name])),
        CORE | bit,
        `${name} maps to Features::${flag} and to nothing else`
      );
    }

    // **The other direction's loss.** Most `GPUFeatureName`s have no seam flag,
    // and a device with them has to report exactly what a device without them
    // does — otherwise a bit is being set by a name nobody chose.
    checkEqual(
      halFeaturesFor(
        stubAdapter({}, [
          'shader-f16',
          'float32-filterable',
          'float32-blendable',
          'dual-source-blending',
          'clip-distances',
          'subgroups',
          'texture-compression-etc2',
          'texture-compression-astc',
          'depth32float-stencil8',
          'rg11b10ufloat-renderable',
          'bgra8unorm-storage',
          'core-features-and-limits',
        ])
      ),
      CORE,
      'a WebGPU feature with no seam flag is dropped rather than setting one'
    );

    // The limits, against the distinct stub. Written out rather than looped
    // over the stub, so a mapping that read the wrong member has to disagree
    // with a number here.
    checkEqual(
      halLimitsFor(stubAdapter({})),
      {
        maxImage2d: 101,
        maxImage3d: 102,
        maxImageArrayLayers: 103,
        maxStorageBufferRange: 104n,
        maxUniformBufferRange: 105n,
        maxBindGroups: 106,
        // No bindless model and no push constants in WGSL, so the `0` that
        // `crcbl_hal::Limits` documents for each of their absences.
        maxBindlessDescriptors: 0,
        maxPushConstantSize: 0,
        maxColorAttachments: 107,
        // `sampleCount` is specified to be 1 or 4 and no limit reports it.
        maxSampleCount: 4,
        // Without a count buffer, one indirect call emits one draw.
        maxDrawIndirectCount: 1,
        maxComputeWorkgroupSize: [108, 109, 110],
        maxComputeInvocationsPerWorkgroup: 111,
        maxComputeWorkgroupsPerDimension: 112,
        minUniformBufferOffsetAlignment: 113n,
        minStorageBufferOffsetAlignment: 114n,
        // A spec constant — `bytesPerRow` must be a multiple of 256 — and not a
        // member of `GPUSupportedLimits` at all.
        optimalBufferCopyOffsetAlignment: 256n,
        // The floor, because WebGPU reports no anisotropy ceiling to promise.
        maxSamplerAnisotropy: 1,
      },
      'every GPUSupportedLimits member lands in the seam field that names it'
    );

    // **The same table read backwards**, which is what a device request needs.
    // Spelled out here too: the two directions share a table precisely so they
    // cannot disagree, and this is what says the sharing works rather than
    // that it happened.
    checkEqual(
      webgpuFeaturesFor(CORE),
      { names: [], unsatisfiable: 0n },
      'the core flags need no GPUFeatureName and ask for none'
    );
    for (const [name, bit] of [
      ['depth-clip-control', 1n << 13n],
      ['texture-compression-bc', 1n << 16n],
      ['timestamp-query', 1n << 5n],
      ['indirect-first-instance', 1n << 4n],
    ]) {
      checkEqual(
        webgpuFeaturesFor(bit),
        { names: [name], unsatisfiable: 0n },
        `${name} is what that bit asks WebGPU for, and nothing else`
      );
      // …and the round trip: what the name maps to is the bit it came from.
      checkEqual(
        halFeaturesFor(stubAdapter({}, [name])) & ~CORE,
        bit,
        `${name} survives both directions of the mapping`
      );
    }
    // The seam's flags with nothing behind them in WebGPU each come back as
    // unsatisfiable rather than as silence, which is what lets a *required*
    // one fail the request.
    const unmappable =
      (1n << 9n) |
      (1n << 0n) |
      (1n << 22n) |
      (1n << 24n) |
      (1n << 12n) |
      (1n << 27n);
    checkEqual(
      webgpuFeaturesFor(unmappable),
      { names: [], unsatisfiable: unmappable },
      'TIMELINE_SEMAPHORE, DESCRIPTOR_INDEXING, MESH_SHADER, RAY_QUERY, PUSH_CONSTANTS and DRAW_INDEX have no WebGPU name'
    );
    checkEqual(
      webgpuFeaturesFor(CORE | (1n << 5n) | (1n << 9n)),
      { names: ['timestamp-query'], unsatisfiable: 1n << 9n },
      'a mixed word is split into what WebGPU can be asked for and what it cannot'
    );

    // **The fields WebGPU cannot supply.** Each is the value that means absent
    // rather than one that looks real — a fabricated vendor id would be
    // indistinguishable downstream from a true one.
    const info = halAdapterInfoFor(
      stubAdapter({ vendor: 'crcbl', architecture: 'stub-1', device: 'gpu' })
    );
    check(
      info.vendorId === 0 &&
        info.deviceId === 0 &&
        info.deviceType === DEVICE_TYPE.OTHER &&
        info.driver === '' &&
        info.id === 0,
      'the fields WebGPU has no answer for are the documented absences' +
        ` (vendor ${info.vendorId}, device ${info.deviceId},` +
        ` type ${info.deviceType}, driver ${JSON.stringify(info.driver)})`
    );
    check(
      info.name === 'crcbl stub-1 gpu',
      `the name is every GPUAdapterInfo string the browser filled (${JSON.stringify(info.name)})`
    );

    // A `GPUAdapter` whose limits are not numbers is a browser lying to us, and
    // it has to be named rather than arriving as `BigInt(undefined)` from three
    // frames away — or, worse, as a zero.
    let thrown = null;
    try {
      halLimitsFor({ info: {}, features: new Set(), limits: {} });
    } catch (error) {
      thrown = error;
    }
    check(
      thrown instanceof TypeError &&
        thrown.message.includes('maxStorageBufferBindingSize'),
      `an adapter with no limits names the member it was missing (${String(thrown)})`
    );
  }

  // ---- every mapped feature has a command that can serve it ---------------
  //
  // **THE MAPPING IS NOT ALLOWED TO OUTRUN THE STREAM.** `FEATURE_MAP` is what
  // turns a `GPUFeatureName` the browser reported into a `crcbl_hal::Features`
  // bit the adapter reply carries, and a bit on the seam is a promise about what
  // a caller may *ask for*. A row added for a feature whose commands do not
  // exist yet therefore makes the reply advertise a capability no frame could
  // encode — the split `crates/crcbl-webgpu/src/instance.rs` describes, and one
  // nothing used to catch. Every row today is served, so the defect would arrive
  // with the *next* row rather than showing up in any of these.
  //
  // EXHAUSTIVE OVER THE TABLE, WHICH IS THE ONLY PART THAT MAKES IT A GATE. The
  // names are not written out here: they are read out of `FEATURE_MAP` itself,
  // by handing {@link halFeaturesFor} a `features` set whose `has` records every
  // name it is asked about and answers `false`. That call walks the table row by
  // row, so what comes back is exactly its keys, in its own order — and a fifth
  // row arrives here on the run that adds it, with nothing in `SERVED_BY` to
  // answer for it. That is the property `crcbl_hal::Capability` buys on the Rust
  // side from a `match` with no wildcard arm, bought here with a loop instead.
  //
  // AND THE EVIDENCE IS DRIVEN, NOT DECLARED. Each entry below replays the
  // command the feature governs against a stub device that opened with it and
  // reads what reached WebGPU back off the stub. A table saying "served, trust
  // me" beside each name would pass whatever the replayer did, which is the one
  // thing this must not do.
  {
    /**
     * Every key of `FEATURE_MAP`, in its order, taken from the table itself.
     *
     * A `Set` whose `has` is replaced rather than a plain object, so this is
     * still the `ReadonlySet<string>` {@link halFeaturesFor} documents taking.
     * The returned word is discarded: what is wanted is the walk, not the bits.
     */
    const mapped = [];
    const recording = new Set();
    recording.has = (name) => {
      mapped.push(name);
      return false;
    };
    halFeaturesFor({ features: recording });
    // A loop over an empty list passes every check inside it, so the list being
    // non-empty is its own check: `halFeaturesFor` walking nothing would leave
    // every row below unexamined and this section silently green.
    check(
      mapped.length > 0,
      `FEATURE_MAP has rows to hold to the stream (${mapped.length}: ${mapped.join(', ')})`
    );

    /**
     * What proves each mapped feature is one this replayer can actually serve.
     *
     * Keyed by `GPUFeatureName` and called with that name, so nothing inside an
     * entry restates the key it is filed under. Each answers `served` — the
     * thing the check turns on — and `how`, the phrase it prints, which names
     * the path that was driven rather than the feature that has one.
     *
     * @type {Record<string, (name: string) => Promise<{ served: boolean, how: string }>>}
     */
    const SERVED_BY = {
      'depth-clip-control': async (name) => {
        // `primitive.unclippedDepth` is the only place WebGPU spells depth
        // clamping and `CreateGraphicsPipeline` is the only command that sets
        // it, so the descriptor the device was handed is the whole evidence.
        // The device opens with `depth32float-stencil8` as well, because the
        // corpus pipeline's depth format is gated behind it and a refusal there
        // would look exactly like a feature nothing serves.
        const { replayer, device } = await readyWithDevice({
          device: stubDevice(['depth32float-stencil8', name]),
        });
        rasterFrame(replayer);
        replayer.replay(
          frameOf(
            {
              ...graphicsPipeline,
              primitive: { ...graphicsPipeline.primitive, depthClamp: true },
            },
            900n
          )
        );
        const built = device.createdRenderPipelines[0];
        return {
          served: built?.primitive?.unclippedDepth === true,
          how:
            'a CreateGraphicsPipeline carrying depth_clamp reaches' +
            ` createRenderPipeline as primitive.unclippedDepth (${JSON.stringify(built?.primitive)})`,
        };
      },
      'texture-compression-bc': async (name) => {
        // Read off the format table rather than driven through one command: a
        // compressed format is served by every command that names a format, and
        // the single decision behind all of them is
        // {@link webgpuTextureFormatFor}. The formats it is asked about come
        // from `gpu-reply.js`'s wire table — a different module from the one
        // under question, and the one the decoder agrees with — so this is the
        // whole of `crcbl_hal::Format` and not a list kept in step by hand.
        const gated = Object.keys(FORMAT).filter((format) => {
          const bare = webgpuTextureFormatFor(format, new Set());
          const enabled = webgpuTextureFormatFor(format, new Set([name]));
          return (
            bare.name === null &&
            String(bare.reason).includes(name) &&
            enabled.name !== null
          );
        });
        return {
          served: gated.length > 0,
          how:
            `${gated.length} of crcbl_hal::Format's variants lower to a` +
            ` GPUTextureFormat only on a device that enabled it (${gated.join(', ')})`,
        };
      },
      'timestamp-query': async (name) => {
        // `CreateQuerySet` of the `Timestamp` kind is the command this gates,
        // and both halves are read: the set is created as `type: 'timestamp'`
        // on a device that has the feature, and refused *by name* on one that
        // does not. A replayer that created the set unconditionally would look
        // just as served from the first half alone.
        const opened = await readyWithDevice({ device: stubDevice([name]) });
        opened.replayer.replay(
          frameOf({ ...querySetCommand, kind: 'Timestamp' }, 900n)
        );
        const bare = await readyWithDevice();
        bare.replayer.replay(
          frameOf({ ...querySetCommand, kind: 'Timestamp' }, 900n)
        );
        const refusal = bare.replayer.takeError();
        return {
          served:
            opened.device.createdQuerySets.length === 1 &&
            opened.device.createdQuerySets[0].type === 'timestamp' &&
            bare.device.createdQuerySets.length === 0 &&
            String(refusal).includes(name),
          how:
            'a CreateQuerySet of the Timestamp kind reaches createQuerySet' +
            ` with it and is refused naming it without it (${JSON.stringify(opened.device.createdQuerySets)},` +
            ` ${JSON.stringify(refusal)})`,
        };
      },
      'indirect-first-instance': async () => {
        // **THE ONE ROW WITH NO DESCRIPTOR FIELD BEHIND IT, and it is said
        // rather than papered over.** This feature lifts core WebGPU's rule
        // that an indirect draw's `firstInstance` must be zero, and that value
        // lives in the buffer the GPU reads — so no call this replayer makes
        // mentions it and there is nothing on a descriptor to compare against.
        // What *can* be driven is the thing that would be missing had the row
        // been mapped before its commands existed: that the two commands the
        // feature governs are replayed at all, reaching WebGPU's own
        // `drawIndirect` and `drawIndexedIndirect`. A row mapped early has no
        // such calls to find, which is the case this is here to catch; it is
        // weaker than the three above, and knowingly so.
        const { replayer, device } = await readyWithDevice();
        const bufH = handle(94, 1);
        replayer.replay(frameOf(storageBufferAt(bufH), 900n));
        const buffer = replayer.buffers.get(bufH);
        const pass = openedPass(replayer, device);
        replayer.replay(
          frameOf(
            {
              name: 'DrawIndirect',
              buffer: bufH,
              offset: 0n,
              drawCount: 1,
              stride: 16,
            },
            902n
          )
        );
        replayer.replay(
          frameOf(
            {
              name: 'DrawIndexedIndirect',
              buffer: bufH,
              offset: 0n,
              drawCount: 1,
              stride: 20,
            },
            903n
          )
        );
        return {
          served:
            buffer !== undefined &&
            pass.indirectDraws.length === 1 &&
            pass.indexedIndirectDraws.length === 1 &&
            replayer.pendingErrors === 0,
          how:
            'the indirect draws it governs are replayed as drawIndirect and' +
            ` drawIndexedIndirect (${pass.indirectDraws.length} and ${pass.indexedIndirectDraws.length},` +
            ` ${replayer.pendingErrors} errors)`,
        };
      },
    };

    for (const name of mapped) {
      const evidence = SERVED_BY[name];
      if (evidence === undefined) {
        check(
          false,
          `${name} is mapped to a crcbl_hal::Features bit and nothing in SERVED_BY drives a command that serves it` +
            ' — add the drive, or drop the row until the commands exist'
        );
        continue;
      }
      const { served, how } = await evidence(name);
      check(served, `${name} is served by the stream: ${how}`);
    }

    // …and the table cannot rot the other way either. An entry for a name
    // `FEATURE_MAP` no longer maps is a drive nothing runs, which is how a
    // suite ends up carrying a check for a row that was deleted years ago.
    const orphaned = Object.keys(SERVED_BY).filter(
      (name) => !mapped.includes(name)
    );
    check(
      orphaned.length === 0,
      orphaned.length === 0
        ? 'and every SERVED_BY entry answers for a row FEATURE_MAP still has'
        : `SERVED_BY still answers for ${orphaned.join(', ')}, which FEATURE_MAP no longer maps`
    );
  }

  // ---- a reply that will not encode leaves no bytes behind ----------------
  // The failure this guards is specific and silent: `#adapter` writes a record
  // field by field, its caller catches a throw and answers `NoAdapter` instead,
  // and without a rollback the buffer would hold half an adapter followed by a
  // refusal. wasm refuses that whole frame's replies as undecodable, which
  // strands every other answer in it.
  {
    const replies = new ReplyWriter();
    replies.readbackPending(1n, handle(1, 1));
    const good = replies.bytes.slice();
    let thrown = null;
    try {
      // A record with a missing field, which `putAdapterInfo` refuses part-way
      // through — after the tag and the sequence have been written.
      replies.adapter(2n, {
        id: 0,
        name: 'half',
        vendorId: 0,
        deviceId: 0,
        deviceType: DEVICE_TYPE.OTHER,
        driver: '',
        features: 0n,
        limits: {},
      });
    } catch (error) {
      thrown = error;
    }
    check(
      thrown !== null,
      `the half-written reply was refused (${String(thrown)})`
    );
    checkEqual(
      replies.bytes,
      good,
      'and the buffer is byte for byte what it was before the refused call'
    );
    // …and the writer still works afterwards, which is what the caller does
    // next: it answers the same sequence with a refusal instead.
    replies.noAdapter(2n, 'could not encode this adapter');
    check(
      replies.bytes.length > good.length,
      'a reply written after a refused one still lands'
    );
  }

  // ---- what the replayer is still holding ---------------------------------
  //
  // `Replayer#liveObjects` is `crcbl-vk`'s teardown warning on this side of the
  // seam: the kinds whose tables are not empty, with how many, so that a caller
  // that created something and never destroyed it is named rather than counted.
  // `web/tools/browser-e2e.mjs` reads it off a real demo after a real shutdown;
  // what is checked here is the part a browser is not needed for, and the part a
  // browser cannot check at all — that the counts follow the tables *down* as
  // well as up.
  //
  // THE EMPTY ANSWER IS THE ONE THAT HAS TO BE EARNED. A method that always
  // answered `[]` would pass every "nothing leaked" check ever written against
  // it, so the empty case is never asserted on its own below: each one is
  // reached by filling the tables first and then emptying them again.
  {
    const { replayer } = await readyWithDevice();
    checkEqual(
      replayer.liveObjects(),
      [],
      'a replayer that has opened a device and created nothing is holding nothing'
    );

    // Three buffers and a sampler: two kinds, so the answer is a list rather
    // than a number, and unequal counts, so the order it promises is testable.
    const sampler = handle(9001, 1);
    replayer.replay(frameOf(deviceLocalBuffer, 900n));
    replayer.replay(frameOf(hostUploadBuffer, 901n));
    replayer.replay(frameOf({ ...hostReadbackBuffer, size: 64n }, 902n));
    replayer.replay(
      frameOf(
        {
          name: 'CreateSampler',
          sampler,
          label: null,
          magFilter: 'Linear',
          minFilter: 'Linear',
          mipFilter: 'Linear',
          addressMode: ['ClampToEdge', 'ClampToEdge', 'ClampToEdge'],
          lodMin: 0,
          lodMax: LOD_NO_LIMIT,
          anisotropy: 1,
          compare: null,
        },
        903n
      )
    );
    checkEqual(
      replayer.liveObjects(),
      [
        { kind: 'buffers', count: 3 },
        { kind: 'samplers', count: 1 },
      ],
      'the kinds it holds are named with their counts, the biggest first'
    );

    // Down again, one kind at a time, so that a count read from somewhere other
    // than the table it claims to be reading cannot keep up.
    replayer.replay(
      frameOf({ ...destroyBuffer, buffer: deviceLocalBuffer.buffer }, 904n)
    );
    replayer.replay(
      frameOf({ ...destroyBuffer, buffer: hostUploadBuffer.buffer }, 905n)
    );
    checkEqual(
      replayer.liveObjects(),
      [
        { kind: 'buffers', count: 1 },
        { kind: 'samplers', count: 1 },
      ],
      'destroying two of the three buffers takes the buffer count down with them'
    );
    replayer.replay(
      frameOf({ ...destroyBuffer, buffer: hostReadbackBuffer.buffer }, 906n)
    );
    checkEqual(
      replayer.liveObjects(),
      [{ kind: 'samplers', count: 1 }],
      'a kind whose last object is destroyed drops out of the list rather than reading zero'
    );

    // **THE COVERAGE GUARD.** `liveObjects` finds its kinds by calling every
    // accessor on the prototype and keeping the ones that answer a
    // `HandleTable`, so a table with no getter is a kind it silently cannot
    // count — and a kind silently not counted reads as "nothing leaked". This
    // is the one shape of that mistake there is, and it is checkable: the number
    // of tables the class declares, read out of its own source, against the
    // number the prototype hands back.
    const proto = Object.getPrototypeOf(replayer);
    const reachable = Object.entries(
      Object.getOwnPropertyDescriptors(proto)
    ).filter(
      ([, descriptor]) =>
        typeof descriptor.get === 'function' &&
        descriptor.get.call(replayer) instanceof HandleTable
    );
    const source = await readFile(
      new URL('../../engine/gpu-replay.js', import.meta.url),
      'utf8'
    );
    const declared = source.match(/:\s*new HandleTable\(\)/g) ?? [];
    checkEqual(
      reachable.length,
      declared.length,
      `every HandleTable the replayer declares is reachable through a getter, so liveObjects can count it (${reachable
        .map(([kind]) => kind)
        .join(', ')})`
    );
  }

  // ---- the teardown report, and the receipt that proves it ran ------------
  //
  // `Replayer#replay` warns when the stream ends holding objects, in the words
  // `crcbl-vk`, `crcbl-dx12` and `crcbl-mtl` each use from their device's
  // destructor — `N object(s) still alive at device teardown (…)` — so that the
  // one grep every e2e runner already carries covers this backend too. The
  // event is `takeCommandStream`'s `streamEnded`, which is
  // `__crcbl_web_gpu_stream_ended` read after the release that let a retained
  // channel go; here it is set on the frame directly, the transport's own half
  // being `web/tools/stream-transport.mjs`'s.
  //
  // THE LINE IS ASSERTED WHOLE, NOT SEARCHED FOR. The runners match a literal
  // substring of it, so a rewording that reads just as well to a person is a
  // gate that silently stops matching, and that is the failure this block is
  // for rather than a stylistic preference.
  {
    const { replayer } = await readyWithDevice();
    const sampler = handle(9101, 1);
    replayer.replay(frameOf(deviceLocalBuffer, 950n));
    replayer.replay(frameOf(hostUploadBuffer, 951n));
    replayer.replay(
      frameOf(
        {
          name: 'CreateSampler',
          sampler,
          label: null,
          magFilter: 'Linear',
          minFilter: 'Linear',
          mipFilter: 'Linear',
          addressMode: ['ClampToEdge', 'ClampToEdge', 'ClampToEdge'],
          lodMin: 0,
          lodMax: LOD_NO_LIMIT,
          anisotropy: 1,
          compare: null,
        },
        952n
      )
    );
    check(
      replayer.teardownReport === null,
      'a run still going has no teardown report'
    );

    const warned = [];
    const realWarn = console.warn;
    console.warn = (...args) => warned.push(args.join(' '));
    try {
      replayer.replay({ baseSequence: 953n, commands: [], streamEnded: true });
      // Again, because the pump asks every frame and a diagnostic that repeats
      // is one that stops being read. The ABI makes a second ended frame
      // impossible — a channel that has been let go answers a length of zero —
      // so this is the belt to that brace.
      replayer.replay({ baseSequence: 954n, commands: [], streamEnded: true });
    } finally {
      console.warn = realWarn;
    }
    checkEqual(
      warned,
      [
        'crcbl-webgpu: 3 object(s) still alive at device teardown ' +
          '(2 buffers, 1 samplers)',
      ],
      'the stream ending names what is left, once, in the words the other three backends use'
    );
    checkEqual(
      replayer.teardownReport,
      [
        { kind: 'buffers', count: 2 },
        { kind: 'samplers', count: 1 },
      ],
      'and the report is kept, so a gate can read what it saw rather than an absence'
    );
  }

  // ---- a clean teardown is silent, and says so out loud -------------------
  //
  // THE HALF THAT HAS TO BE EARNED. Silence is what a reporter that never ran
  // produces too — a `streamEnded` that never arrives, a channel nothing
  // parked — so "no warning" is not evidence of a clean run on its own. The
  // receipt is: an empty array is a reporter that looked, and `null` is one that
  // did not. `web/tools/browser-e2e.mjs` asserts on it for that reason.
  //
  // The destroy rides on the ending frame itself, which is where the ordering
  // is decided: a run's last commands are its teardown, so a reporter that
  // counted before replaying them would name every object the run cleaned up
  // correctly.
  {
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(deviceLocalBuffer, 960n));
    const warned = [];
    const realWarn = console.warn;
    console.warn = (...args) => warned.push(args.join(' '));
    try {
      replayer.replay({
        baseSequence: 961n,
        commands: [{ ...destroyBuffer, buffer: deviceLocalBuffer.buffer }],
        streamEnded: true,
      });
    } finally {
      console.warn = realWarn;
    }
    checkEqual(
      warned,
      [],
      'a run that destroyed what it made warns about nothing'
    );
    checkEqual(
      replayer.teardownReport,
      [],
      'and the empty report is the evidence that it was asked at all'
    );
  }

  // ---- a second stream on one replayer is reported too ---------------------
  //
  // An open the browser refuses ends its stream holding nothing, and the page's
  // replayer goes on to the next open. That run's leaks have to be heard.
  {
    const { replayer } = await readyWithDevice();
    const warned = [];
    const realWarn = console.warn;
    console.warn = (...args) => warned.push(args.join(' '));
    try {
      replayer.replay({ baseSequence: 970n, commands: [], streamEnded: true });
      checkEqual(
        replayer.teardownReport,
        [],
        'the first stream ended holding nothing'
      );
      replayer.replay(frameOf(deviceLocalBuffer, 971n));
      checkEqual(
        replayer.teardownReport,
        null,
        'commands after an ended stream are a run still going'
      );
      replayer.replay({ baseSequence: 972n, commands: [], streamEnded: true });
    } finally {
      console.warn = realWarn;
    }
    checkEqual(
      warned,
      ['crcbl-webgpu: 1 object(s) still alive at device teardown (1 buffers)'],
      'the second stream names what it left'
    );
    checkEqual(
      replayer.teardownReport,
      [{ kind: 'buffers', count: 1 }],
      'and its report replaces the first'
    );
  }

  // ---- a frame with nothing in it is not an error -------------------------
  // `takeCommandStream` answers `null` when no channel is installed, and an
  // empty `commands` array when a frame encoded nothing. Both are ordinary.
  {
    const replayer = new Replayer({ gpu: stubGpu(async () => null) });
    let thrown = null;
    try {
      replayer.replay(null);
      replayer.replay({ baseSequence: 0n, commands: [] });
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null && !replayer.hasReplies,
      `no channel and an empty frame are both nothing to do (${String(thrown)})`
    );
  }
}
