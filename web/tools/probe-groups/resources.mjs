// Groups J–N: buffer, image and view, sampler, bind-group layout, and bind group.

/**
 * How many bytes group J asks wasm to make a buffer of.
 *
 * **The driver's number rather than wasm's**, which is what makes the size check
 * evidence: `__crcbl_web_gpu_probe_buffer` takes it as an argument, a browser
 * reports `GPUBuffer.size` off the object it created, and the two are compared.
 * A size fixed in `probe.rs` would be a constant checked against itself.
 *
 * Nothing about the value matters beyond being a size no default produces —
 * `4096` is the fixture's, so this is deliberately not that either.
 */
const PROBE_BUFFER_BYTES = 12_288;

/**
 * The label `crates/crcbl-webgpu/src/probe.rs`'s `probe_buffer_desc` sets.
 *
 * Restated rather than exported through the ABI: it is a `&'static str` on the
 * Rust side and the point of checking it is that the string *crossed* — a label
 * the driver read out of wasm would agree with wasm whatever the replayer did
 * with it.
 */
const PROBE_BUFFER_LABEL = 'crcbl-webgpu probe buffer';

/**
 * The extent and mip count group K asks wasm to make a texture with.
 *
 * The driver's numbers rather than wasm's, for {@link PROBE_BUFFER_BYTES}'s
 * reason: `__crcbl_web_gpu_probe_image` takes all three as arguments and a
 * browser reports `GPUTexture.width`, `.height` and `.mipLevelCount` off the
 * object it created, so the two are compared rather than restated.
 *
 * A power of two in each axis with a chain shorter than the full one, so the mip
 * count is a number the extent permits and is visibly not the default of `1`.
 */
const PROBE_IMAGE_WIDTH = 256;
const PROBE_IMAGE_HEIGHT = 128;
const PROBE_IMAGE_MIPS = 4;

/**
 * The labels `crates/crcbl-webgpu/src/probe.rs` sets on the image and its view.
 *
 * Restated rather than exported through the ABI, for {@link PROBE_BUFFER_LABEL}'s
 * reason — the point of checking one is that the string *crossed*.
 */
const PROBE_IMAGE_LABEL = 'crcbl-webgpu probe image';
const PROBE_VIEW_LABEL = 'crcbl-webgpu probe view';

/**
 * The label `crates/crcbl-webgpu/src/probe.rs`'s `PROBE_SAMPLER_DESC` sets, and
 * **the only member of the sampler a browser reports at all**.
 *
 * There is no `PROBE_SAMPLER_*` number beside it, unlike the buffer's size and
 * the image's extent, and that is the object rather than an omission: a
 * `GPUSampler` has no readable filters, address modes or clamps, so there is
 * nothing a page could pass in and read back. What group L has instead is the
 * class of what came back and the silence of the device's error queue — see the
 * group's own comment.
 */
const PROBE_SAMPLER_LABEL = 'crcbl-webgpu probe sampler';

/**
 * The label `crates/crcbl-webgpu/src/probe.rs`'s `PROBE_BIND_GROUP_LAYOUT_DESC`
 * sets, and — as with a sampler — **the only member of the layout a browser
 * reports at all**.
 *
 * A `GPUBindGroupLayout` exposes no entries, no bindings and no visibility, so
 * group M's evidence is the class of what came back and the silence of the
 * device's error queue afterwards. What the descriptor was is checkable only
 * before it is handed over, which is `web/tools/gpu-replay.mjs`'s job.
 */
const PROBE_LAYOUT_LABEL = 'crcbl-webgpu probe layout';

/**
 * How many entries `PROBE_BIND_GROUP_LAYOUT_ENTRIES` declares.
 *
 * Not readable off the `GPUBindGroupLayout` — nothing about a layout is — so
 * this is not compared against the object. It is what the group's message
 * *says*, so a person reading a failure knows how much of a list the browser was
 * asked to take: four entries, not one, because this is the first command whose
 * body is a counted list of structs and a single-entry layout would decode the
 * same whatever the stride.
 */
const PROBE_LAYOUT_ENTRIES = 4;

/**
 * The label `crates/crcbl-webgpu/src/probe.rs`'s `PROBE_BIND_GROUP_DESC` sets,
 * and — as with a sampler and a layout — **the only member of the group a browser
 * reports at all**.
 *
 * A `GPUBindGroup` exposes no layout and no entries, so group N's evidence is the
 * class of what came back and the silence of the device's error queue afterwards.
 * What the group *bound* is checkable only before it is handed over, which is
 * `web/tools/gpu-replay.mjs`'s job.
 */
const PROBE_BIND_GROUP_LABEL = 'crcbl-webgpu probe bind group';

/**
 * @param {object} ctx Shared driver helpers from `probe-groups.mjs`.
 */
export async function runResources(ctx) {
  const { page, evaluate, until, check, group, TIMEOUT_MS } = ctx;

  // **THE ONLY GATE ON A RESOURCE ACTUALLY BEING MADE.** Everything before this
  // asks the browser questions — what it has, what it prefers, what it will
  // grant. This is the first command that tells it to *do* something and keeps
  // what came back: a `crcbl_hal::BufferDesc` encoded in wasm, replayed through
  // the page's own loop, and a real `GPUBuffer` on the real device at the end of
  // it.
  //
  // `gpu-replay.mjs` drives the same two commands under node against a stub
  // device whose `createBuffer` hands back a plain object built from the
  // descriptor — so what it proves is the translation and the bookkeeping, and
  // it would pass just as well against a replayer that never called a browser at
  // all. What only a browser can establish is what is checked here: that
  // `createBuffer` accepted the descriptor this seam builds, and that the object
  // it answered reports the size, the label and the usage that were asked for.
  // `GPUBuffer.usage` is the interesting one — it is the browser reading back a
  // word two seam fields were folded into.
  group('J — a buffer is created on the real device');

  const bufferStart = await evaluate(
    page,
    `(async () => {
     const { startBufferProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     return {
       started: startBufferProbe({ exports, size: ${PROBE_BUFFER_BYTES} }),
       replayed: before.replayed,
     };
   })()`
  );
  const bufferProbe = bufferStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const { gpu } = globalThis.crcbl;
           const stats = gpu.stats();
           if (stats.replayed <= ${bufferStart.replayed} && !stats.failure) {
             return null;
           }
           const entries = [...gpu.replayer.buffers.entries()];
           const last = entries[entries.length - 1];
           const buffer = last ? last[1] : undefined;
           return {
             commands: stats.commands,
             failure: stats.failure,
             handle: last ? last[0] : null,
             held: entries.length,
             // The browser's own class, as group H asks of a canvas context.
             // Node has no \`GPUBuffer\` binding at all, so this is what a
             // silent fall back to a stub cannot survive.
             isRealBuffer:
               typeof GPUBuffer === 'function' && buffer instanceof GPUBuffer,
             size: buffer?.size,
             label: buffer?.label,
             usage: buffer?.usage,
             // Built from the browser's own namespace object rather than from
             // the seam's table, which is the whole point: STORAGE and
             // TRANSFER_DST are what \`probe_buffer_desc\` asks for, and these
             // are the bits this browser calls them.
             expectedUsage:
               GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST,
             // A creation that failed has no reply to arrive in, so the reason
             // is queued where \`Device::take_error\` will drain it. Read
             // whatever the outcome, because it is the only thing that can say
             // why a buffer is missing.
             error: gpu.replayer.takeError(),
           };
         })()`
        )
      )
    : null;
  check(
    'J',
    'wasm encoded a buffer creation and the page loop replayed it',
    bufferProbe?.commands?.join(',') === 'CreateBuffer' &&
      Number.isInteger(bufferProbe.handle),
    bufferProbe
      ? `the loop replayed [${bufferProbe.commands.join(', ')}] for buffer ${bufferProbe.handle}` +
          `${bufferProbe.failure ? ` — ${bufferProbe.failure}` : ''}` +
          `${bufferProbe.error ? ` — ${bufferProbe.error}` : ''}`
      : bufferStart?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'J',
    'a real GPUBuffer came back from the device with the size that was asked for',
    bufferProbe?.isRealBuffer === true &&
      bufferProbe?.size === PROBE_BUFFER_BYTES,
    bufferProbe?.isRealBuffer
      ? `an instance of this browser's GPUBuffer, of ${bufferProbe.size} bytes, of ${bufferProbe.held} held`
      : `instanceof GPUBuffer: ${bufferProbe?.isRealBuffer}, size ${bufferProbe?.size}` +
          ` (${PROBE_BUFFER_BYTES} asked for)` +
          `${bufferProbe?.error ? ` — ${bufferProbe.error}` : ''}`
  );
  check(
    'J',
    'the browser gave that buffer the usage and the label the seam asked for',
    bufferProbe?.usage === bufferProbe?.expectedUsage &&
      bufferProbe?.label === PROBE_BUFFER_LABEL,
    `usage 0x${bufferProbe?.usage?.toString(16)} against 0x${bufferProbe?.expectedUsage?.toString(16)}` +
      ` from GPUBufferUsage, label ${JSON.stringify(bufferProbe?.label)}`
  );

  // **THE ONLY GATE ON AN IMAGE, AND ON A RESOURCE MADE FROM ANOTHER ONE.**
  // Group J watches this seam make something on the device; this watches it make
  // something on *that*, which is the shape no command before it has: a
  // `GPUTextureView` comes from the texture and not from the device, so the
  // image handle on the wire has to resolve to a live `GPUTexture` in the
  // replayer's own table before there is anything to call.
  //
  // `gpu-replay.mjs` drives both commands under node against a stub device whose
  // `createTexture` hands back a plain object built from the descriptor, so what
  // it proves is the translation and the bookkeeping — every table row, every
  // refusal, and that the range's sentinel reaches `createView` as an absent
  // member rather than as `4294967295`. What only a browser can establish is
  // that a real `createTexture` accepted the descriptor this seam builds, that
  // the `GPUTexture` it answered reports the extent, format, mip count, usage
  // and label that were asked for, and that a real `createView` accepted the
  // resolved range — which the number on the wire would have been refused for.
  group('K — an image and a view of it are created on the real device');

  const imageStart = await evaluate(
    page,
    `(async () => {
     const { startImageProbe, startImageViewProbe } =
       await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     // Both on one frame, deliberately: the view names the image the command
     // before it created, so replaying them together is what says the
     // replayer's table is filled in before the lookup rather than a frame
     // later.
     const image = startImageProbe({
       exports,
       width: ${PROBE_IMAGE_WIDTH},
       height: ${PROBE_IMAGE_HEIGHT},
       mipLevels: ${PROBE_IMAGE_MIPS},
     });
     return {
       started: image && startImageViewProbe({ exports }),
       replayed: before.replayed,
     };
   })()`
  );
  const imageProbe = imageStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const { gpu } = globalThis.crcbl;
           const stats = gpu.stats();
           if (stats.replayed <= ${imageStart.replayed} && !stats.failure) {
             return null;
           }
           const images = [...gpu.replayer.images.entries()];
           const views = [...gpu.replayer.imageViews.entries()];
           const image = images.length ? images[images.length - 1][1] : undefined;
           const view = views.length ? views[views.length - 1][1] : undefined;
           return {
             commands: stats.commands,
             failure: stats.failure,
             imageHandle: images.length ? images[images.length - 1][0] : null,
             viewHandle: views.length ? views[views.length - 1][0] : null,
             heldImages: images.length,
             heldViews: views.length,
             // The browser's own classes, as groups H and J ask. Node has no
             // \`GPUTexture\` or \`GPUTextureView\` binding at all, so this is
             // what a silent fall back to a stub cannot survive.
             isRealTexture:
               typeof GPUTexture === 'function' && image instanceof GPUTexture,
             isRealView:
               typeof GPUTextureView === 'function' &&
               view instanceof GPUTextureView,
             width: image?.width,
             height: image?.height,
             depthOrArrayLayers: image?.depthOrArrayLayers,
             mipLevelCount: image?.mipLevelCount,
             dimension: image?.dimension,
             format: image?.format,
             usage: image?.usage,
             label: image?.label,
             viewLabel: view?.label,
             // Built from the browser's own namespace object rather than from
             // the seam's table, as group J does: SAMPLED and TRANSFER_DST are
             // what \`probe_image_desc\` asks for, and these are the bits this
             // browser calls them.
             expectedUsage:
               GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
           };
         })()`
        )
      )
    : null;

  // **THE ONLY THING THAT CAN SAY THE VIEW'S RANGE WAS ACCEPTED**, and it is
  // read a moment after the replay rather than during it. A `GPUTextureView`
  // reports nothing but its label, so one built from a range the browser refused
  // is indistinguishable from a good one by inspection — the refusal arrives on
  // the *device's* error channel instead, which is the queue
  // `Device::take_error` drains and which `gpu-replay.js` feeds from its
  // `uncapturederror` listener.
  //
  // WebGPU raises that error "in a future task", so reading the queue in the
  // same evaluation that saw the replay finish reads it too early and finds an
  // empty queue whatever happened — which is a check that cannot fail. Two
  // animation frames inside the page is the wait, and it is a wait for an
  // *absence*: there is no event that says "no error is coming", so a bounded
  // one is the only shape available. Measured against the failure it guards —
  // `ImageSubresourceRange::ALL` passed on as `4294967295`, which Chromium
  // refuses — this is enough and reading immediately is not.
  const deviceReport = imageProbe
    ? await evaluate(
        page,
        `(async () => {
         await new Promise((settle) =>
           requestAnimationFrame(() => requestAnimationFrame(settle))
         );
         // Wrapped rather than returned bare, so that an evaluation that
         // never ran is distinguishable from a queue that was empty. Both
         // would arrive here as \`null\`, and one of them is a check that
         // cannot fail.
         return { waited: true, error: globalThis.crcbl.gpu.replayer.takeError() };
       })()`
      )
    : null;
  check(
    'K',
    'wasm encoded an image and a view of it, and the page loop replayed both',
    imageProbe?.commands?.join(',') === 'CreateImage,CreateImageView' &&
      Number.isInteger(imageProbe.imageHandle) &&
      Number.isInteger(imageProbe.viewHandle),
    imageProbe
      ? `the loop replayed [${imageProbe.commands.join(', ')}] for image ${imageProbe.imageHandle} and view ${imageProbe.viewHandle}` +
          `${imageProbe.failure ? ` — ${imageProbe.failure}` : ''}`
      : imageStart?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'wasm would not encode them — no device has opened, or another channel is installed'
  );
  check(
    'K',
    'a real GPUTexture came back from the device with the extent, format and mip count asked for',
    imageProbe?.isRealTexture === true &&
      imageProbe?.width === PROBE_IMAGE_WIDTH &&
      imageProbe?.height === PROBE_IMAGE_HEIGHT &&
      imageProbe?.depthOrArrayLayers === 1 &&
      imageProbe?.mipLevelCount === PROBE_IMAGE_MIPS &&
      imageProbe?.dimension === '2d' &&
      imageProbe?.format === 'rgba8unorm',
    imageProbe?.isRealTexture
      ? `an instance of this browser's GPUTexture, ${imageProbe.width}x${imageProbe.height}x${imageProbe.depthOrArrayLayers} ${imageProbe.dimension} ${imageProbe.format}` +
          ` with ${imageProbe.mipLevelCount} mips, of ${imageProbe.heldImages} held`
      : `instanceof GPUTexture: ${imageProbe?.isRealTexture}, ${imageProbe?.width}x${imageProbe?.height}` +
          ` ${imageProbe?.dimension} ${imageProbe?.format}, ${imageProbe?.mipLevelCount} mips` +
          ` (${PROBE_IMAGE_WIDTH}x${PROBE_IMAGE_HEIGHT} 2d rgba8unorm, ${PROBE_IMAGE_MIPS} mips asked for)`
  );
  check(
    'K',
    'the browser gave that texture the usage and the label the seam asked for',
    imageProbe?.usage === imageProbe?.expectedUsage &&
      imageProbe?.label === PROBE_IMAGE_LABEL,
    `usage 0x${imageProbe?.usage?.toString(16)} against 0x${imageProbe?.expectedUsage?.toString(16)}` +
      ` from GPUTextureUsage, label ${JSON.stringify(imageProbe?.label)}`
  );
  check(
    'K',
    'a real GPUTextureView came back from that texture with the whole-image range accepted',
    imageProbe?.isRealView === true &&
      imageProbe?.viewLabel === PROBE_VIEW_LABEL &&
      deviceReport?.waited === true &&
      deviceReport?.error === null,
    deviceReport?.waited !== true
      ? 'the page never got as far as reading the device error queue'
      : imageProbe?.isRealView && deviceReport.error === null
        ? `an instance of this browser's GPUTextureView labelled ${JSON.stringify(imageProbe.viewLabel)}, of ${imageProbe.heldViews} held, and the device reported nothing`
        : `instanceof GPUTextureView: ${imageProbe?.isRealView}, label ${JSON.stringify(imageProbe?.viewLabel)}` +
          `${deviceReport.error ? ` — ${deviceReport.error}` : ''}`
  );

  // **THE ONLY GATE ON A SAMPLER, AND THE ONE WHERE THE OBJECT SAYS LEAST.**
  // Group J watches this seam make something the browser then describes back —
  // a `GPUBuffer` reports its size, usage and label — and group K watches it
  // make something that describes back nine members. A `GPUSampler` reports its
  // `label` and nothing else: no filters, no address modes, no clamps. So there
  // is no "pass a number in and read it back" check available here, and the two
  // things that are:
  //
  //   * the class of what came back, which `instanceof GPUSampler` settles and
  //     no stub can satisfy — node has no such binding at all; and
  //   * the device's error queue being empty afterwards, which is the only thing
  //     anywhere that can say `createSampler` *accepted* the descriptor this
  //     seam built.
  //
  // That second one is what this group exists for, because the descriptor
  // carries `lod_max: f32::MAX` — `SamplerDesc::default`'s "no limit" sentinel.
  // It crosses the wire verbatim, and the replayer has to hand WebGPU an
  // explicit `lodMaxClamp` holding it: omitting the member, which is how the
  // *view's* range sentinel is spelled one group earlier, would substitute
  // WebGPU's own default — a number rather than "the rest" — and nothing
  // downstream reports a mip clamp. `gpu-replay.mjs` proves the descriptor this
  // seam builds against a stub; only a real `createSampler` can say the browser
  // takes it.
  group('L — a sampler is created on the real device');

  const samplerStart = await evaluate(
    page,
    `(async () => {
     const { startSamplerProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     return {
       started: startSamplerProbe({ exports }),
       replayed: before.replayed,
     };
   })()`
  );
  const samplerProbe = samplerStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const { gpu } = globalThis.crcbl;
           const stats = gpu.stats();
           if (stats.replayed <= ${samplerStart.replayed} && !stats.failure) {
             return null;
           }
           const entries = [...gpu.replayer.samplers.entries()];
           const last = entries[entries.length - 1];
           const sampler = last ? last[1] : undefined;
           return {
             commands: stats.commands,
             failure: stats.failure,
             handle: last ? last[0] : null,
             held: entries.length,
             // The browser's own class, as groups H, J and K ask. Node has no
             // \`GPUSampler\` binding at all, so this is what a silent fall
             // back to a stub cannot survive.
             isRealSampler:
               typeof GPUSampler === 'function' &&
               sampler instanceof GPUSampler,
             // Every other member of a \`GPUSampler\` is absent by design, so
             // this is the whole of what the object can be asked.
             label: sampler?.label,
           };
         })()`
        )
      )
    : null;

  // Read a moment after the replay rather than during it, for the reason group K
  // spells out: WebGPU raises a validation error "in a future task", so a queue
  // read in the evaluation that saw the replay finish is empty whatever
  // happened — a check that cannot fail. Two animation frames is the same
  // bounded wait for the same absence, and the failure it guards here is the one
  // this group exists for: `lod_max`'s sentinel reaching the browser as
  // something `createSampler` refuses.
  const samplerReport = samplerProbe
    ? await evaluate(
        page,
        `(async () => {
         await new Promise((settle) =>
           requestAnimationFrame(() => requestAnimationFrame(settle))
         );
         return { waited: true, error: globalThis.crcbl.gpu.replayer.takeError() };
       })()`
      )
    : null;
  check(
    'L',
    'wasm encoded a sampler creation and the page loop replayed it',
    samplerProbe?.commands?.join(',') === 'CreateSampler' &&
      Number.isInteger(samplerProbe.handle),
    samplerProbe
      ? `the loop replayed [${samplerProbe.commands.join(', ')}] for sampler ${samplerProbe.handle}` +
          `${samplerProbe.failure ? ` — ${samplerProbe.failure}` : ''}`
      : samplerStart?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'L',
    'a real GPUSampler came back from the device with the no-limit lod clamp accepted',
    samplerProbe?.isRealSampler === true &&
      samplerProbe?.label === PROBE_SAMPLER_LABEL &&
      samplerReport?.waited === true &&
      samplerReport?.error === null,
    samplerReport?.waited !== true
      ? 'the page never got as far as reading the device error queue'
      : samplerProbe?.isRealSampler && samplerReport.error === null
        ? `an instance of this browser's GPUSampler labelled ${JSON.stringify(samplerProbe.label)}, of ${samplerProbe.held} held, and the device reported nothing`
        : `instanceof GPUSampler: ${samplerProbe?.isRealSampler}, label ${JSON.stringify(samplerProbe?.label)}` +
          `${samplerReport.error ? ` — ${samplerReport.error}` : ''}`
  );

  // **THE ONLY GATE ON A LIST.** Every command groups G to L put in front of a
  // browser is a fixed set of fields; this one's body is a counted list of
  // structs, each five fields deep, each carrying an enum whose variants have
  // different-length payloads. A stride out by a byte therefore does not
  // truncate — it decodes the next entry out of the middle of this one and
  // produces a layout that is well-formed and describes different resources.
  //
  // A `GPUBindGroupLayout` reports its `label` and nothing else, exactly as a
  // `GPUSampler` does, so the two things available here are group L's two: the
  // class of what came back, which `instanceof GPUBindGroupLayout` settles and
  // no stub can satisfy — node has no such binding — and the device's error
  // queue being empty afterwards, which is the only thing anywhere that can say
  // `createBindGroupLayout` *accepted* the four-entry descriptor this seam
  // built. `gpu-replay.mjs` proves that descriptor against a stub, entry for
  // entry, and proves every refusal; only a real device can say the browser
  // takes it.
  group('M — a bind-group layout is created on the real device');

  const layoutStart = await evaluate(
    page,
    `(async () => {
     const { startBindGroupLayoutProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     return {
       started: startBindGroupLayoutProbe({ exports }),
       replayed: before.replayed,
     };
   })()`
  );
  const layoutProbe = layoutStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const { gpu } = globalThis.crcbl;
           const stats = gpu.stats();
           if (stats.replayed <= ${layoutStart.replayed} && !stats.failure) {
             return null;
           }
           const entries = [...gpu.replayer.bindGroupLayouts.entries()];
           const last = entries[entries.length - 1];
           const layout = last ? last[1] : undefined;
           return {
             commands: stats.commands,
             failure: stats.failure,
             handle: last ? last[0] : null,
             held: entries.length,
             // The browser's own class, as groups H, J, K and L ask. Node has
             // no \`GPUBindGroupLayout\` binding at all, so this is what a
             // silent fall back to a stub cannot survive.
             isRealLayout:
               typeof GPUBindGroupLayout === 'function' &&
               layout instanceof GPUBindGroupLayout,
             // Every other member of a \`GPUBindGroupLayout\` is absent by
             // design, so this is the whole of what the object can be asked.
             label: layout?.label,
           };
         })()`
        )
      )
    : null;

  // Read a moment after the replay rather than during it, for the reason groups
  // K and L spell out: WebGPU raises a validation error "in a future task", so a
  // queue read in the evaluation that saw the replay finish is empty whatever
  // happened. The failure it guards here is the list: an entry's `visibility`
  // arriving as zero, a `texture` member missing its `sampleType`, a
  // `hasDynamicOffset` under a name WebIDL ignores — every one of those is a
  // layout the browser refuses and nothing else reports.
  const layoutReport = layoutProbe
    ? await evaluate(
        page,
        `(async () => {
         await new Promise((settle) =>
           requestAnimationFrame(() => requestAnimationFrame(settle))
         );
         return { waited: true, error: globalThis.crcbl.gpu.replayer.takeError() };
       })()`
      )
    : null;
  check(
    'M',
    'wasm encoded a bind-group layout creation and the page loop replayed it',
    layoutProbe?.commands?.join(',') === 'CreateBindGroupLayout' &&
      Number.isInteger(layoutProbe.handle),
    layoutProbe
      ? `the loop replayed [${layoutProbe.commands.join(', ')}] for layout ${layoutProbe.handle}` +
          `${layoutProbe.failure ? ` — ${layoutProbe.failure}` : ''}`
      : layoutStart?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'M',
    'a real GPUBindGroupLayout came back from the device with every entry accepted',
    layoutProbe?.isRealLayout === true &&
      layoutProbe?.label === PROBE_LAYOUT_LABEL &&
      layoutReport?.waited === true &&
      layoutReport?.error === null,
    layoutReport?.waited !== true
      ? 'the page never got as far as reading the device error queue'
      : layoutProbe?.isRealLayout && layoutReport.error === null
        ? `an instance of this browser's GPUBindGroupLayout labelled ${JSON.stringify(layoutProbe.label)}, built from ${PROBE_LAYOUT_ENTRIES} entries, of ${layoutProbe.held} held, and the device reported nothing`
        : `instanceof GPUBindGroupLayout: ${layoutProbe?.isRealLayout}, label ${JSON.stringify(layoutProbe?.label)}` +
          `${layoutReport.error ? ` — ${layoutReport.error}` : ''}`
  );

  // **THE ONLY GATE ON A COMMAND THAT NAMES OTHER RESOURCES.** Every command
  // groups G to M put in front of a browser stands alone; this one binds a
  // layout, a buffer, an image view and a sampler that have to exist first, so
  // wasm records a whole frame — the layout, the four resources, then the group —
  // and the group's entries carry one handle into each of three resource tables.
  // A handle carries no kind, so the entry's discriminant is the only thing that
  // says which table an id indexes, and the whole-buffer binding's size crosses as
  // the `u64::MAX` sentinel and has to reach WebGPU as an *absent* member.
  //
  // A `GPUBindGroup` reports its `label` and nothing else, exactly as a
  // `GPUBindGroupLayout` does, so the two things available here are group M's two:
  // the class of what came back, which `instanceof GPUBindGroup` settles and no
  // stub can satisfy — node has no such binding — and the device's error queue
  // being empty afterwards, which is the only thing that can say `createBindGroup`
  // *accepted* the descriptor, its `WHOLE_BUFFER` binding and all three resource
  // kinds. `gpu-replay.mjs` proves that descriptor against a stub and proves every
  // refusal; only a real device can say the browser takes it.
  group('N — a bind group is created on the real device');

  const bindGroupStart = await evaluate(
    page,
    `(async () => {
     const { startBindGroupProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     return {
       started: startBindGroupProbe({ exports }),
       replayed: before.replayed,
     };
   })()`
  );
  const bindGroupProbe = bindGroupStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const { gpu } = globalThis.crcbl;
           const stats = gpu.stats();
           if (stats.replayed <= ${bindGroupStart.replayed} && !stats.failure) {
             return null;
           }
           const entries = [...gpu.replayer.bindGroups.entries()];
           const last = entries[entries.length - 1];
           const group = last ? last[1] : undefined;
           return {
             commands: stats.commands,
             failure: stats.failure,
             handle: last ? last[0] : null,
             held: entries.length,
             // The browser's own class, as groups H, J, K, L and M ask. Node has
             // no \`GPUBindGroup\` binding at all, so this is what a silent fall
             // back to a stub cannot survive.
             isRealGroup:
               typeof GPUBindGroup === 'function' &&
               group instanceof GPUBindGroup,
             // Every other member of a \`GPUBindGroup\` is absent by design, so
             // this is the whole of what the object can be asked.
             label: group?.label,
           };
         })()`
        )
      )
    : null;

  // Read a moment after the replay rather than during it, for the reason groups
  // K, L and M spell out: WebGPU raises a validation error "in a future task", so
  // a queue read in the evaluation that saw the replay finish is empty whatever
  // happened. The failure it guards here is the resolution: a `WHOLE_BUFFER` size
  // passed on as `18446744073709551615`, a resource resolved against the wrong
  // table, a layout the group does not match — every one of those is a group the
  // browser refuses and nothing else reports.
  const bindGroupReport = bindGroupProbe
    ? await evaluate(
        page,
        `(async () => {
         await new Promise((settle) =>
           requestAnimationFrame(() => requestAnimationFrame(settle))
         );
         return { waited: true, error: globalThis.crcbl.gpu.replayer.takeError() };
       })()`
      )
    : null;
  check(
    'N',
    'wasm encoded a bind group creation and the page loop replayed it',
    bindGroupProbe?.commands?.join(',') ===
      'CreateBindGroupLayout,CreateBuffer,CreateImage,CreateImageView,CreateSampler,CreateBindGroup' &&
      Number.isInteger(bindGroupProbe.handle),
    bindGroupProbe
      ? `the loop replayed [${bindGroupProbe.commands.join(', ')}] for group ${bindGroupProbe.handle}` +
          `${bindGroupProbe.failure ? ` — ${bindGroupProbe.failure}` : ''}`
      : bindGroupStart?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'N',
    'a real GPUBindGroup came back from the device with the whole-buffer binding and all three resource kinds accepted',
    bindGroupProbe?.isRealGroup === true &&
      bindGroupProbe?.label === PROBE_BIND_GROUP_LABEL &&
      bindGroupReport?.waited === true &&
      bindGroupReport?.error === null,
    bindGroupReport?.waited !== true
      ? 'the page never got as far as reading the device error queue'
      : bindGroupProbe?.isRealGroup && bindGroupReport.error === null
        ? `an instance of this browser's GPUBindGroup labelled ${JSON.stringify(bindGroupProbe.label)}, binding a buffer, a view and a sampler, of ${bindGroupProbe.held} held, and the device reported nothing`
        : `instanceof GPUBindGroup: ${bindGroupProbe?.isRealGroup}, label ${JSON.stringify(bindGroupProbe?.label)}` +
          `${bindGroupReport.error ? ` — ${bindGroupReport.error}` : ''}`
  );
}
