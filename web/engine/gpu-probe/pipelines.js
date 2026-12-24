// Shader-module, pipeline-layout, and pipeline creation probes.

/**
 * Asks wasm to encode a shader-module creation on the device it opened.
 *
 * **There is no `readShaderModuleProbe`, for {@link startBufferProbe}'s reason:**
 * `CreateShaderModule` has no entry on the reply channel either.
 * `globalThis.crcbl.gpu.replayer.shaderModules` is the table the
 * `GPUShaderModule` lands in, and a module the browser would not have — one
 * carrying no WGSL for this backend to compile — arrives in
 * `crcbl.gpu.replayer.takeError()`.
 *
 * **What differs from every probe before it is what a browser can be asked about
 * the result.** A `GPUShaderModule` reports its `label`, like a sampler, but it
 * is also **where compilation happens** — so beyond `instanceof GPUShaderModule`
 * the gate reads `getCompilationInfo()` off the object and holds it to no errors
 * for the known-good WGSL the descriptor carries. That is stronger than mere
 * existence and is the one thing a stub cannot fake: node has no
 * `GPUShaderModule` binding and no compiler behind it. The descriptor is fixed in
 * `crates/crcbl-webgpu/src/probe/pipelines.rs` — WGSL alone, the other three artifacts
 * absent — because a browser consumes only WGSL.
 *
 * It needs a **device**, as {@link startBufferProbe} does and for the same
 * reason: `create_shader_module` is a device method, so a `false` right after
 * {@link startDeviceProbe} is that ordering rather than a failure.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether wasm encoded it, on {@link startImageProbe}'s
 *   terms.
 */
export function startShaderModuleProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_shader_module() === 1;
}

/**
 * Asks wasm to encode a pipeline-layout creation on the device it opened.
 *
 * **There is no `readPipelineLayoutProbe`, for {@link startBufferProbe}'s
 * reason:** `CreatePipelineLayout` has no entry on the reply channel either.
 * `globalThis.crcbl.gpu.replayer.pipelineLayouts` is the table the
 * `GPUPipelineLayout` lands in, and a layout the browser would not have — one
 * carrying push constants, or naming a bind-group layout it cannot resolve —
 * arrives in `crcbl.gpu.replayer.takeError()`.
 *
 * **AND NOTHING TO PASS IN**, on {@link startBindGroupLayoutProbe}'s terms: a
 * `GPUPipelineLayout` reports its `label` and nothing else — not its bind-group
 * layouts, not its push-constant ranges — so a number chosen by the page could
 * not be read back off the object. The descriptor is fixed in
 * `crates/crcbl-webgpu/src/probe/pipelines.rs`, with `push_constants: None` so it *builds*
 * rather than being refused.
 *
 * **What is new is that this one export encodes a whole FRAME.** A pipeline
 * layout names a live bind-group layout, so wasm records the layout before the
 * pipeline layout — and the pipeline layout resolves that layout out of the
 * bind-group-layout table, which is what puts the set-index resolution in front
 * of a real `createPipelineLayout`.
 *
 * It needs a **device**, as {@link startBufferProbe} does and for the same
 * reason: `create_pipeline_layout` is a device method, so a `false` right after
 * {@link startDeviceProbe} is that ordering rather than a failure.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether wasm encoded it, on {@link startImageProbe}'s
 *   terms.
 */
export function startPipelineLayoutProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_pipeline_layout() === 1;
}

/**
 * Asks wasm to encode a compute-pipeline creation on the device it opened.
 *
 * **There is no `readComputePipelineProbe`, for {@link startBufferProbe}'s
 * reason:** `CreateComputePipeline` has no entry on the reply channel either.
 * `globalThis.crcbl.gpu.replayer.computePipelines` is the table the
 * `GPUComputePipeline` lands in, and a pipeline the browser would not have — one
 * naming a shader module or a pipeline layout the replayer cannot resolve —
 * arrives in `crcbl.gpu.replayer.takeError()`.
 *
 * **What differs from every probe before it is what a browser can be asked about
 * the result.** A `GPUComputePipeline` reports its `label`, like a pipeline
 * layout, but it also answers `getBindGroupLayout(n)` — the derived layout only a
 * genuinely-built pipeline can hand back, because a pipeline is where the shader
 * and its layout are validated against each other. That is stronger than mere
 * existence and is a second thing a stub cannot fake: node has no
 * `GPUComputePipeline` binding at all. The descriptor is fixed in
 * `crates/crcbl-webgpu/src/probe/pipelines.rs`.
 *
 * **What is new is that the pipeline resolves handles into two *different*
 * tables.** Its export encodes a whole frame — a compute shader module, an empty
 * pipeline layout, and the pipeline built from both — and the pipeline then
 * resolves one id out of the shader-module table and one out of the
 * pipeline-layout table, which is the first command anywhere to do that.
 *
 * It needs a **device**, as {@link startBufferProbe} does and for the same
 * reason: `create_compute_pipeline` is a device method, so a `false` right after
 * {@link startDeviceProbe} is that ordering rather than a failure.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether wasm encoded it, on {@link startImageProbe}'s
 *   terms.
 */
export function startComputePipelineProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_compute_pipeline() === 1;
}

/**
 * Asks wasm to encode a graphics (render) pipeline creation on the device it
 * opened.
 *
 * **There is no `readGraphicsPipelineProbe`, for {@link startBufferProbe}'s
 * reason:** `CreateGraphicsPipeline` has no entry on the reply channel either.
 * `globalThis.crcbl.gpu.replayer.graphicsPipelines` is the table the
 * `GPURenderPipeline` lands in, and a pipeline the browser would not have — one
 * naming a shader module or a pipeline layout the replayer cannot resolve, or a
 * descriptor field WebGPU cannot express — arrives in
 * `crcbl.gpu.replayer.takeError()`.
 *
 * **What a browser can be asked about the result is the compute pipeline's two
 * things**: a `GPURenderPipeline` reports its `label` and answers
 * `getBindGroupLayout(n)`, the derived layout only a genuinely-built pipeline can
 * hand back — a second thing a stub cannot fake, since node has no
 * `GPURenderPipeline` binding at all.
 *
 * **What is new is that this is the largest descriptor on the seam.** Its export
 * encodes a whole frame — a vertex-plus-fragment shader module, an empty pipeline
 * layout, and the pipeline built from both — and the pipeline resolves the module
 * for both stages and the layout, then carries the whole nested tree (the
 * primitive state, the reversed-Z depth-stencil, the multisample state, and a
 * blended colour target) that a real `createRenderPipeline` has to accept. The
 * descriptor is fixed in `crates/crcbl-webgpu/src/probe/pipelines.rs`.
 *
 * It needs a **device**, as {@link startBufferProbe} does and for the same
 * reason: `create_graphics_pipeline` is a device method, so a `false` right after
 * {@link startDeviceProbe} is that ordering rather than a failure.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether wasm encoded it, on {@link startImageProbe}'s
 *   terms.
 */
export function startGraphicsPipelineProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_graphics_pipeline() === 1;
}
