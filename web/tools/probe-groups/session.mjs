// Groups G–I: adapter enumeration, device open, surface resolve, and surface caps.

/**
 * The key group G adds a second, wrong canvas to the page's registry under.
 *
 * `SurfaceTarget::Web` is an integer into the JS-side canvas registry and
 * nothing else, so this number is the page's to choose and means nothing to
 * wasm. The *right* key is not here: `web/probe/main.js` owns the registry and
 * registers the page's own canvas under its own `CANVAS_ID`, which the driver
 * reads back as `crcbl.gpu.canvasId` rather than restating.
 *
 * **The decoy is why a second one is added at all.** With one canvas in the
 * registry, a replayer that ignored the `canvasId` on the wire and took whatever
 * it found would hand back the right context by accident, and no identity check
 * could tell. It is inserted *ahead of* the page's canvas — group G re-inserts
 * that one to make it so — because a `Map` keeps insertion order, and the decoy
 * is only a decoy while "the first entry" is also the wrong answer.
 * `web/tools/gpu-replay.mjs` runs the same shape against a stub.
 */
const DECOY_CANVAS_ID = 6;

/**
 * The `crcbl_hal::Format` codes each canvas format the specification defines
 * has — its own, and its sRGB counterpart's — from
 * `crates/crcbl-webgpu/src/tag.rs`.
 *
 * Spelled out here rather than imported from `gpu-replay.js` for the reason the
 * feature bits in group G are: a table taken from the thing under test agrees
 * with it by construction, and what the check below is for is that the table
 * itself is right about what this browser prefers.
 *
 * BOTH CODES, BECAUSE THE ANSWER IS THE COUNTERPART AND THE FAILURE IS THE
 * LINEAR ONE. `SurfaceCaps::preferred_format` takes the first sRGB entry, and
 * `surfaceCapsFor` leads with the counterpart of the browser's own preference —
 * so `srgb` is what wasm must receive, and receiving `linear` instead is exactly
 * the browser build that presented every frame a transfer function too dark.
 * Naming both is what lets the check say which happened.
 */
const SEAM_FORMAT_CODE = Object.freeze({
  rgba8unorm: { linear: 0x02, srgb: 0x03 },
  bgra8unorm: { linear: 0x04, srgb: 0x05 },
});

/** The bit `SurfaceCaps::present_modes` sets for `PresentMode::Fifo`. */
const FIFO_BIT = 1 << 0;

/**
 * @param {object} ctx Shared driver helpers from `probe-groups.mjs`.
 */
export async function runSession(ctx) {
  const { page, evaluate, until, check, group, TIMEOUT_MS } = ctx;

  group('G — the WebGPU command stream makes a round trip');

  // **NOTHING HERE DRAINS, REPLAYS OR DELIVERS.** The probe encodes a command
  // and the page's own frame loop does the rest — one drain, one replay, one
  // delivery per frame, in `web/probe/main.js`'s `pump`, which is
  // `web/engine/demo.js`'s `pumpGpu` over the same transport and the same
  // `Replayer`. So every check below waits for that loop to have done the work,
  // which is what makes this group a gate on the loop the WebGPU backend uses
  // rather than on a replayer the driver stood up for itself. A page whose loop
  // stopped replaying fails here even though the transport, the format and the
  // replayer are all still correct — that is the claim, and no other check makes
  // it.
  //
  // The decoy goes into the page's *own* registry, which is the only one there
  // is, and group H is what reads it back. See DECOY_CANVAS_ID.
  const probe = await evaluate(
    page,
    `(async () => {
     const { startAdapterProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const decoy = document.createElement('canvas');
     // Deleted and put back so that the decoy is ahead of it: a Map keeps
     // insertion order, and a decoy behind the right answer is not one.
     const canvas = gpu.canvases.get(gpu.canvasId);
     gpu.canvases.delete(gpu.canvasId);
     gpu.canvases.set(${DECOY_CANVAS_ID}, decoy);
     gpu.canvases.set(gpu.canvasId, canvas);
     globalThis.crcblProbe = { decoy };
     const before = gpu.stats();
     return {
       started: startAdapterProbe({ exports }),
       replayed: before.replayed,
       delivered: before.delivered,
     };
   })()`
  );

  // Polled, because the command is encoded on this evaluation's frame and
  // replayed on the page's next one. `stats().replayed` counting up is the loop
  // saying it took a frame off the channel; `commands` is what that frame
  // carried, decoded by the loop rather than by anything here.
  const carried = probe?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const stats = globalThis.crcbl.gpu.stats();
           return stats.replayed > ${probe.replayed} || stats.failure
             ? stats
             : null;
         })()`
        )
      )
    : null;
  check(
    'G',
    'wasm encoded an adapter enumeration and the page loop replayed it',
    carried?.commands?.join(',') === 'EnumerateAdapters',
    carried
      ? `the loop replayed [${carried.commands.join(', ')}] at sequence ${carried.baseSequence}` +
          `${carried.failure ? ` — ${carried.failure}` : ''}`
      : probe?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'the probe could not install a channel — something else already has one'
  );

  // Then polled again, because the answer cannot be on the frame that asked:
  // WebGPU's adapter API is a promise and the stream is replayed synchronously
  // once a frame, so the reply is queued when the browser settles and the loop
  // hands it over on a later frame. `WAITING` is the ordinary answer until then
  // and is not a state to report.
  //
  // `delivered` comes from the loop's own counter rather than from this call,
  // which no longer moves any bytes: it is the loop saying wasm took a reply
  // buffer, beside wasm saying it understood one.
  const answered = await until(async () =>
    evaluate(
      page,
      `(async () => {
       const { readAdapterProbe, ADAPTER } = await import('/engine/gpu-probe.js');
       const { exports, memory, gpu } = globalThis.crcbl;
       const out = readAdapterProbe({ exports, memory });
       return out.state === ADAPTER.WAITING
         ? null
         : { ...out, delivered: gpu.stats().delivered };
     })()`
    )
  );
  check(
    'G',
    'the browser answered it and wasm read the answer back',
    answered?.name === 'GRANTED' &&
      answered.delivered > (probe?.delivered ?? 0),
    answered
      ? `${answered.name}: ${JSON.stringify(answered.text)}, after the loop delivered ` +
          `${answered.delivered - (probe?.delivered ?? 0)} reply buffer(s)`
      : `no answer in ${TIMEOUT_MS} ms — the reply never reached wasm`
  );

  // **The name is the browser's own, not a string the round trip invented.**
  // Asked of the same page, through the same joins `gpu-replay.js` makes, at
  // the same moment — so a replayer that answered with a constant, or with the
  // wrong adapter, differs here. Nothing else in this group would notice.
  //
  // The same evaluation also brings back the raw `adapter.features` and
  // `adapter.limits` — what the browser says, before anything of ours has
  // touched them — and what the page's own mapping makes of the limits. Those
  // are what the capability checks below are held against.
  const live = await evaluate(
    page,
    `(async () => {
     const { halLimitsFor } = await import('/engine/gpu-replay.js');
     const adapter = await navigator.gpu.requestAdapter();
     const info = adapter?.info ?? {};
     const mapped = halLimitsFor(adapter);
     return {
       name: [info.vendor, info.architecture, info.device, info.description]
         .filter(Boolean).join(' '),
       features: [...adapter.features].sort(),
       limits: {
         maxTextureDimension2D: adapter.limits.maxTextureDimension2D,
         maxTextureDimension3D: adapter.limits.maxTextureDimension3D,
         maxTextureArrayLayers: adapter.limits.maxTextureArrayLayers,
         maxStorageBufferBindingSize: adapter.limits.maxStorageBufferBindingSize,
         maxUniformBufferBindingSize: adapter.limits.maxUniformBufferBindingSize,
         maxBindGroups: adapter.limits.maxBindGroups,
         maxColorAttachments: adapter.limits.maxColorAttachments,
         maxComputeWorkgroupSizeX: adapter.limits.maxComputeWorkgroupSizeX,
         maxComputeWorkgroupSizeY: adapter.limits.maxComputeWorkgroupSizeY,
         maxComputeWorkgroupSizeZ: adapter.limits.maxComputeWorkgroupSizeZ,
         maxComputeInvocationsPerWorkgroup:
           adapter.limits.maxComputeInvocationsPerWorkgroup,
         maxComputeWorkgroupsPerDimension:
           adapter.limits.maxComputeWorkgroupsPerDimension,
         minUniformBufferOffsetAlignment:
           adapter.limits.minUniformBufferOffsetAlignment,
         minStorageBufferOffsetAlignment:
           adapter.limits.minStorageBufferOffsetAlignment,
       },
       // BigInts do not survive the wire back to this driver, and every one
       // of these is far below 2^53.
       mapped: Object.fromEntries(
         Object.entries(mapped).map(([key, value]) =>
           [key, typeof value === 'bigint' ? Number(value) : value])
       ),
     };
   })()`
  );
  check(
    'G',
    'the adapter name wasm received is the one this browser reports',
    typeof answered?.text === 'string' && answered.text === live?.name,
    answered?.text === live?.name
      ? `both say ${JSON.stringify(live?.name)}`
      : `wasm got ${JSON.stringify(answered?.text)}, the browser says ${JSON.stringify(live?.name)}`
  );

  // **The capabilities crossed too, and they are the browser's own.** The whole
  // of `AdapterInfo` now travels, and five of its seven wire fields are the
  // documented absences that a browser has nothing to disagree with — so the two
  // that vary are the two worth asking a browser about, and both are asked here.
  //
  // The expected bits are spelled out below rather than imported from
  // `gpu-replay.js`: a table taken from the thing under test agrees with it by
  // construction, and what this check is for is that the table itself is right
  // about this browser's feature set.
  const wasmCaps = answered?.caps;
  // `crcbl_hal::Features` bits: the four core WebGPU grants outright, then the
  // four with a `GPUFeatureName` behind them.
  const CORE_FEATURE_BITS = (1 << 8) | (1 << 7) | (1 << 14) | (1 << 18); // COMPUTE, OCCLUSION_QUERY, DEPTH_BIAS_CLAMP, DEBUG_MARKERS
  const NAMED_FEATURE_BITS = {
    'depth-clip-control': 1 << 13, // DEPTH_CLAMP
    'texture-compression-bc': 1 << 16, // TEXTURE_COMPRESSION_BC
    'timestamp-query': 1 << 5, // TIMESTAMP_QUERY
    'indirect-first-instance': 1 << 4, // INDIRECT_FIRST_INSTANCE
  };
  /** The `crcbl_hal::Features` word a list of `GPUFeatureName`s amounts to. */
  const featureBitsOf = (names) =>
    (names ?? []).reduce(
      (bits, name) => bits | (NAMED_FEATURE_BITS[name] ?? 0),
      CORE_FEATURE_BITS
    ) >>> 0;
  const expectedFeatures = featureBitsOf(live?.features);
  check(
    'G',
    'the feature set wasm received is what this browser actually reports',
    wasmCaps?.featuresLo === expectedFeatures && wasmCaps?.featuresHi === 0,
    `wasm got ${wasmCaps?.featuresLo?.toString(16)}/${wasmCaps?.featuresHi?.toString(16)},` +
      ` ${expectedFeatures.toString(16)} expected from [${(live?.features ?? []).join(', ')}]`
  );
  check(
    'G',
    'a limit wasm received is the number this browser reports',
    wasmCaps?.maxImage2d === live?.limits?.maxTextureDimension2D &&
      wasmCaps?.maxImage2d > 0,
    `wasm got ${wasmCaps?.maxImage2d}, navigator.gpu says` +
      ` maxTextureDimension2D ${live?.limits?.maxTextureDimension2D}`
  );

  // …and then the mapping itself, in the page: every limit the browser reports,
  // against the field `halLimitsFor` put it in. `gpu-replay.mjs` does this
  // against a stub with distinct numbers; this is the same table meeting a real
  // browser's. It is the first half of the pair — browser → mapped — and the
  // check after it is the second.
  const limitPairs = [
    ['maxImage2d', 'maxTextureDimension2D'],
    ['maxImage3d', 'maxTextureDimension3D'],
    ['maxImageArrayLayers', 'maxTextureArrayLayers'],
    ['maxStorageBufferRange', 'maxStorageBufferBindingSize'],
    ['maxUniformBufferRange', 'maxUniformBufferBindingSize'],
    ['maxBindGroups', 'maxBindGroups'],
    ['maxColorAttachments', 'maxColorAttachments'],
    ['maxComputeInvocationsPerWorkgroup', 'maxComputeInvocationsPerWorkgroup'],
    ['maxComputeWorkgroupsPerDimension', 'maxComputeWorkgroupsPerDimension'],
    ['minUniformBufferOffsetAlignment', 'minUniformBufferOffsetAlignment'],
    ['minStorageBufferOffsetAlignment', 'minStorageBufferOffsetAlignment'],
  ];
  const mismatched = limitPairs
    .filter(([seam, webgpu]) => live?.mapped?.[seam] !== live?.limits?.[webgpu])
    .map(
      ([seam, webgpu]) =>
        `${seam}=${live?.mapped?.[seam]} but ${webgpu}=${live?.limits?.[webgpu]}`
    );
  const workgroup = live?.mapped?.maxComputeWorkgroupSize ?? [];
  if (
    workgroup[0] !== live?.limits?.maxComputeWorkgroupSizeX ||
    workgroup[1] !== live?.limits?.maxComputeWorkgroupSizeY ||
    workgroup[2] !== live?.limits?.maxComputeWorkgroupSizeZ
  ) {
    mismatched.push(`maxComputeWorkgroupSize=[${workgroup.join(', ')}]`);
  }
  check(
    'G',
    'every limit the browser reports lands in the seam field that names it',
    mismatched.length === 0 && workgroup.length === 3,
    mismatched.length
      ? mismatched.join('; ')
      : `${limitPairs.length + 1} mapped, on maxTextureDimension2D ${live?.limits?.maxTextureDimension2D}`
  );

  // **AND THE SECOND HALF: MAPPED → WASM.** The check above says the mapping put
  // each of the browser's limits in the field that names it; this one says the
  // numbers that mapping produced are the numbers the module ended up holding,
  // after the reply encoder wrote them and `crcbl-webgpu` decoded them back into
  // a `crcbl_hal::Limits`. Between the two, every scalar of that struct is held
  // against this browser end to end.
  //
  // **Which is what only `maxImage2d` used to be.** One export carried one
  // limit, so a decode that transposed two fields — `max_image_3d` receiving
  // `max_image_array_layers` — agreed with the browser on the one number that
  // crossed and was invisible on every one that did not.
  //
  // The expected side is `live.mapped` rather than `live.limits`: this half is
  // about the wire, and holding it against the browser directly would fail here
  // for a mapping fault the check above already names better.
  const wasmLimits = wasmCaps?.limits ?? {};
  const mappedLimits = live?.mapped ?? {};
  const mappedFields = Object.keys(mappedLimits);
  /** One limit beside another, `maxComputeWorkgroupSize`'s array included. */
  const sameLimit = (got, want) =>
    Array.isArray(want)
      ? Array.isArray(got) &&
        got.length === want.length &&
        got.every((value, index) => value === want[index])
      : got === want;
  const show = (value) =>
    Array.isArray(value) ? `[${value.join(', ')}]` : String(value);
  /**
   * How many scalars a mapped `Limits` is, `maxComputeWorkgroupSize`'s three
   * included — which is why this counts values rather than keys. Both halves
   * of this pair hold it against wasm's own `limitCount`.
   */
  const countScalars = (limits) =>
    Object.values(limits).reduce(
      (total, value) => total + (Array.isArray(value) ? value.length : 1),
      0
    );
  const wrongLimits = mappedFields
    .filter((field) => !sameLimit(wasmLimits[field], mappedLimits[field]))
    .map(
      (field) =>
        `${field}: wasm has ${show(wasmLimits[field])}, the page mapped ${show(mappedLimits[field])}`
    );
  // **THE ARITY IS PART OF THE CLAIM.** `limitCount` is wasm's own count of the
  // scalars it flattened `Limits` into, and the loop above walks the fields the
  // page mapped — so a seam that grew a limit neither side's table knows about
  // is a shorter walk that would otherwise pass on the fields it did reach.
  const mappedScalars = countScalars(mappedLimits);
  if (wasmCaps?.limitCount !== mappedScalars) {
    wrongLimits.unshift(
      `wasm reports ${wasmCaps?.limitCount} limit scalars, the page mapped ${mappedScalars}`
    );
  }
  if (mappedFields.length === 0) {
    wrongLimits.unshift(
      'the page mapped no limits at all, so nothing was compared'
    );
  }
  check(
    'G',
    'every limit the page mapped is the number wasm ended up holding',
    wrongLimits.length === 0,
    wrongLimits.length
      ? wrongLimits.join('; ')
      : `${mappedScalars} scalars agree, on maxImage3d ${show(wasmLimits.maxImage3d)}` +
          ` and maxComputeWorkgroupSize ${show(wasmLimits.maxComputeWorkgroupSize)}`
  );

  // **AND THEN A DEVICE OPENS.** The enumeration proves a command crossed and an
  // answer came back; this proves the answer was *used*. wasm encodes a
  // `RequestDevice` naming the adapter it was just granted, the replayer turns
  // its `crcbl_hal::Features` words back into `GPUFeatureName`s, `requestDevice`
  // resolves, and the device's own capabilities come home. Nothing without a
  // browser can reach any of it: `gpu-replay.mjs` drives the same code against a
  // stub that is not WebGPU.
  const deviceProbe = await evaluate(
    page,
    `(async () => {
     const { startDeviceProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     return {
       started: startDeviceProbe({ exports }),
       replayed: before.replayed,
       delivered: before.delivered,
     };
   })()`
  );
  const deviceCarried = deviceProbe?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const stats = globalThis.crcbl.gpu.stats();
           return stats.replayed > ${deviceProbe.replayed} || stats.failure
             ? stats
             : null;
         })()`
        )
      )
    : null;
  check(
    'G',
    'wasm encoded a device request and the page loop replayed it',
    deviceCarried?.commands?.join(',') === 'RequestDevice',
    deviceCarried
      ? `the loop replayed [${deviceCarried.commands.join(', ')}] at sequence ${deviceCarried.baseSequence}` +
          `${deviceCarried.failure ? ` — ${deviceCarried.failure}` : ''}`
      : deviceProbe?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'wasm would not ask — no adapter had been granted, or the waiting set is full'
  );

  const opened = await until(async () =>
    evaluate(
      page,
      `(async () => {
       const { readDeviceProbe, DEVICE } = await import('/engine/gpu-probe.js');
       const { exports, memory, gpu } = globalThis.crcbl;
       const out = readDeviceProbe({ exports, memory });
       return out.state === DEVICE.WAITING
         ? null
         : { ...out, delivered: gpu.stats().delivered };
     })()`
    )
  );
  check(
    'G',
    'the browser opened a device and wasm read its capabilities back',
    opened?.name === 'OPENED' &&
      opened.delivered > (deviceProbe?.delivered ?? 0),
    opened
      ? `${opened.name}${opened.reason ? `: ${JSON.stringify(opened.reason)}` : ''}` +
          `, after the loop delivered ${opened.delivered - (deviceProbe?.delivered ?? 0)} reply buffer(s)`
      : `no answer in ${TIMEOUT_MS} ms — requestDevice never settled, or the reply never reached wasm`
  );

  // **What the page can see for itself.** A device opened here, in this browser,
  // with the descriptor the probe uses — `timestamp-query` where the adapter has
  // it and nothing else optional, and every limit the adapter reports, which is
  // what `requiredLimitsFor` asks for — is the same device WebGPU gives the
  // replayer, so its own `features` and `limits` are what wasm's numbers are held
  // to. Asked of the browser rather than of anything of ours, which is what makes
  // it evidence. The descriptor is written out here rather than imported from the
  // engine: a reference device opened by the code under test would agree with it
  // whatever it asked for.
  //
  // The optional features are in the request because `probe_device_desc` asks
  // for them — group AF has nothing to observe without a `'timestamp'` query
  // set, group AH nothing without a pipeline WebGPU will accept `unclippedDepth`
  // on, group AI nothing without an indirect draw WebGPU will accept a non-zero
  // `firstInstance` in, and group AK nothing without a texture WebGPU will let
  // it create in a BC format at all. Optional on both sides: a browser without
  // any of them opens a device here and there, and the two still match. **A name
  // missing from this list is a red group G on any machine whose adapter has
  // it**, because wasm's device would carry a feature this reference device
  // does not.
  const liveDevice = await evaluate(
    page,
    `(async () => {
     const { halLimitsFor } = await import('/engine/gpu-replay.js');
     const adapter = await navigator.gpu.requestAdapter();
     const requiredLimits = {};
     for (const key in adapter.limits) {
       const value = adapter.limits[key];
       if (typeof value === 'number' && Number.isFinite(value)) {
         requiredLimits[key] = value;
       }
     }
     const requiredFeatures = [
       'timestamp-query',
       'depth-clip-control',
       'indirect-first-instance',
       'texture-compression-bc',
     ].filter((name) => adapter.features.has(name));
     const device = await adapter.requestDevice({ requiredLimits, requiredFeatures });
     return {
       features: [...device.features].sort(),
       maxTextureDimension2D: device.limits.maxTextureDimension2D,
       adapterMaxTextureDimension2D: adapter.limits.maxTextureDimension2D,
       // Mapped off the GPUDevice and never off the adapter it came from,
       // which is the distinction the check below exists to hold. BigInts do
       // not survive the wire back to this driver, as above.
       mapped: Object.fromEntries(
         Object.entries(halLimitsFor(device)).map(([key, value]) =>
           [key, typeof value === 'bigint' ? Number(value) : value])
       ),
     };
   })()`
  );
  const deviceCaps = opened?.caps;
  const expectedDeviceFeatures = featureBitsOf(liveDevice?.features);
  check(
    'G',
    "the device's feature set wasm received is what this browser's own device reports",
    deviceCaps?.featuresLo === expectedDeviceFeatures &&
      deviceCaps?.featuresHi === 0,
    `wasm got ${deviceCaps?.featuresLo?.toString(16)}/${deviceCaps?.featuresHi?.toString(16)},` +
      ` ${expectedDeviceFeatures.toString(16)} expected from [${(liveDevice?.features ?? []).join(', ')}]`
  );
  check(
    'G',
    "a limit wasm received for the device is the number this browser's device reports",
    deviceCaps?.maxImage2d === liveDevice?.maxTextureDimension2D &&
      deviceCaps?.maxImage2d > 0,
    `wasm got ${deviceCaps?.maxImage2d}, the device says` +
      ` maxTextureDimension2D ${liveDevice?.maxTextureDimension2D}`
  );

  // **AND THE SAME PAIR AGAIN, FOR THE DEVICE.** The check above holds one of
  // the device's limits against a device; this holds every one of them — what
  // the page maps off the `GPUDevice` it opened for itself, against what wasm
  // ended up holding once the reply encoder wrote the device's `Limits` and
  // `crcbl-webgpu` decoded them back into one.
  //
  // **The device had the blind spot the adapter used to have.**
  // `__crcbl_web_gpu_probe_device_max_image_2d` was the only export carrying one
  // of its limits, so a decode that transposed two fields on the *device* reply
  // agreed with the browser on the one number that crossed and was invisible on
  // every one that did not. The adapter's table cannot see that: `Reply::Device`
  // is a different record, decoded separately.
  //
  // Held against `liveDevice.mapped` rather than against `device.limits`
  // directly, for the reason the adapter's half gives: this is the wire's half
  // of the pair, and a mapping fault belongs to the check that names it.
  const deviceWasmLimits = deviceCaps?.limits ?? {};
  const deviceMappedLimits = liveDevice?.mapped ?? {};
  const deviceMappedFields = Object.keys(deviceMappedLimits);
  const wrongDeviceLimits = deviceMappedFields
    .filter(
      (field) => !sameLimit(deviceWasmLimits[field], deviceMappedLimits[field])
    )
    .map(
      (field) =>
        `${field}: wasm has ${show(deviceWasmLimits[field])}, the page mapped ${show(deviceMappedLimits[field])}`
    );
  // The arity is part of this claim too, on the adapter half's terms and for
  // its reason: a walk over fewer fields than exist would otherwise pass on the
  // ones it did reach.
  const deviceMappedScalars = countScalars(deviceMappedLimits);
  if (deviceCaps?.limitCount !== deviceMappedScalars) {
    wrongDeviceLimits.unshift(
      `wasm reports ${deviceCaps?.limitCount} limit scalars for the device, the page mapped ${deviceMappedScalars}`
    );
  }
  if (deviceMappedFields.length === 0) {
    wrongDeviceLimits.unshift(
      "the page mapped none of its own device's limits, so nothing was compared"
    );
  }
  check(
    'G',
    'every limit the page mapped off its own device is the number wasm holds for the device',
    wrongDeviceLimits.length === 0,
    wrongDeviceLimits.length
      ? wrongDeviceLimits.join('; ')
      : `${deviceMappedScalars} scalars agree, on maxImage3d ${show(deviceWasmLimits.maxImage3d)}` +
          ` and maxComputeWorkgroupSize ${show(deviceWasmLimits.maxComputeWorkgroupSize)}`
  );

  // **The device's capabilities are not the adapter's**, which is the claim a
  // backend gets wrong for free: the adapter is right there when the reply is
  // built. WebGPU grants a device what was asked for, and the probe asks for
  // nothing optional — so on any adapter reporting an optional feature the two
  // records differ, and wasm's two sets of numbers have to differ with them.
  //
  // **The limits can no longer carry this**, and saying so is the point of
  // this paragraph. The replayer asks for every limit the adapter reports, so
  // the device's are the adapter's by construction and a copy would be
  // indistinguishable there; the features are the axis that still separates
  // them. Where an adapter reports nothing optional either, the two records
  // legitimately coincide and this says so rather than claiming a distinction
  // it could not observe. The checks above still hold the device's numbers to
  // a device either way.
  const theAdapterHasOptionalFeatures =
    expectedFeatures !== expectedDeviceFeatures;
  const wasmSaysTheyDiffer = wasmCaps?.featuresLo !== deviceCaps?.featuresLo;
  check(
    'G',
    'the device wasm was told about is a device, not a copy of its adapter',
    theAdapterHasOptionalFeatures ? wasmSaysTheyDiffer : !wasmSaysTheyDiffer,
    theAdapterHasOptionalFeatures
      ? `adapter ${wasmCaps?.featuresLo?.toString(16)} against device ${deviceCaps?.featuresLo?.toString(16)}` +
          ` (both report maxImage2d ${deviceCaps?.maxImage2d}, which is the adapter's ceiling and asked for)`
      : 'this adapter reports nothing optional, so the two feature words ' +
          'genuinely coincide here and a copy could not be told apart'
  );

  // **THE ONLY GATE ON A SURFACE.** `gpu-replay.mjs` drives the same two
  // commands under node against a stub canvas whose `getContext` returns a plain
  // object, so what it proves is the bookkeeping: that the `canvasId` on the
  // wire is the key that gets looked up, and that a destroy lets go. What it
  // cannot reach is the only thing a surface finally is — `getContext('webgpu')`
  // on a real element, answering a real `GPUCanvasContext`. Nothing else runs
  // that, and the registry it is resolved against is the page's own.
  //
  // Polled rather than read straight back, for group G's reason and no other:
  // `CreateSurface` still makes no round trip — wasm names the handle and moves
  // on — but the replay is the page loop's, so what there is to see appears on
  // the loop's next frame rather than in this call. See
  // `crates/crcbl-webgpu/src/probe.rs`.
  group('H — a surface resolves to a real canvas context');

  const surfaceStart = await evaluate(
    page,
    `(async () => {
     const { startSurfaceProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     return {
       started: startSurfaceProbe({ exports, canvasId: gpu.canvasId }),
       replayed: before.replayed,
       canvasId: gpu.canvasId,
     };
   })()`
  );
  // A `SurfaceError` out of the replay is the page failing to resolve the
  // canvas, and it is the one failure this group exists to catch. It is thrown
  // in the page loop now, which latches it and reports it as `stats().failure`
  // — so it settles this poll and lands as a red check naming what threw,
  // rather than either aborting the run or timing out with nothing to say.
  const surfaceProbe = surfaceStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const { gpu } = globalThis.crcbl;
           const stats = gpu.stats();
           if (stats.replayed <= ${surfaceStart.replayed} && !stats.failure) {
             return null;
           }
           const entries = [...gpu.replayer.surfaces.entries()];
           const last = entries[entries.length - 1];
           const surface = last ? last[0] : null;
           const context = last ? last[1] : undefined;
           return {
             commands: stats.commands,
             failure: stats.failure,
             surface,
             held: entries.length,
             // Identity, not existence. \`GPUCanvasContext.canvas\` is the
             // element the context came out of, so this is the only thing
             // that separates "the right canvas answered" from "a canvas
             // answered". Against the page's own element rather than against
             // whatever the registry holds, so a registry pointing somewhere
             // else is a failure rather than a tautology.
             isTheCanvas: context?.canvas === document.getElementById('canvas'),
             isTheDecoy: context?.canvas === globalThis.crcblProbe.decoy,
             // …and that it is the browser's own class rather than something
             // shaped like it. Node has no \`GPUCanvasContext\` binding at all,
             // so this is what a silent fall back to a stub cannot survive.
             isRealContext:
               typeof GPUCanvasContext === 'function' &&
               context instanceof GPUCanvasContext,
             hasCurrentTexture: typeof context?.getCurrentTexture === 'function',
           };
         })()`
        )
      )
    : null;
  check(
    'H',
    'wasm encoded a surface creation and the page loop replayed it',
    surfaceProbe?.commands?.join(',') === 'CreateSurface' &&
      Number.isInteger(surfaceProbe.surface),
    surfaceProbe
      ? `the loop replayed [${surfaceProbe.commands.join(', ')}] for surface ${surfaceProbe.surface}` +
          `${surfaceProbe.failure ? ` — ${surfaceProbe.failure}` : ''}`
      : surfaceStart?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'wasm would not encode it — another channel is installed'
  );
  check(
    'H',
    'the surface resolved the canvas the page registered and not the decoy',
    surfaceProbe?.isTheCanvas === true && surfaceProbe?.isTheDecoy === false,
    surfaceProbe?.isTheCanvas
      ? `surface ${surfaceProbe.surface} holds the context of canvas ${surfaceStart?.canvasId}, of ${surfaceProbe.held} held`
      : `the context under surface ${surfaceProbe?.surface} belongs to ` +
          `${surfaceProbe?.isTheDecoy ? `the decoy at ${DECOY_CANVAS_ID}` : 'no canvas this page registered'}` +
          `${surfaceProbe?.failure ? ` — ${surfaceProbe.failure}` : ''}`
  );
  check(
    'H',
    'a real GPUCanvasContext came from that canvas, not a stub of one',
    surfaceProbe?.isRealContext === true &&
      surfaceProbe?.hasCurrentTexture === true,
    surfaceProbe?.isRealContext
      ? 'the context is an instance of this browser GPUCanvasContext and has getCurrentTexture'
      : `instanceof GPUCanvasContext: ${surfaceProbe?.isRealContext}, ` +
          `getCurrentTexture: ${surfaceProbe?.hasCurrentTexture}` +
          `${surfaceProbe?.failure ? ` — ${surfaceProbe.failure}` : ''}`
  );

  // **THE ONLY GATE ON A CAPABILITY QUERY.** `gpu-replay.mjs` drives the same
  // command under node against a stub whose `getPreferredCanvasFormat` returns
  // whatever that file wrote a line above, so what it proves is the encoding and
  // the translation. The fact left over is the one only a browser has: **what
  // this machine's WebGPU actually prefers to put on a canvas**, which varies by
  // browser and by platform and which no fixture can contain.
  //
  // So the check below asks the page for that answer directly, at the same
  // moment, and holds wasm's number to it. A replayer that answered with a
  // constant, or a decoder that read the format list off by one, differs there
  // and nowhere else in this suite.
  //
  // **There is no refusal check here, and there is nothing to replace it with.**
  // This group used to drive a surface handle nothing created and expect
  // `InvalidHandle` back. `Command::SurfaceCaps` carries no ids now — the record
  // depends on neither, so an `impl Instance` refuses a stale handle against its
  // own tables without a round trip — and the only cause left, `Backend`, is the
  // browser naming a canvas format this seam has no `Format` for, which no page
  // can be made to do. The refusal path is a `cargo test` and a `gpu-replay.mjs`
  // check; the reply channel carrying one is not a browser fact any more.
  //
  // Nothing here drains, replays or delivers, for group G's reason.
  group('I — a surface says what it will accept');

  const capsStart = await evaluate(
    page,
    `(async () => {
     const { startSurfaceCapsProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     return {
       started: startSurfaceCapsProbe({ exports }),
       replayed: before.replayed,
       delivered: before.delivered,
     };
   })()`
  );
  const capsCarried = capsStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const stats = globalThis.crcbl.gpu.stats();
           return stats.replayed > ${capsStart.replayed} || stats.failure
             ? stats
             : null;
         })()`
        )
      )
    : null;
  check(
    'I',
    'wasm encoded a surface-capability query and the page loop replayed it',
    capsCarried?.commands?.join(',') === 'SurfaceCaps',
    capsCarried
      ? `the loop replayed [${capsCarried.commands.join(', ')}] at sequence ${capsCarried.baseSequence}` +
          `${capsCarried.failure ? ` — ${capsCarried.failure}` : ''}`
      : capsStart?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'wasm would not encode it — another channel is installed, or the waiting set is full'
  );

  // Polled like group G's answers, and for a weaker version of the same reason:
  // this command is answered inside the replay rather than out of a promise, so
  // it settles on the frame the loop replays it — which is still not the frame
  // that asked.
  const capsAnswered = await until(async () =>
    evaluate(
      page,
      `(async () => {
       const { readSurfaceCapsProbe, SURFACE_CAPS } = await import('/engine/gpu-probe.js');
       const { exports, memory, gpu } = globalThis.crcbl;
       const out = readSurfaceCapsProbe({ exports, memory });
       return out.state === SURFACE_CAPS.WAITING
         ? null
         : { ...out, delivered: gpu.stats().delivered };
     })()`
    )
  );

  // Asked of the browser, in the same page, at the same moment — the half that
  // makes the next check a round trip rather than a restatement.
  const preferredFormat = await evaluate(
    page,
    `navigator.gpu.getPreferredCanvasFormat()`
  );
  const expectedFormat = SEAM_FORMAT_CODE[preferredFormat];
  check(
    'I',
    'the preferred format wasm received is the one this browser prefers',
    capsAnswered?.name === 'ANSWERED' &&
      expectedFormat !== undefined &&
      capsAnswered.format === expectedFormat.srgb,
    capsAnswered?.name === 'ANSWERED'
      ? `wasm got format code ${capsAnswered.format}, navigator.gpu prefers ` +
          `${JSON.stringify(preferredFormat)} whose sRGB counterpart is code ${expectedFormat?.srgb}` +
          (capsAnswered.format === expectedFormat?.linear
            ? ' — the LINEAR code, so nothing sRGB was offered and every frame ' +
              'this canvas presents is a transfer function too dark'
            : '') +
          `, after the loop delivered ${capsAnswered.delivered - (capsStart?.delivered ?? 0)} reply buffer(s)`
      : capsAnswered
        ? `${capsAnswered.name}: ${JSON.stringify(capsAnswered.reason)}`
        : `no answer in ${TIMEOUT_MS} ms — the reply never reached wasm`
  );

  // The two promises the rest of the record carries, and the reason they are
  // here beside a format that would decode correctly whatever happened to the
  // lists behind it: an empty mode list, or an extent that appeared from
  // nowhere, is a reader that lost its place after the first field. Both are
  // invariants rather than counts — `SurfaceCaps` promises Fifo is always
  // offered, and a browser has no `currentExtent` to report at all — so neither
  // asserts a number the replayer chose.
  check(
    'I',
    'the surface offers Fifo and reports no extent of its own',
    capsAnswered?.name === 'ANSWERED' &&
      (capsAnswered.presentModes & FIFO_BIT) === FIFO_BIT &&
      capsAnswered.hasExtent === false,
    capsAnswered?.name === 'ANSWERED'
      ? `present modes 0b${capsAnswered.presentModes.toString(2)}, currentExtent ` +
          `${capsAnswered.hasExtent ? 'present' : 'absent'}`
      : `state ${capsAnswered?.name}, which carries no capabilities to read`
  );
}
