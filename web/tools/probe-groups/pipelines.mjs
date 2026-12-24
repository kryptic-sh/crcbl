// Groups O–R: shader module, pipeline layout, compute pipeline, and graphics pipeline.

/**
 * The label `crates/crcbl-webgpu/src/probe.rs`'s `PROBE_SHADER_MODULE_DESC` sets.
 *
 * A `GPUShaderModule` reports its `label` like every object in `resources.mjs` — but, unlike
 * them, it is **where compilation happens**, so group O has a second and stronger
 * piece of evidence than the label and the silent error queue: `getCompilationInfo()`.
 * The descriptor carries a known-good WGSL vertex entry, so a clean compile is a
 * fact a real browser can state and a stub cannot fake.
 */
const PROBE_SHADER_MODULE_LABEL = 'crcbl-webgpu probe shader';

/**
 * The label `crates/crcbl-webgpu/src/probe.rs`'s `PROBE_PIPELINE_LAYOUT_DESC`
 * sets.
 *
 * A `GPUPipelineLayout` reports its `label` and nothing else — not its
 * bind-group layouts, not its push-constant ranges (WebGPU has none) — so group
 * P's evidence is group N's two: the class of what came back, which
 * `instanceof GPUPipelineLayout` settles and no stub can satisfy, and the
 * device's error queue being empty afterwards, which is the only thing that can
 * say `createPipelineLayout` *accepted* the set list it was handed.
 */
const PROBE_PIPELINE_LAYOUT_LABEL = 'crcbl-webgpu probe pipeline layout';

/**
 * The label `crates/crcbl-webgpu/src/probe.rs`'s `PROBE_COMPUTE_PIPELINE_DESC`
 * sets.
 *
 * A `GPUComputePipeline` reports its `label` like a pipeline layout — but, unlike
 * it, it also answers `getBindGroupLayout(n)`, the derived layout only a
 * genuinely-built pipeline can hand back, because a pipeline is where the shader
 * and its layout are validated against each other. So group Q has that call as a
 * second piece of evidence beyond `instanceof GPUComputePipeline` and the silent
 * error queue.
 */
const PROBE_COMPUTE_PIPELINE_LABEL = 'crcbl-webgpu probe compute pipeline';

/**
 * The label `crates/crcbl-webgpu/src/probe.rs`'s `PROBE_GRAPHICS_PIPELINE_DESC`
 * sets.
 *
 * A `GPURenderPipeline` reports its `label` and answers `getBindGroupLayout(n)`
 * exactly as a compute pipeline does, so group R has the same two pieces of
 * evidence — but it is the *largest* descriptor on the seam, so what group R
 * really puts in front of the device is a whole nested tree: the primitive
 * state, the reversed-Z depth-stencil, the multisample state, and a blended
 * colour target, all of which a real `createRenderPipeline` must accept.
 */
const PROBE_GRAPHICS_PIPELINE_LABEL = 'crcbl-webgpu probe raster pipeline';

/**
 * @param {object} ctx Shared driver helpers from `probe-groups.mjs`.
 */
export async function runPipelines(ctx) {
  const { page, evaluate, until, check, group, TIMEOUT_MS } = ctx;

  // A `GPUShaderModule` reports its `label`, like a sampler, a layout and a bind
  // group — but it is the only object this seam makes where *compilation* happens,
  // so group O has a second piece of evidence the others do not: `getCompilationInfo()`.
  // The descriptor carries a known-good WGSL vertex entry, so beyond
  // `instanceof GPUShaderModule` — which no stub can satisfy, node having no such
  // binding — the gate reads the compilation info off the object and holds it to
  // no errors. That is stronger than existence: a module that came back but would
  // not compile is exactly what a browser answers for bad WGSL without throwing,
  // and only `getCompilationInfo()` catches it. `gpu-replay.mjs` proves the
  // descriptor — WGSL alone, the other three artifacts dropped — against a stub,
  // and proves the WGSL-less refusal; only this asks a real device to compile it.
  group('O — a shader module is compiled on the real device');

  const shaderStart = await evaluate(
    page,
    `(async () => {
     const { startShaderModuleProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     return {
       started: startShaderModuleProbe({ exports }),
       replayed: before.replayed,
     };
   })()`
  );
  const shaderProbe = shaderStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const { gpu } = globalThis.crcbl;
           const stats = gpu.stats();
           if (stats.replayed <= ${shaderStart.replayed} && !stats.failure) {
             return null;
           }
           const entries = [...gpu.replayer.shaderModules.entries()];
           const last = entries[entries.length - 1];
           const module = last ? last[1] : undefined;
           return {
             commands: stats.commands,
             failure: stats.failure,
             handle: last ? last[0] : null,
             held: entries.length,
             // The browser's own class, as groups H, J–N ask. Node has no
             // \`GPUShaderModule\` binding at all, so this is what a silent fall
             // back to a stub cannot survive.
             isRealModule:
               typeof GPUShaderModule === 'function' &&
               module instanceof GPUShaderModule,
             label: module?.label,
           };
         })()`
        )
      )
    : null;

  // Read the compilation info in a second evaluation, because it is async and
  // needs the module object. This is the check no other group has: a shader
  // module is where compilation happens, and a browser reports a bad WGSL not by
  // throwing but through this report — so a clean one is the proof the WGSL this
  // seam sent compiled, which is stronger than the module merely existing. The
  // device error queue is read after a couple of frames too, as groups K–N do,
  // for anything WebGPU raises in a future task.
  const shaderReport = shaderProbe?.isRealModule
    ? await evaluate(
        page,
        `(async () => {
         const entries = [...globalThis.crcbl.gpu.replayer.shaderModules.entries()];
         const last = entries[entries.length - 1];
         const module = last ? last[1] : undefined;
         const info = module ? await module.getCompilationInfo() : null;
         const errors = info
           ? info.messages
               .filter((m) => m.type === 'error')
               .map((m) => m.message)
           : ['the module was gone before getCompilationInfo could run'];
         await new Promise((settle) =>
           requestAnimationFrame(() => requestAnimationFrame(settle))
         );
         return {
           waited: true,
           errors,
           error: globalThis.crcbl.gpu.replayer.takeError(),
         };
       })()`
      )
    : null;
  check(
    'O',
    'wasm encoded a shader module creation and the page loop replayed it',
    shaderProbe?.commands?.join(',') === 'CreateShaderModule' &&
      Number.isInteger(shaderProbe.handle),
    shaderProbe
      ? `the loop replayed [${shaderProbe.commands.join(', ')}] for module ${shaderProbe.handle}` +
          `${shaderProbe.failure ? ` — ${shaderProbe.failure}` : ''}`
      : shaderStart?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'O',
    'a real GPUShaderModule came back from the device with clean compilation info for the known-good WGSL',
    shaderProbe?.isRealModule === true &&
      shaderProbe?.label === PROBE_SHADER_MODULE_LABEL &&
      shaderReport?.waited === true &&
      Array.isArray(shaderReport?.errors) &&
      shaderReport.errors.length === 0 &&
      shaderReport?.error === null,
    shaderReport?.waited !== true
      ? 'the page never got as far as reading the module’s compilation info'
      : shaderProbe?.isRealModule &&
          shaderReport.errors.length === 0 &&
          shaderReport.error === null
        ? `an instance of this browser's GPUShaderModule labelled ${JSON.stringify(shaderProbe.label)}, getCompilationInfo reported no errors, of ${shaderProbe.held} held, and the device reported nothing`
        : `instanceof GPUShaderModule: ${shaderProbe?.isRealModule}, label ${JSON.stringify(shaderProbe?.label)}, compilation errors ${JSON.stringify(shaderReport?.errors)}` +
          `${shaderReport?.error ? ` — ${shaderReport.error}` : ''}`
  );

  // A `GPUPipelineLayout` reports its `label` and nothing else — not its
  // bind-group layouts, not its push-constant ranges (WebGPU has none) — so group
  // P's evidence is group N's two: the class of what came back, which
  // `instanceof GPUPipelineLayout` settles and no stub can satisfy (node has no
  // such binding), and the device's error queue being empty afterwards, which is
  // the only thing that can say `createPipelineLayout` *accepted* the set list it
  // was handed. The probe records a bind-group layout and then a pipeline layout
  // built from it, with `push_constants: None` so it builds rather than being
  // refused. `gpu-replay.mjs` proves that descriptor and every refusal — a `Some`
  // push-constant range, an unresolvable set — against a stub; only a real device
  // can say the browser takes it.
  group('P — a pipeline layout is created on the real device');

  const pipelineLayoutStart = await evaluate(
    page,
    `(async () => {
     const { startPipelineLayoutProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     return {
       started: startPipelineLayoutProbe({ exports }),
       replayed: before.replayed,
     };
   })()`
  );
  const pipelineLayoutProbe = pipelineLayoutStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const { gpu } = globalThis.crcbl;
           const stats = gpu.stats();
           if (stats.replayed <= ${pipelineLayoutStart.replayed} && !stats.failure) {
             return null;
           }
           const entries = [...gpu.replayer.pipelineLayouts.entries()];
           const last = entries[entries.length - 1];
           const layout = last ? last[1] : undefined;
           return {
             commands: stats.commands,
             failure: stats.failure,
             handle: last ? last[0] : null,
             held: entries.length,
             // The browser's own class, as groups H, J–O ask. Node has no
             // \`GPUPipelineLayout\` binding at all, so this is what a silent
             // fall back to a stub cannot survive.
             isRealLayout:
               typeof GPUPipelineLayout === 'function' &&
               layout instanceof GPUPipelineLayout,
             // Every other member of a \`GPUPipelineLayout\` is absent by
             // design, so this is the whole of what the object can be asked.
             label: layout?.label,
           };
         })()`
        )
      )
    : null;

  // Read a moment after the replay rather than during it, for the reason groups
  // K–N spell out: WebGPU raises a validation error "in a future task", so a
  // queue read in the evaluation that saw the replay finish is empty whatever
  // happened. The failure it guards here is the set resolution: a bind-group
  // layout the pipeline layout could not find, or a set list the browser refused.
  const pipelineLayoutReport = pipelineLayoutProbe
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
    'P',
    'wasm encoded a pipeline layout creation and the page loop replayed it',
    pipelineLayoutProbe?.commands?.join(',') ===
      'CreateBindGroupLayout,CreatePipelineLayout' &&
      Number.isInteger(pipelineLayoutProbe.handle),
    pipelineLayoutProbe
      ? `the loop replayed [${pipelineLayoutProbe.commands.join(', ')}] for pipeline layout ${pipelineLayoutProbe.handle}` +
          `${pipelineLayoutProbe.failure ? ` — ${pipelineLayoutProbe.failure}` : ''}`
      : pipelineLayoutStart?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'P',
    'a real GPUPipelineLayout came back from the device with the bind-group layout set accepted',
    pipelineLayoutProbe?.isRealLayout === true &&
      pipelineLayoutProbe?.label === PROBE_PIPELINE_LAYOUT_LABEL &&
      pipelineLayoutReport?.waited === true &&
      pipelineLayoutReport?.error === null,
    pipelineLayoutReport?.waited !== true
      ? 'the page never got as far as reading the device error queue'
      : pipelineLayoutProbe?.isRealLayout && pipelineLayoutReport.error === null
        ? `an instance of this browser's GPUPipelineLayout labelled ${JSON.stringify(pipelineLayoutProbe.label)}, built from one bind-group layout, of ${pipelineLayoutProbe.held} held, and the device reported nothing`
        : `instanceof GPUPipelineLayout: ${pipelineLayoutProbe?.isRealLayout}, label ${JSON.stringify(pipelineLayoutProbe?.label)}` +
          `${pipelineLayoutReport.error ? ` — ${pipelineLayoutReport.error}` : ''}`
  );

  // A `GPUComputePipeline` reports its `label`, like a pipeline layout — but it
  // is the first object this seam makes that resolves handles into two *different*
  // tables (its layout and its compute module) and where the shader is bound to
  // the layout, so group Q has evidence group P does not: `getBindGroupLayout(0)`,
  // the derived layout only a genuinely-built pipeline answers. So beyond
  // `instanceof GPUComputePipeline` — which no stub can satisfy, node having no
  // such binding — the gate calls `getBindGroupLayout(0)` and reads the device's
  // error queue after a settle. `gpu-replay.mjs` proves the descriptor — its two
  // resolved handles and, the field that matters most, no workgroup-size member —
  // and the two distinct resolution refusals against a stub; only this asks a real
  // device to build the pipeline from a real compute shader.
  group('Q — a compute pipeline is built on the real device');

  const computePipelineStart = await evaluate(
    page,
    `(async () => {
     const { startComputePipelineProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     return {
       started: startComputePipelineProbe({ exports }),
       replayed: before.replayed,
     };
   })()`
  );
  const computePipelineProbe = computePipelineStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const { gpu } = globalThis.crcbl;
           const stats = gpu.stats();
           if (stats.replayed <= ${computePipelineStart.replayed} && !stats.failure) {
             return null;
           }
           const entries = [...gpu.replayer.computePipelines.entries()];
           const last = entries[entries.length - 1];
           const pipeline = last ? last[1] : undefined;
           let derivedLayout = false;
           try {
             // The call no stub and no half-built pipeline can answer: a real
             // GPUComputePipeline hands back a GPUBindGroupLayout for group 0,
             // because a pipeline is where the shader and its layout are bound.
             derivedLayout =
               typeof GPUBindGroupLayout === 'function' &&
               pipeline?.getBindGroupLayout(0) instanceof GPUBindGroupLayout;
           } catch (error) {
             derivedLayout = false;
           }
           return {
             commands: stats.commands,
             failure: stats.failure,
             handle: last ? last[0] : null,
             held: entries.length,
             // The browser's own class, as groups H, J–P ask. Node has no
             // \`GPUComputePipeline\` binding at all, so this is what a silent
             // fall back to a stub cannot survive.
             isRealPipeline:
               typeof GPUComputePipeline === 'function' &&
               pipeline instanceof GPUComputePipeline,
             derivedLayout,
             label: pipeline?.label,
           };
         })()`
        )
      )
    : null;

  // Read the device error queue a moment after the replay rather than during it,
  // for the reason groups K–P spell out: WebGPU raises a validation error "in a
  // future task", and `createComputePipeline` reports a bad entry point or a
  // shader/layout mismatch through `uncapturederror` a task later — so a queue
  // read in the evaluation that saw the replay finish is empty whatever happened.
  const computePipelineReport = computePipelineProbe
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
    'Q',
    'wasm encoded a compute pipeline creation and the page loop replayed it',
    computePipelineProbe?.commands?.join(',') ===
      'CreateShaderModule,CreatePipelineLayout,CreateComputePipeline' &&
      Number.isInteger(computePipelineProbe.handle),
    computePipelineProbe
      ? `the loop replayed [${computePipelineProbe.commands.join(', ')}] for compute pipeline ${computePipelineProbe.handle}` +
          `${computePipelineProbe.failure ? ` — ${computePipelineProbe.failure}` : ''}`
      : computePipelineStart?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'Q',
    'a real GPUComputePipeline came back from the device and answered getBindGroupLayout',
    computePipelineProbe?.isRealPipeline === true &&
      computePipelineProbe?.derivedLayout === true &&
      computePipelineProbe?.label === PROBE_COMPUTE_PIPELINE_LABEL &&
      computePipelineReport?.waited === true &&
      computePipelineReport?.error === null,
    computePipelineReport?.waited !== true
      ? 'the page never got as far as reading the device error queue'
      : computePipelineProbe?.isRealPipeline &&
          computePipelineProbe?.derivedLayout &&
          computePipelineReport.error === null
        ? `an instance of this browser's GPUComputePipeline labelled ${JSON.stringify(computePipelineProbe.label)}, its getBindGroupLayout(0) a real GPUBindGroupLayout, of ${computePipelineProbe.held} held, and the device reported nothing`
        : `instanceof GPUComputePipeline: ${computePipelineProbe?.isRealPipeline}, getBindGroupLayout(0) real: ${computePipelineProbe?.derivedLayout}, label ${JSON.stringify(computePipelineProbe?.label)}` +
          `${computePipelineReport?.error ? ` — ${computePipelineReport.error}` : ''}`
  );

  // A `GPURenderPipeline` answers `getBindGroupLayout(0)` like a compute pipeline
  // — but it is the *largest* descriptor on the seam, so group R is what puts its
  // whole nested tree (a `TriangleList` primitive, a reversed-Z depth-stencil, a
  // single-sampled multisample state, and a blended `Rgba8Unorm` target) in front
  // of a real device. `gpu-replay.mjs` proves the descriptor and every "WebGPU
  // cannot express it" refusal against a stub; only this asks a real device to
  // build the pipeline from a real vertex and fragment shader. Beyond
  // `instanceof GPURenderPipeline` — which no stub can satisfy, node having no
  // such binding — the gate calls `getBindGroupLayout(0)` and reads the device's
  // error queue after a settle.
  group('R — a graphics pipeline is built on the real device');

  const graphicsPipelineStart = await evaluate(
    page,
    `(async () => {
     const { startGraphicsPipelineProbe } = await import('/engine/gpu-probe.js');
     const { exports, gpu } = globalThis.crcbl;
     const before = gpu.stats();
     return {
       started: startGraphicsPipelineProbe({ exports }),
       replayed: before.replayed,
     };
   })()`
  );
  const graphicsPipelineProbe = graphicsPipelineStart?.started
    ? await until(async () =>
        evaluate(
          page,
          `(() => {
           const { gpu } = globalThis.crcbl;
           const stats = gpu.stats();
           if (stats.replayed <= ${graphicsPipelineStart.replayed} && !stats.failure) {
             return null;
           }
           const entries = [...gpu.replayer.graphicsPipelines.entries()];
           const last = entries[entries.length - 1];
           const pipeline = last ? last[1] : undefined;
           let derivedLayout = false;
           try {
             // The call no stub and no half-built pipeline can answer: a real
             // GPURenderPipeline hands back a GPUBindGroupLayout for group 0,
             // because a pipeline is where the shaders and their layout are bound.
             derivedLayout =
               typeof GPUBindGroupLayout === 'function' &&
               pipeline?.getBindGroupLayout(0) instanceof GPUBindGroupLayout;
           } catch (error) {
             derivedLayout = false;
           }
           return {
             commands: stats.commands,
             failure: stats.failure,
             handle: last ? last[0] : null,
             held: entries.length,
             // The browser's own class. Node has no \`GPURenderPipeline\`
             // binding at all, so this is what a silent fall back to a stub
             // cannot survive.
             isRealPipeline:
               typeof GPURenderPipeline === 'function' &&
               pipeline instanceof GPURenderPipeline,
             derivedLayout,
             label: pipeline?.label,
           };
         })()`
        )
      )
    : null;

  // Read the device error queue a moment after the replay, for group Q's reason:
  // `createRenderPipeline` reports a bad shader/layout or an unexpressible field
  // through `uncapturederror` a task later, so a queue read in the evaluation that
  // saw the replay finish is empty whatever happened.
  const graphicsPipelineReport = graphicsPipelineProbe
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
    'R',
    'wasm encoded a graphics pipeline creation and the page loop replayed it',
    graphicsPipelineProbe?.commands?.join(',') ===
      'CreateShaderModule,CreatePipelineLayout,CreateGraphicsPipeline' &&
      Number.isInteger(graphicsPipelineProbe.handle),
    graphicsPipelineProbe
      ? `the loop replayed [${graphicsPipelineProbe.commands.join(', ')}] for graphics pipeline ${graphicsPipelineProbe.handle}` +
          `${graphicsPipelineProbe.failure ? ` — ${graphicsPipelineProbe.failure}` : ''}`
      : graphicsPipelineStart?.started
        ? `the page loop replayed nothing in ${TIMEOUT_MS} ms`
        : 'wasm would not encode it — no device has opened, or another channel is installed'
  );
  check(
    'R',
    'a real GPURenderPipeline came back from the device and answered getBindGroupLayout',
    graphicsPipelineProbe?.isRealPipeline === true &&
      graphicsPipelineProbe?.derivedLayout === true &&
      graphicsPipelineProbe?.label === PROBE_GRAPHICS_PIPELINE_LABEL &&
      graphicsPipelineReport?.waited === true &&
      graphicsPipelineReport?.error === null,
    graphicsPipelineReport?.waited !== true
      ? 'the page never got as far as reading the device error queue'
      : graphicsPipelineProbe?.isRealPipeline &&
          graphicsPipelineProbe?.derivedLayout &&
          graphicsPipelineReport.error === null
        ? `an instance of this browser's GPURenderPipeline labelled ${JSON.stringify(graphicsPipelineProbe.label)}, its getBindGroupLayout(0) a real GPUBindGroupLayout, of ${graphicsPipelineProbe.held} held, and the device reported nothing`
        : `instanceof GPURenderPipeline: ${graphicsPipelineProbe?.isRealPipeline}, getBindGroupLayout(0) real: ${graphicsPipelineProbe?.derivedLayout}, label ${JSON.stringify(graphicsPipelineProbe?.label)}` +
          `${graphicsPipelineReport?.error ? ` — ${graphicsPipelineReport.error}` : ''}`
  );
}
