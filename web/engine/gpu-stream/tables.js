// Command tags, header constants, enum tables and bitflag tables for
// `crcbl-webgpu`'s command stream.

import { COMPOSITE_ALPHA, FORMAT, PRESENT_MODE } from '../gpu-reply.js';

// ── Header ───────────────────────────────────────────────────────────────────

/** `tag::STREAM_MAGIC` — the ASCII bytes every stream buffer starts with. */
export const STREAM_MAGIC = new Uint8Array([
  0x43, 0x52, 0x43, 0x42, 0x4c, 0x47, 0x50, 0x55,
]); // "CRCBLGPU"

/**
 * `tag::STREAM_VERSION`.
 *
 * `7` since a storage buffer's layout entry grew a trailing `u32` stride —
 * the element size D3D12's structured views need, which `readBindingKind` reads
 * and the replayer drops because `GPUBufferBindingLayout` has no member for it.
 * A new word inside an existing record is exactly what this number catches.
 *
 * It was `6` since `CreateGraphicsPipeline`'s depth bias stopped carrying its constant
 * as an `f32` and started carrying it as an `i32`: `crcbl_hal::DepthBias`'s
 * constant counts the depth buffer's minimum resolvable difference, which is
 * what `GPUDepthBias` and D3D12's `DepthBias` both are, so the seam counts in
 * whole units too and `readDepthStencilState` reads a signed word. The four
 * bytes stayed four bytes, so nothing but this number could catch a decoder
 * reading a small constant as a denormal or a negative one as a NaN.
 *
 * It went to `5` when the buffer fill lost its trailing `value` word and became
 * a clear: `CommandEncoder::fill_buffer` took a `u32` that most of the backends
 * had to refuse most values of, so the seam dropped it and the tag became
 * `CLEAR_BUFFER_TAG`. To `4` when `CreateGraphicsPipeline`'s
 * multisample block lost its `mask` word — the seam dropped
 * `MultisampleState::mask` because Metal's pipeline descriptor has no member to
 * put it in, so every pipeline covers all of its samples and
 * `readMultisampleState` no longer reads a mask. To `3` when the stencil block
 * lost its trailing `reference` word, leaving `SetStencilReference` as the only
 * thing that carries one, and to `2` for the trailing `timestampWrites` both
 * pass commands grew.
 *
 * Every one is a *changed record* rather than a new tag: an older decoder meeting
 * a newer stream reads the `alphaToCoverage` byte and three bytes of the
 * colour-target count as a sample mask and carries on, decoding a stream that
 * still parses and means something else — which is the one defect a version word
 * exists to catch, and the reason this half and `crcbl-webgpu`'s
 * `tag::STREAM_VERSION` move together in one commit.
 */
export const STREAM_VERSION = 7;

// ── Caps ─────────────────────────────────────────────────────────────────────

/** `tag::MAX_FIELD_BYTES` — largest single length-prefixed byte field. */
export const MAX_FIELD_BYTES = 1 << 20;

/** `tag::MAX_ELEMENT_COUNT` — largest element count in a length-prefixed array. */
export const MAX_ELEMENT_COUNT = 1 << 16;

// ── Command tags ─────────────────────────────────────────────────────────────

export const CREATE_BUFFER_TAG = 0x00;
export const CREATE_SURFACE_TAG = 0x01;
export const CREATE_IMAGE_TAG = 0x02;
export const CREATE_IMAGE_VIEW_TAG = 0x03;
export const CREATE_SAMPLER_TAG = 0x04;
export const CREATE_BIND_GROUP_LAYOUT_TAG = 0x05;
export const CREATE_BIND_GROUP_TAG = 0x06;
export const CREATE_SHADER_MODULE_TAG = 0x07;
export const CREATE_PIPELINE_LAYOUT_TAG = 0x08;
export const CREATE_COMPUTE_PIPELINE_TAG = 0x09;
export const CREATE_GRAPHICS_PIPELINE_TAG = 0x0a;
// `request_readback` allocates a `ReadbackHandle` like every `create_*`, so it
// sits in the creation family rather than the device one — see `crcbl-webgpu`'s
// `tag` module.
export const REQUEST_READBACK_TAG = 0x0b;
// The offscreen twin of `CREATE_SURFACE_TAG`, in the creation family beside it —
// see `crcbl-webgpu`'s `tag` module. It carries only the surface handle: an
// offscreen target names no canvas key, and its ring's size and format arrive
// later with the swapchain, not the surface.
export const CREATE_OFFSCREEN_SURFACE_TAG = 0x0c;
// `create_query_set` allocates a `QuerySetHandle` from a descriptor, so it sits
// in the creation family for `REQUEST_READBACK_TAG`'s reason rather than in the
// query family — which holds the query *verbs* only. See `crcbl-webgpu`'s `tag`
// module.
export const CREATE_QUERY_SET_TAG = 0x0d;
export const DESTROY_BUFFER_TAG = 0x20;
export const DESTROY_SURFACE_TAG = 0x21;
export const DESTROY_IMAGE_TAG = 0x22;
export const DESTROY_IMAGE_VIEW_TAG = 0x23;
export const DESTROY_SAMPLER_TAG = 0x24;
export const DESTROY_BIND_GROUP_LAYOUT_TAG = 0x25;
export const DESTROY_BIND_GROUP_TAG = 0x26;
export const DESTROY_SHADER_MODULE_TAG = 0x27;
export const DESTROY_PIPELINE_LAYOUT_TAG = 0x28;
export const DESTROY_COMPUTE_PIPELINE_TAG = 0x29;
export const DESTROY_GRAPHICS_PIPELINE_TAG = 0x2a;
export const DESTROY_COMMAND_BUFFER_TAG = 0x2b;
export const DESTROY_READBACK_TAG = 0x2c;
export const DESTROY_QUERY_SET_TAG = 0x2d;
export const BEGIN_DEBUG_LABEL_TAG = 0x40;
export const BEGIN_RENDER_PASS_TAG = 0x41;
export const BIND_GRAPHICS_PIPELINE_TAG = 0x42;
export const BIND_GROUP_TAG = 0x43;
export const PUSH_CONSTANTS_TAG = 0x44;
// The encoder's lifecycle: opening the implicit-current encoder, closing a
// pass, and sealing the recorded buffer. `CreateCommandEncoder` names no handle
// and `Finish` names the caller-allocated command buffer — see `crcbl-webgpu`'s
// `Command` docs.
export const CREATE_COMMAND_ENCODER_TAG = 0x45;
export const END_RENDER_PASS_TAG = 0x46;
export const FINISH_TAG = 0x47;
// The compute-pass encoder state: opening a compute pass (label only — compute
// has no attachments), binding a compute pipeline, and closing the pass.
export const BEGIN_COMPUTE_PASS_TAG = 0x48;
export const END_COMPUTE_PASS_TAG = 0x49;
export const BIND_COMPUTE_PIPELINE_TAG = 0x4a;
// The documented no-op: it carries the barrier lists for wire fidelity, but the
// replayer records nothing because WebGPU tracks resource state itself.
export const PIPELINE_BARRIER_TAG = 0x4b;
// The dynamic viewport and scissor the render graph sets on every pass, recorded
// on the open render pass as `setViewport` / `setScissorRect`.
export const SET_VIEWPORT_TAG = 0x4c;
export const SET_SCISSOR_TAG = 0x4d;
// The index buffer for the UI pass's indexed draw, recorded on the open render
// pass as `setIndexBuffer`.
export const BIND_INDEX_BUFFER_TAG = 0x4e;
// The other two debug ops beside `BeginDebugLabel`: closing the region it opened
// (`popDebugGroup`, body-less) and a point-in-time marker (`insertDebugMarker`).
// The marker has its own tag because it opens no region — folding it onto the
// region's tag would leave an unbalanced group behind every marker.
export const END_DEBUG_LABEL_TAG = 0x4f;
export const INSERT_DEBUG_MARKER_TAG = 0x50;
// The dynamic stencil reference a pass sets before its masked draws, recorded on
// the open render pass as `setStencilReference`. Past the debug markers rather
// than beside the scissor because a tag byte is a wire value: the encoder family
// grows at its end so the committed fixture keeps meaning what it meant.
export const SET_STENCIL_REFERENCE_TAG = 0x51;
export const DRAW_TAG = 0x60;
// The indexed draw the UI pass records, on the open render pass as `drawIndexed`.
export const DRAW_INDEXED_TAG = 0x61;
// The indirect draws the geometry path records, on the open render pass. WebGPU's
// `drawIndirect`/`drawIndexedIndirect` are single-draw, so the replayer unrolls
// `draw_count` into that many calls at `offset + i * stride`.
export const DRAW_INDIRECT_TAG = 0x62;
export const DRAW_INDEXED_INDIRECT_TAG = 0x63;
// The dispatch family: the workgroup counts for a compute dispatch, inline or
// read out of a buffer. The indirect form is NOT unrolled — WebGPU's
// `dispatchWorkgroupsIndirect` is a single dispatch, so it carries no count and
// no stride.
export const DISPATCH_TAG = 0x70;
export const DISPATCH_INDIRECT_TAG = 0x71;
export const COPY_IMAGE_TO_BUFFER_TAG = 0x78;
// The buffer→buffer copy that carries a dispatch's storage-buffer output to a
// host-readable buffer — the only way a dispatch is observed.
export const COPY_BUFFER_TO_BUFFER_TAG = 0x79;
// The buffer→image upload copy and the image→image copy, plus a buffer fill
// WebGPU can only perform for the value zero (`clearBuffer`).
export const COPY_BUFFER_TO_IMAGE_TAG = 0x7a;
export const COPY_IMAGE_TO_IMAGE_TAG = 0x7b;
export const CLEAR_BUFFER_TAG = 0x7c;
// The host→buffer upload — `queue.writeBuffer` on the replayer, not an encoder
// op. In the copy-and-fill family because it is a queue-side data transfer, the
// upload counterpart of the copies.
export const WRITE_BUFFER_TAG = 0x7d;
// The query family: the verbs, not the set. `ResetQuerySet` is the documented
// no-op — WebGPU has no reset, and an unwritten query resolves to zero by
// specification — carried so a range naming a set the replayer does not hold is
// a message rather than a silence. `ResolveQuerySet` is the encoder's
// `resolveQuerySet`. `QueryResults` is the only one of the three that is
// *answered*, by a `QueryResults` reply naming its sequence.
export const RESET_QUERY_SET_TAG = 0x80;
export const RESOLVE_QUERY_SET_TAG = 0x81;
export const QUERY_RESULTS_TAG = 0x82;
// The presentation family: configuring a canvas swapchain, acquiring its frame,
// presenting (a no-op the browser composites on rAF), unconfiguring, and
// reconfiguring an already-configured swapchain in place.
export const CREATE_SWAPCHAIN_TAG = 0x88;
export const ACQUIRE_NEXT_FRAME_TAG = 0x89;
export const PRESENT_TAG = 0x8a;
export const DESTROY_SWAPCHAIN_TAG = 0x8b;
export const RECONFIGURE_SWAPCHAIN_TAG = 0x8c;
export const ENUMERATE_ADAPTERS_TAG = 0x90;
export const REQUEST_DEVICE_TAG = 0x91;
export const SURFACE_CAPS_TAG = 0x92;
// The device family: submission, the readback poll and the out-of-band error
// ask — the `Device` methods that make no object and release none.
export const SUBMIT_TAG = 0xa0;
export const POLL_READBACK_TAG = 0xa1;
export const TAKE_ERROR_TAG = 0xa2;

// ── Optional fields ──────────────────────────────────────────────────────────

export const ABSENT = 0;
export const PRESENT = 1;

// ── Enum code tables ─────────────────────────────────────────────────────────
//
// Indexed by wire code, so a gap is `undefined` and therefore an error. The
// names are the HAL's variant names, which is what makes a decoded stream
// readable without this file open beside it.

/** `tag::LOAD_OP_*`. */
export const LOAD_OP = ['Load', 'Clear', 'DontCare'];

/**
 * `tag::RESOURCE_STATE_*`.
 *
 * A barrier's `from`/`to` states. The whole vocabulary crosses even though a
 * `PipelineBarrier` is a no-op on WebGPU — the replayer records nothing, so a
 * state folded into a neighbour here would be a wire infidelity nothing
 * downstream could catch, and the `undefined` this table answers for an
 * unclaimed code is the only place it surfaces.
 */
export const RESOURCE_STATE = [
  'Undefined',
  'ShaderRead',
  'ShaderWrite',
  'ShaderReadWrite',
  'ColorAttachment',
  'DepthStencilWrite',
  'DepthStencilRead',
  'TransferSrc',
  'TransferDst',
  'IndirectArgument',
  'IndexBuffer',
  'HostRead',
  'Present',
];

/** `tag::STORE_OP_*`. */
export const STORE_OP = ['Store', 'Discard'];

/**
 * `tag::INDEX_FORMAT_*`.
 *
 * Carried by a `BindIndexBuffer`. The two widths cross as their own code — a
 * fold between them is an index buffer read at the wrong stride, not a refusal.
 */
export const INDEX_FORMAT = ['Uint16', 'Uint32'];

/** `tag::MEMORY_*`. */
export const MEMORY_LOCATION = ['DeviceLocal', 'HostUpload', 'HostReadback'];

/**
 * `tag::QUERY_KIND_*`.
 *
 * All three cross although `GPUQueryType` is exactly `'occlusion'` and
 * `'timestamp'`: the seam refuses the other two at `create_query_set`, and the
 * wire carries what the caller wrote so that a fold between the codes decodes to
 * a different command rather than creating the wrong pool. `gpu-replay.js` is
 * where each refusal is named.
 */
export const QUERY_KIND = ['Timestamp', 'Occlusion', 'PipelineStatistics'];

/**
 * `tag::IMAGE_TYPE_*`.
 *
 * A GAP HERE IS THE COSTLIEST GAP IN THIS FILE. `Extent3d.depthOrLayers` is the
 * depth for `D3` and the array-layer count for everything else, so the same
 * three numbers describe two different images depending only on this byte —
 * a 64-deep volume against 64 flat slices, with mip chains of seven levels and
 * three. Nothing downstream can tell them apart, because the bytes are
 * identical; the `undefined` this table answers with for an unclaimed code is
 * the only place the difference is visible.
 */
export const IMAGE_TYPE = ['D1', 'D2', 'D3'];

/**
 * `tag::IMAGE_VIEW_TYPE_*`.
 *
 * A separate table from {@link IMAGE_TYPE} and not a superset of it, because
 * the HAL keeps them separate: a view reinterprets its image's dimensionality,
 * so the two fields of a create pair legitimately disagree.
 *
 * `D2`/`D2Array` and `Cube`/`CubeArray` are adjacent codes, and each member of
 * a pair accepts exactly the `baseLayer` and `layerCount` the other does — so a
 * code read one along builds a view rather than refusing one, and a cube map's
 * six faces become six unrelated slices.
 */
export const IMAGE_VIEW_TYPE = [
  'D1',
  'D2',
  'D2Array',
  'Cube',
  'CubeArray',
  'D3',
];

/**
 * `tag::FILTER_MODE_*`.
 *
 * Two rows, and read **three times per sampler** — `magFilter`, `minFilter` and
 * `mipFilter` are three of these bytes back to back. That is what makes so small
 * a table worth writing out rather than reading as a boolean: with two variants
 * there is no unclaimed code to land on, so a byte read out of position decodes
 * to a filter rather than to an error, and a sampler that filters correctly when
 * magnifying and not when minifying looks like a texture that is merely soft.
 */
export const FILTER_MODE = ['Nearest', 'Linear'];

/**
 * `tag::SAMPLER_ADDRESS_*`.
 *
 * {@link FILTER_MODE}'s hazard with four rows: `addressMode` is three of these
 * bytes in a row, for U, V and W.
 *
 * `ClampToEdge` and `ClampToBorder` are the pair a gap would cost the most,
 * because they agree everywhere but the edge texel — one repeats it outwards and
 * the other fetches transparent black, so the wrong one of the two bleeds an
 * atlas's neighbour into every seam with nothing anywhere reporting an error.
 * They also part company at the backend: WebGPU has no border colour at all, so
 * `gpu-replay.js` refuses one of them and not the other.
 */
export const SAMPLER_ADDRESS_MODE = [
  'Repeat',
  'MirrorRepeat',
  'ClampToEdge',
  'ClampToBorder',
];

/**
 * `tag::COMPARE_OP_*` — what a hardware-PCF sampler compares with.
 *
 * `Greater` and `Less` are the row pair that must never fold. `crcbl_hal`'s
 * `CompareOp` names the comparison performed rather than what it means for
 * visibility, and under this engine's reversed-Z it is `Greater` that asks "is
 * the fragment closer than the stored caster?" — so a shadow sampler that got
 * `Less` instead lights exactly the surfaces that should be in shadow and
 * shadows the rest, every frame, with no error anywhere. A `GPUSampler` reports
 * nothing about the comparison it was built with either, so this table answering
 * `undefined` for a code it does not claim is the only place the difference is
 * visible.
 */
export const COMPARE_OP = [
  'Never',
  'Less',
  'Equal',
  'LessOrEqual',
  'Greater',
  'NotEqual',
  'GreaterOrEqual',
  'Always',
];

/**
 * `tag::PRIMITIVE_TOPOLOGY_*` — how vertices assemble into primitives.
 *
 * A gap costs a *strip* read as a *list* or the reverse: `LineStrip` folded into
 * `LineList` connects segments meant to be independent, and the primitive
 * assembles either way with nothing downstream refusing it. Read into
 * `GPUPrimitiveState.topology` by `gpu-replay.js`.
 */
export const PRIMITIVE_TOPOLOGY = [
  'PointList',
  'LineList',
  'LineStrip',
  'TriangleList',
  'TriangleStrip',
];

/**
 * `tag::FRONT_FACE_*` — which winding is front-facing.
 *
 * Two rows, and folded with {@link CULL_MODE} it decides which triangles
 * survive, so a winding read as its opposite culls exactly the faces that should
 * have been kept — a mesh inside-out, with the draw succeeding.
 */
export const FRONT_FACE = ['Ccw', 'Cw'];

/**
 * `tag::CULL_MODE_*` — which faces to discard.
 *
 * `Front` and `Back` are the pair a gap costs the most: they discard the same
 * amount and disagree only on which half, so a fold shows the far side of every
 * object and hides the near one — geometry turned inside out rather than an
 * error.
 */
export const CULL_MODE = ['None', 'Front', 'Back'];

/**
 * `tag::POLYGON_MODE_*` — fill or wireframe.
 *
 * `Line` is the one WebGPU cannot express — wireframe is `POLYGON_MODE_LINE`,
 * native-only — so it crosses verbatim and `gpu-replay.js` refuses it by name.
 * A gap folded into `Fill` would silently fill a wireframe pass the caller meant
 * to see through, the opposite of that loud refusal.
 */
export const POLYGON_MODE = ['Fill', 'Line'];

/**
 * `tag::STENCIL_OP_*` — a stencil operation on a test outcome.
 *
 * Read **six times per pipeline** — two `StencilFaceState`s, three ops each — so
 * an op out of position lands on a real op rather than an error. The clamp/wrap
 * pairs (`IncrementClamp`/`IncrementWrap`) agree until the value saturates and
 * then silently disagree, which no draw reports.
 */
export const STENCIL_OP = [
  'Keep',
  'Zero',
  'Replace',
  'Invert',
  'IncrementClamp',
  'DecrementClamp',
  'IncrementWrap',
  'DecrementWrap',
];

/**
 * `tag::BLEND_FACTOR_*` — a blend factor.
 *
 * Read four times per colour target with two {@link BLEND_OP}s interleaved, so a
 * factor out of position decodes to another factor. Each factor and its
 * `OneMinus` complement composite in exactly opposite directions, so a fold
 * inverts the blend and leaves a valid pipeline the browser accepts.
 */
export const BLEND_FACTOR = [
  'Zero',
  'One',
  'Src',
  'OneMinusSrc',
  'SrcAlpha',
  'OneMinusSrcAlpha',
  'Dst',
  'OneMinusDst',
  'DstAlpha',
  'OneMinusDstAlpha',
];

/**
 * `tag::BLEND_OP_*` — how blended terms combine.
 *
 * `Subtract` and `ReverseSubtract` swap which operand is subtracted from which,
 * so a target reads its own colour where it meant the destination's, and the
 * pipeline is valid either way. `Min`/`Max` ignore their factors while the
 * arithmetic ops do not, so a fold across the two groups also changes whether
 * the factors above matter at all.
 */
export const BLEND_OP = ['Add', 'Subtract', 'ReverseSubtract', 'Min', 'Max'];

/**
 * `tag::SAMPLE_TYPE_*` — what a sampled image's texels mean to the shader.
 *
 * The loudest failure of any table this size. `crcbl_hal` carries this field on
 * the *layout* rather than reading it off the bound view because **WebGPU
 * does**: `GPUTextureBindingLayout.sampleType` is a member of a bind group
 * layout entry, a depth-format view is only bindable through a slot that says
 * `'depth'`, and an `rg32float` one only through a slot that says
 * `'unfilterable-float'`. So the rows are not spellings of a preference — they
 * are different layouts, and a code folded into its neighbour produces one the
 * browser then refuses every bind group against, naming the group.
 */
export const SAMPLE_TYPE = ['Float', 'Depth', 'UnfilterableFloat'];

/**
 * `tag::BINDING_KIND_*`, and the one table here whose rows have **bodies**.
 *
 * Every other enum on this stream is a byte that names a value; this one is a
 * byte that names a *shape*, because `crcbl_hal::BindingKind`'s variants carry
 * data and the payloads are different lengths — one presence byte, two presence
 * bytes, two enum codes, or a presence byte and two enum codes. That is what
 * makes a fold here worse than anywhere
 * else in this file: a code read as its neighbour does not merely mis-name the
 * binding, it consumes the wrong number of bytes, and every field after it in
 * the entry — and every entry after that — decodes out of the wrong offsets and
 * still looks like a layout.
 *
 * The rows are read by {@link ByteReader#readBindingKind}, which is where the
 * bodies live; this table exists so the code and the name meet in one place and
 * so an unclaimed code is `undefined` rather than a row one along.
 */
export const BINDING_KIND = [
  'UniformBuffer',
  'StorageBuffer',
  'SampledImage',
  'StorageImage',
  'Sampler',
];

/**
 * `tag::BINDING_RESOURCE_*`, and the second table here whose rows have
 * **bodies** — `crcbl_hal::BindingResource`'s variants carry data.
 *
 * **A fold here is the most dangerous confusion on the seam.** A
 * `crcbl_core::Handle` carries no kind, so a buffer, a view and a sampler may
 * hold identical bits, and this byte is the *only* thing that says which of the
 * replayer's three resource tables a handle indexes: a `Sampler` read as an
 * `ImageView` binds a sampler where a texture belongs, which the browser refuses
 * naming the bind group rather than the entry. The bodies are also different
 * lengths — `Buffer` carries a handle and two `BigInt`s, the other two a bare
 * handle — so a code read as its neighbour consumes the wrong number of bytes and
 * lands the cursor inside the next entry.
 *
 * The rows are read by {@link ByteReader#readBindingResource}; this table exists
 * so the code and the name meet in one place and an unclaimed code is `undefined`
 * rather than a row one along.
 */
export const BINDING_RESOURCE = ['Buffer', 'ImageView', 'Sampler'];

/**
 * `tag::FORMAT_*`, code-indexed — the inverse of the table `gpu-reply.js`
 * exports, and not a second copy of it.
 *
 * The reply direction already carries formats and already keeps this mapping;
 * a table written out again here would be one more thing to keep in step with
 * `crates/crcbl-webgpu/src/tag.rs` and would drift from its twin rather than
 * from the Rust, which is worse — the fixture that pins one would not pin the
 * other. Inverting it costs a loop at module load and leaves a single place
 * where a code and a format meet.
 *
 * The names are therefore that table's spelling (`BGRA8_UNORM`) rather than the
 * HAL's (`Bgra8Unorm`), which is what the other tables here use. The reverse
 * lookup a replayer needs is the imported object itself.
 */
export const IMAGE_FORMAT = [];
for (const [name, code] of Object.entries(FORMAT)) IMAGE_FORMAT[code] = name;

/**
 * `tag::PRESENT_MODE_*`, code-indexed — the inverse of the {@link PRESENT_MODE}
 * table `gpu-reply.js` exports, for {@link IMAGE_FORMAT}'s reason: one place
 * where a code and a mode meet, so the two directions cannot drift.
 *
 * A gap answers `undefined` rather than a neighbour: `Fifo` is the mode every
 * surface is promised, so a drifted table folding an unknown code onto it would
 * be indistinguishable from a surface that genuinely offers only that.
 */
export const SWAPCHAIN_PRESENT_MODE = [];
for (const [name, code] of Object.entries(PRESENT_MODE))
  SWAPCHAIN_PRESENT_MODE[code] = name;

/**
 * `tag::COMPOSITE_ALPHA_*`, code-indexed — the inverse of the
 * {@link COMPOSITE_ALPHA} table `gpu-reply.js` exports, for {@link IMAGE_FORMAT}'s
 * reason.
 *
 * The two multiplied modes are adjacent codes and mean opposite things about the
 * colour channels, so folding an unknown code into either is a surface that
 * composites wrongly and never says why.
 */
export const SWAPCHAIN_COMPOSITE_ALPHA = [];
for (const [name, code] of Object.entries(COMPOSITE_ALPHA))
  SWAPCHAIN_COMPOSITE_ALPHA[code] = name;

// ── Bitflag tables ───────────────────────────────────────────────────────────
//
// In ascending bit order, which is the order a decoded flag list comes back in.
// Each bit is an explicit `1 << n` in `crcbl-hal`, so these are chosen wire
// values rather than declaration positions — the one place the encoding is
// allowed to mirror the Rust type directly.

/** `crcbl_hal::BufferUsage`. */
export const BUFFER_USAGE = [
  'TRANSFER_SRC',
  'TRANSFER_DST',
  'UNIFORM',
  'STORAGE',
  'INDEX',
  'INDIRECT',
  'DEVICE_ADDRESS',
  'QUERY_RESOLVE',
];

/**
 * `crcbl_hal::ShaderStages`.
 *
 * **Five bits, and the last two are the ones a browser cannot serve.** `MESH`
 * (1 << 3) and `TASK` (1 << 4) are real stages on this seam and WebGPU has no
 * `GPUShaderStage` bit for either, so they are refused by `gpu-replay.js` rather
 * than dropped here — a bitflags word goes over as `bits()` and comes back
 * through the equivalent of `from_bits`, and a stage silently missing from a
 * binding's visibility is a layout narrower than the one that was asked for.
 * The committed fixture carries a layout entry visible to each, which is what
 * holds this list at five rows rather than four.
 */
export const SHADER_STAGES = ['VERTEX', 'FRAGMENT', 'COMPUTE', 'MESH', 'TASK'];

/**
 * `crcbl_hal::BindingFlags` — descriptor-indexing behaviour for one binding.
 *
 * All three require `Features::DESCRIPTOR_INDEXING`, which no WebGPU device ever
 * reports: WebGPU has no bindless model at all. They are decoded rather than
 * waved through for the reason that type's own docs give — "a backend without it
 * must reject a layout that sets any of them rather than silently ignoring it: a
 * bindless array quietly downgraded to a fixed one reads garbage at index 4097"
 * — and the rejecting is `gpu-replay.js`'s, which can only refuse what it was
 * told.
 */
export const BINDING_FLAGS = [
  'PARTIALLY_BOUND',
  'UPDATE_AFTER_BIND',
  'VARIABLE_COUNT',
];

/** `crcbl_hal::ImageUsage`. */
export const IMAGE_USAGE = [
  'TRANSFER_SRC',
  'TRANSFER_DST',
  'SAMPLED',
  'STORAGE',
  'COLOR_ATTACHMENT',
  'DEPTH_STENCIL_ATTACHMENT',
  'PRESENT',
];

/** `crcbl_hal::ImageAspect` — which planes of an image a view touches. */
export const IMAGE_ASPECT = ['COLOR', 'DEPTH', 'STENCIL'];

/**
 * `crcbl_hal::ColorWrites` — which channels a colour target writes.
 *
 * A bitflags word like the two above, decoded to flag names in ascending bit
 * order and strict against an unclaimed bit — `from_bits`, never
 * `from_bits_truncate` — so a channel the encoder meant is never dropped. Each
 * bit maps to a `GPUColorWrite` bit in `gpu-replay.js`; the fixture carries one
 * `ALL` target and one `R | G` target, so a table narrower than Rust's refuses
 * the fixture.
 */
export const COLOR_WRITES = ['R', 'G', 'B', 'A'];

/**
 * Every bit `crcbl_hal::Features` claims — `Features::all().bits()`.
 *
 * A MASK RATHER THAN A NAME TABLE, and the one bitflags field here that gets
 * one. The other two decode to lists of flag names, which is what makes a
 * decoded stream readable; a row per flag for this one would be one more thing
 * per flag to keep in step with `crcbl-hal` for a value nothing
 * downstream reads by name — `gpu-replay.js` maps *bits* to `GPUFeatureName`s.
 *
 * It is still checked rather than waved through, because the seam's rule is
 * `from_bits` and never `from_bits_truncate`: an unclaimed bit is a build that
 * knows a flag this one does not, and dropping it would turn a feature the
 * caller required into one nobody asked for. The mask is held honest from
 * outside — the committed fixture carries a `RequestDevice` whose optional word
 * is `Features::all()`, so a mask narrower than Rust's refuses the fixture and
 * `stream-decode.mjs` goes red.
 */
export const FEATURES_CLAIMED = (1n << 29n) - 1n;
