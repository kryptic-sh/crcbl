// Resource and bind-group creation probes.

/**
 * Asks wasm to encode a surface creation naming one of the page's canvases.
 *
 * **There is no `readSurfaceProbe`, and that is the command rather than a gap.**
 * `CreateSurface` has no entry on the reply channel — wasm names the handle
 * itself and moves on — so there is nothing to poll wasm for. Everything there
 * is to see is on this side, in the replayer the demo's loop drives:
 * `globalThis.crcbl.gpu.replayer.surfaces` is the table the context lands in,
 * keyed by the handle index the command carried, once that loop has replayed
 * the frame.
 *
 * `canvasId` must be a key the demo's registry holds — `crcbl.gpu.canvasId` is
 * the one it registers its own canvas under. One that is not makes the replay
 * **throw a `SurfaceError` in the demo's frame loop**, because there is no reply
 * channel to report it on: the near side is told loudly instead of the far side
 * being told wrongly. `gpu-replay.js` argues that choice where it is made, and
 * `demo.js` argues what its loop does about it — the throw is latched, logged,
 * and readable as `crcbl.gpu.stats().failure`.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @param {number} options.canvasId The registry key of the canvas to present
 *   to. The page's own number: nothing in wasm knows what the shell registered.
 * @returns {boolean} Whether wasm encoded it. `false` is the probe being
 *   re-entered, or another channel being installed.
 */
export function startSurfaceProbe({ exports, canvasId }) {
  return exports.__crcbl_web_gpu_probe_surface(canvasId) === 1;
}

/**
 * Asks wasm to encode a buffer creation on the device it opened.
 *
 * **There is no `readBufferProbe`, for {@link startSurfaceProbe}'s reason:**
 * `CreateBuffer` has no entry on the reply channel — wasm names the handle
 * itself and moves on — so there is nothing to poll wasm for. What there is to
 * see is on this side: `globalThis.crcbl.gpu.replayer.buffers` is the table the
 * `GPUBuffer` lands in, once the demo's loop has replayed the frame.
 *
 * **And what could not be done is on this side too.** A creation that fails —
 * a size the device will not allocate, a usage combination WebGPU refuses, a
 * flag it has no bit for — has no reply to arrive in either, so the replayer
 * queues the reason where `crcbl_hal::Device::take_error` will drain it:
 * `crcbl.gpu.replayer.takeError()`. `gpu-replay.js` argues that choice where it
 * is made.
 *
 * Unlike every other probe here this one needs a **device**, not just an
 * adapter: `create_buffer` is a device method, so a `false` right after
 * {@link startDeviceProbe} is that ordering rather than a failure — wait for
 * {@link readDeviceProbe} to say `OPENED`.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @param {number} options.size How many bytes to ask for. The page's own
 *   number, so that what it reads back off `GPUBuffer.size` is something it
 *   chose rather than a constant wasm and the check share.
 * @returns {boolean} Whether wasm encoded it. `false` is no device open yet,
 *   the probe being re-entered, or another channel being installed.
 */
export function startBufferProbe({ exports, size }) {
  return exports.__crcbl_web_gpu_probe_buffer(size) === 1;
}

/**
 * Asks wasm to encode an image creation on the device it opened.
 *
 * **There is no `readImageProbe`, for {@link startBufferProbe}'s reason:**
 * `CreateImage` has no entry on the reply channel either. What there is to see
 * is on this side — `globalThis.crcbl.gpu.replayer.images` is the table the
 * `GPUTexture` lands in — and what could not be done is on this side too, in
 * `crcbl.gpu.replayer.takeError()`.
 *
 * It needs a **device**, as {@link startBufferProbe} does and for the same
 * reason: `create_image` is a device method, so a `false` right after
 * {@link startDeviceProbe} is that ordering rather than a failure.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @param {number} options.width Texels across. The page's own number, so what it
 *   reads back off `GPUTexture.width` is something it chose.
 * @param {number} options.height Texels down.
 * @param {number} options.mipLevels How many mip levels to ask for. Must fit the
 *   extent — a browser refuses a longer chain than the size can hold, and says
 *   so through `takeError()`.
 * @returns {boolean} Whether wasm encoded it. `false` is no device open yet, the
 *   probe being re-entered, or another channel being installed.
 */
export function startImageProbe({ exports, width, height, mipLevels }) {
  return exports.__crcbl_web_gpu_probe_image(width, height, mipLevels) === 1;
}

/**
 * Asks wasm to encode a view of the image {@link startImageProbe} created.
 *
 * **THE IMAGE HAS TO BE THERE, AND NEITHER SIDE OF THIS CALL CHECKS IT.** The
 * image lives in the page's replayer and nothing in wasm holds one, so a view
 * naming an image that was never created — or one already destroyed, or one at a
 * generation the slot has moved past — is encoded happily and reported by the
 * replayer through `crcbl.gpu.replayer.takeError()`. It does not throw, because
 * a view arriving before its image is a far side that got its ordering wrong
 * mid-frame and taking the frame down would abandon every command after it;
 * `gpu-replay.js` argues that where it is made.
 *
 * **The descriptor takes nothing, and its range is the whole image.** Both
 * counts are `ImageSubresourceRange::ALL` — `u32::MAX` — which crosses the wire
 * verbatim, and WebGPU spells "the rest" as an *absent* descriptor member rather
 * than as a number. So this is the call that puts that resolution in front of a
 * real browser: `crcbl.gpu.replayer.imageViews` is the table the
 * `GPUTextureView` lands in, and a replayer that passed `4294967295` on gets a
 * view the browser refuses.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether wasm encoded it, on {@link startImageProbe}'s
 *   terms.
 */
export function startImageViewProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_image_view() === 1;
}

/**
 * Asks wasm to encode a sampler creation on the device it opened.
 *
 * **There is no `readSamplerProbe`, for {@link startBufferProbe}'s reason:**
 * `CreateSampler` has no entry on the reply channel either.
 * `globalThis.crcbl.gpu.replayer.samplers` is the table the `GPUSampler` lands
 * in, and a descriptor the browser would not have arrives in
 * `crcbl.gpu.replayer.takeError()`.
 *
 * **AND THERE IS NOTHING TO PASS IN**, which is where it differs from
 * {@link startImageProbe} rather than from {@link startImageViewProbe}: a
 * `GPUSampler` reports its `label` and nothing else — no filters, no address
 * modes, no clamps — so a number chosen by the page could not be read back off
 * the object anyway. The descriptor is fixed in
 * `crates/crcbl-webgpu/src/probe/resources.rs`, and it is chosen for what a browser can
 * *refuse*: its `lod_max` is `f32::MAX`, the "no limit" sentinel, which crosses
 * the wire verbatim and which the replayer has to hand WebGPU as an explicit
 * `lodMaxClamp`. Omitting the member would substitute WebGPU's own default,
 * which is a number rather than "the rest", and only a real `createSampler` can
 * say the value this seam sends is one it accepts — it says so by reporting
 * nothing on the device's error channel.
 *
 * It needs a **device**, as {@link startBufferProbe} does and for the same
 * reason: `create_sampler` is a device method, so a `false` right after
 * {@link startDeviceProbe} is that ordering rather than a failure.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether wasm encoded it, on {@link startImageProbe}'s
 *   terms.
 */
export function startSamplerProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_sampler() === 1;
}

/**
 * Asks wasm to encode a bind-group layout creation on the device it opened.
 *
 * **There is no `readBindGroupLayoutProbe`, for {@link startBufferProbe}'s
 * reason:** `CreateBindGroupLayout` has no entry on the reply channel either.
 * `globalThis.crcbl.gpu.replayer.bindGroupLayouts` is the table the
 * `GPUBindGroupLayout` lands in, and a layout the browser would not have arrives
 * in `crcbl.gpu.replayer.takeError()`.
 *
 * **AND NOTHING TO PASS IN**, on {@link startSamplerProbe}'s terms exactly: a
 * `GPUBindGroupLayout` reports its `label` and nothing else — not its entries,
 * not their bindings, not their visibility — so a number chosen by the page
 * could not be read back off the object. The descriptor is fixed in
 * `crates/crcbl-webgpu/src/probe/resources.rs`.
 *
 * **What is new is that the descriptor is a LIST.** Every command before this
 * one is a fixed set of fields; this one carries four entries, each five fields
 * deep, each holding an enum whose variants have different-length payloads. A
 * stride out by a byte therefore does not truncate — it decodes the next entry
 * out of the middle of this one and produces a layout that is well-formed and
 * describes different resources. Four entries, and every one of them a kind
 * WebGPU can express, is what makes a real `createBindGroupLayout` able to
 * disagree.
 *
 * It needs a **device**, as {@link startBufferProbe} does and for the same
 * reason: `create_bind_group_layout` is a device method, so a `false` right
 * after {@link startDeviceProbe} is that ordering rather than a failure.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether wasm encoded it, on {@link startImageProbe}'s
 *   terms.
 */
export function startBindGroupLayoutProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_bind_group_layout() === 1;
}

/**
 * Asks wasm to encode a bind-group creation on the device it opened.
 *
 * **There is no `readBindGroupProbe`, for {@link startBufferProbe}'s reason:**
 * `CreateBindGroup` has no entry on the reply channel either.
 * `globalThis.crcbl.gpu.replayer.bindGroups` is the table the `GPUBindGroup`
 * lands in, and a group the browser would not have arrives in
 * `crcbl.gpu.replayer.takeError()`.
 *
 * **AND NOTHING TO PASS IN**, on {@link startBindGroupLayoutProbe}'s terms
 * exactly: a `GPUBindGroup` reports its `label` and nothing else — not its
 * layout, not its entries — so a number chosen by the page could not be read back
 * off the object. The descriptor is fixed in
 * `crates/crcbl-webgpu/src/probe/resources.rs`.
 *
 * **What is new is that this one export encodes a whole FRAME.** A bind group
 * names a live layout and live resources, so wasm records the layout, a buffer,
 * an image, its view and a sampler before the group — and the group itself binds
 * one handle into each of three resource tables, which is what puts the
 * `BindingResource` discriminant and the `WHOLE_BUFFER` sentinel in front of a
 * real `createBindGroup`.
 *
 * It needs a **device**, as {@link startBufferProbe} does and for the same
 * reason: `create_bind_group` is a device method, so a `false` right after
 * {@link startDeviceProbe} is that ordering rather than a failure.
 *
 * @param {object} options
 * @param {Record<string, Function>} options.exports
 * @returns {boolean} Whether wasm encoded it, on {@link startImageProbe}'s
 *   terms.
 */
export function startBindGroupProbe({ exports }) {
  return exports.__crcbl_web_gpu_probe_bind_group() === 1;
}
