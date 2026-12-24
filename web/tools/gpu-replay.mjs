#!/usr/bin/env node
// The replayer, driven under node against a `navigator.gpu` that is not one.
//
// `web/engine/gpu-replay.js` is the half of this seam that actually calls the
// browser, and calling the browser is exactly what no check in CI can do. What
// *can* be checked without one, and is checked here, is everything around that
// call: which command it answers, which sequence the answer names, that the
// answer is not available on the frame that asked for it, and that every way of
// getting no adapter still produces a reply rather than silence.
//
// WHY THAT LAST ONE IS THE POINT. A dropped reply is a command wasm waits on for
// ever — the one unrecoverable bug this channel can have. There are four ways to
// fail to get an adapter: the promise resolves `null`, the promise rejects,
// `navigator.gpu` is absent altogether, and the reason string is too long for
// the writer's cap. Each is driven below, and each has to end with a reply.
//
// AND THE DEVICE REQUEST HAS ITS OWN, which is why it has a section of its own:
// an adapter id nothing enumerated, a required feature with no `GPUFeatureName`
// at all, a required feature whose name exists and whose adapter does not have
// it, and a `requestDevice` that simply rejects. The first three are refused
// *before* the browser is asked — each is something WebGPU cannot be told — and
// every case still answers. A `compatible_surface` is the one that is **not**
// refused: WebGPU has no surface-specific device, so it is dropped and the
// request reaches the browser like any other, which its own check confirms.
//
// THE SURFACE COMMANDS ANSWER NOTHING, so what is checked about them is what
// they did rather than what they replied: that `CreateSurface` resolved the
// canvas its own `canvasId` named — a registry with one canvas in it would pass
// against a replayer that ignored the key altogether, so there are two — that it
// asked that canvas for `'webgpu'`, that it did **not** configure the context it
// got, that a `DestroySurface` for a handle nothing created is a no-op, and that
// one for a live handle lets go. A canvas the registry does not have is the
// failure this seam has no reply channel for, and the check below is that it
// throws rather than carrying on with a handle wasm believes in.
//
// THE BUFFER PAIR ANSWERS NOTHING EITHER, and what is checked about it is what
// reached the device: that a `BufferDesc`'s four fields become a
// `GPUBufferDescriptor`'s three, that the usage word and the memory location
// both land in `usage` and that the flags with no WebGPU bit are refused rather
// than dropped, and that a destroy releases the `GPUBuffer` as well as the slot.
// Where a creation cannot happen at all there is no reply to carry the reason,
// so the reason goes to the replayer's `take_error` queue — and every way of
// failing is driven below, because an error that goes nowhere is the same bug as
// a dropped reply one seam over.
//
// THE IMAGE PAIR AND THE VIEW PAIR ANSWER NOTHING EITHER, and they are where
// the translations get interesting: `ImageDesc`'s fields become a
// `GPUTextureDescriptor`'s, three of them through tables that lose
// something, and `ImageViewDesc`'s range becomes members WebGPU wants *absent*
// rather than numbered. Each table is driven row by row below against values
// written out here, and each refusal — a usage flag with no bit, a format this
// device did not enable, an aspect combination WebGPU has no word for, a
// dimensionality no table claims — is driven through a command and read back out
// of the `take_error` queue.
//
// AND A VIEW NAMES AN IMAGE, which is the one lookup any of these commands
// makes: a `GPUTextureView` comes from the texture and not from the device, so a
// `CreateImageView` whose image handle resolves to nothing has nothing to call.
// All three ways it can — never created, destroyed, a generation the slot has
// moved past — are driven here, and every one of them has to reach the error
// queue **without throwing**: a throw would abandon the rest of the frame over a
// far side that got its ordering wrong.
//
// AND THE TABLE UNDER BOTH PAIRS IS THE SAME ONE, which is what the generation
// checks here are about. A handle is `{ index, generation }` so that a stale one
// is detectable; the checks below produce a stale one deliberately — an index
// reissued at a higher generation — and insist that a destroy naming it releases
// nothing.
//
// AND THE SAMPLER PAIR ANSWERS NOTHING EITHER, and is the one where what is
// checked here is nearly all there is: a `GPUSampler` reports its `label` and
// nothing else, so no browser can be asked afterwards whether its filters,
// address modes or clamps are the ones the seam sent. What this file checks is
// the `GPUSamplerDescriptor` the device was *handed* — which is where the three
// decisions live that a `GPUSamplerDescriptor` forces and no other descriptor
// here does: an address mode WebGPU has no word for, a "no limit" sentinel whose
// WebGPU spelling is an explicit number rather than an absent member — the exact
// opposite of the view's range, one command earlier — and a float narrowed to a
// `GPUSize32` whose validity depends on the filters beside it. Each of the three
// is driven case by case below, and each refusal is read back out of the
// `take_error` queue.
//
// THE CAPABILITY QUERY IS THE THIRD COMMAND WITH A REPLY, and the only one
// answered inside the call — WebGPU has no asynchronous capability query, and
// hardly a synchronous one either. So almost every field of that record is a
// decision about what a browser can honestly claim rather than something it
// said, and each is read back out of the buffer and compared against a number
// spelled out here. The one field WebGPU does answer is checked against two
// different stub browsers, because a list written out as a constant cannot move
// when the browser's answer moves. Its two refusals — a surface with no context
// here, an adapter no enumeration granted — are checked to be *replies*: a throw
// would lose the frame over what `Instance::surface_caps` calls an ordinary step
// of adapter selection.
//
// THE OTHER CLAIM THIS SECTION MAKES is that a device's capabilities are the
// device's. The stub adapter's limits and the stub device's differ in every
// member and their feature sets differ too, so a replayer that built its reply
// from the adapter it opened — the obvious mistake, since the adapter is right
// there — produces different numbers rather than plausible ones.
//
// WHAT THIS DOES *NOT* CHECK, so nobody reads more into a green run than is
// there. The expected bytes below are built with the same `ReplyWriter` the
// replayer uses, so this says nothing about the reply *format* — a tag or a
// field order wrong in `gpu-reply.js` would produce matching bytes on both
// sides here. That is `reply-encode.mjs`'s job, against the fixture Rust
// commits. What is not circular is everything this file is actually about: the
// replayer's choice of reply, of sequence, and of when.
//
// The command stream it replays is the committed fixture rather than a
// hand-built buffer, so the command it dispatches on is one the Rust encoder
// really wrote.
//
// Usage:
//   node web/tools/gpu-replay.mjs [path-to-fixture.bin]

import { readFile } from 'node:fs/promises';

import { say, warn } from './browser-launch.mjs';
import { decodeStream } from '../engine/gpu-stream.js';
import { FROM_FIXTURE, frameOf } from './gpu-replay/stubs.mjs';
import {
  check,
  emptyPipelineLayoutAt,
  failures,
} from './gpu-replay/harness.mjs';
import { runSession } from './gpu-replay/session.mjs';
import { runBuffers } from './gpu-replay/buffers.mjs';
import { runImages } from './gpu-replay/images.mjs';
import { runPipelines } from './gpu-replay/pipelines.mjs';
import { runPasses } from './gpu-replay/passes.mjs';
import { runTransfers } from './gpu-replay/transfers.mjs';
import { runCapabilities } from './gpu-replay/capabilities.mjs';

/** The fixture `crcbl-webgpu`'s `fixture.rs` writes. */
const FIXTURE = new URL(
  '../../crates/crcbl-webgpu/tests/fixtures/canonical-stream.bin',
  import.meta.url
);

async function main() {
  const override = process.argv.slice(2).find((arg) => !arg.startsWith('--'));
  const path = override === undefined ? FIXTURE : override;
  const fixture = new Uint8Array(await readFile(path));
  // Caught for `stream-decode.mjs`'s reason: a decoder that has drifted from
  // the fixture refuses it outright, and nothing below this line means anything
  // once it has. That is that tool's failure to report, not this one's, so it
  // lands as one named check rather than as a stack trace out of a file this
  // suite is not testing.
  /** @type {object[]} */
  let commands;
  try {
    commands = decodeStream(fixture);
  } catch (error) {
    check(false, `the fixture decodes at all (threw ${String(error)})`);
    warn(`\ngpu-replay: FAILED (${failures.length})`);
    process.exit(1);
  }

  say(
    `gpu-replay: ${override ?? FIXTURE.pathname} (${commands.length} commands)`
  );

  // ---- the command this replays is one the Rust encoder writes -------------
  const enumerateAt = commands.findIndex(
    (command) => command.name === 'EnumerateAdapters'
  );
  check(
    enumerateAt >= 0,
    `the committed stream carries an EnumerateAdapters (at ${enumerateAt})`
  );
  const enumerate = commands[enumerateAt];
  FROM_FIXTURE.enumerate = enumerate;

  // The device request the fixture carries with an adapter id an enumeration
  // can actually have granted. The corpus holds two; the other names adapter 3
  // and a surface, and is used below for exactly those refusals.
  const requestDevice = commands.find(
    (command) => command.name === 'RequestDevice' && command.adapter === 0
  );
  check(
    requestDevice !== undefined,
    'the committed stream carries a RequestDevice for adapter 0'
  );
  FROM_FIXTURE.requestDevice = requestDevice;

  // The surface pair, from the fixture for the same reason and with the same
  // consequence: the canvas key replayed below is the `u32` the Rust encoder
  // wrote, not a number invented here.
  const createSurface = commands.find(
    (command) => command.name === 'CreateSurface'
  );
  const destroySurface = commands.find(
    (command) => command.name === 'DestroySurface'
  );
  check(
    createSurface !== undefined && destroySurface !== undefined,
    'the committed stream carries a CreateSurface and a DestroySurface'
  );
  FROM_FIXTURE.createSurface = createSurface;

  // The offscreen twin, from the fixture for the same reason: the surface handle
  // the ring is built under is the one the Rust encoder wrote, and it is a
  // different handle from the canvas surface's on purpose.
  const createOffscreenSurface = commands.find(
    (command) => command.name === 'CreateOffscreenSurface'
  );
  check(
    createOffscreenSurface !== undefined,
    'the committed stream carries a CreateOffscreenSurface'
  );

  // The capability query, from the fixture for the same reason again — and here
  // the point is what it does *not* carry: a decoder that still read a surface
  // and an adapter off the wire would hand this file an object with fields, and
  // the replay below would then be driven by something the encoder never wrote.
  const surfaceCaps = commands.find(
    (command) => command.name === 'SurfaceCaps'
  );
  check(
    surfaceCaps !== undefined,
    'the committed stream carries a SurfaceCaps'
  );
  FROM_FIXTURE.surfaceCaps = surfaceCaps;

  // The presentation family, from the fixture for the same reason: the format,
  // extent, image count, present mode and composite alpha replayed below are the
  // values the Rust encoder wrote, and the corpus's are deliberately non-default.
  const createSwapchain = commands.find(
    (command) => command.name === 'CreateSwapchain'
  );
  const acquireNextFrame = commands.find(
    (command) => command.name === 'AcquireNextFrame'
  );
  const presents = commands.filter((command) => command.name === 'Present');
  const destroySwapchain = commands.find(
    (command) => command.name === 'DestroySwapchain'
  );
  const reconfigureSwapchain = commands.find(
    (command) => command.name === 'ReconfigureSwapchain'
  );
  check(
    createSwapchain !== undefined &&
      acquireNextFrame !== undefined &&
      presents.length === 2 &&
      destroySwapchain !== undefined &&
      reconfigureSwapchain !== undefined,
    `the committed stream carries the presentation family (${presents.length} Presents)`
  );
  const [presentWithWaits, presentEmpty] = presents;

  // The buffer pair, from the fixture for the same reason again — and here it
  // buys three descriptors rather than one: the corpus carries a labelled
  // device-local buffer, an unlabelled host-upload one, and one whose size is
  // `u64::MAX`, which is the size no `GPUSize64` can carry exactly. Every
  // memory location and both label cases are therefore commands the Rust
  // encoder really wrote.
  const buffers = commands.filter((command) => command.name === 'CreateBuffer');
  const destroyBuffer = commands.find(
    (command) => command.name === 'DestroyBuffer'
  );
  check(
    buffers.length === 3 && destroyBuffer !== undefined,
    `the committed stream carries three CreateBuffers and a DestroyBuffer (${buffers.length} creates)`
  );
  const [deviceLocalBuffer, hostUploadBuffer, hostReadbackBuffer] = buffers;
  FROM_FIXTURE.createBuffer = deviceLocalBuffer;

  // The readback family, from the fixture for the same reason: the corpus
  // carries both `after` cases — a semaphore wait, which WebGPU has no way to
  // honour, and the `None` that maps onto `mapAsync` — plus the poll and the
  // destroy. Their handles and offsets are the Rust encoder's, so the checks
  // below replay what really crosses rather than a literal written here.
  const requestReadbacks = commands.filter(
    (command) => command.name === 'RequestReadback'
  );
  const pollReadback = commands.find(
    (command) => command.name === 'PollReadback'
  );
  const destroyReadback = commands.find(
    (command) => command.name === 'DestroyReadback'
  );
  check(
    requestReadbacks.length === 2 &&
      pollReadback !== undefined &&
      destroyReadback !== undefined,
    `the committed stream carries the readback family (${requestReadbacks.length} requests)`
  );
  const [readbackAfterSemaphore, readbackImmediate] = requestReadbacks;

  // The image commands, from the fixture for the same reason again — and here
  // the corpus buys the most of any command family: three images covering every
  // `ImageType`, six views covering every `ImageViewType`, both label cases, all
  // three aspect bits and the `ImageSubresourceRange::ALL` sentinel in each of
  // the two counts that can carry it. Every one of those is a row of a table
  // below, replayed as the Rust encoder wrote it.
  const images = commands.filter((command) => command.name === 'CreateImage');
  const views = commands.filter(
    (command) => command.name === 'CreateImageView'
  );
  const destroyImage = commands.find(
    (command) => command.name === 'DestroyImage'
  );
  const destroyImageView = commands.find(
    (command) => command.name === 'DestroyImageView'
  );
  check(
    images.length === 3 &&
      views.length === 6 &&
      destroyImage !== undefined &&
      destroyImageView !== undefined,
    `the committed stream carries three CreateImages, six CreateImageViews and a destroy for each (${images.length} images, ${views.length} views)`
  );
  // The sampler pair, from the fixture for the same reason again. The corpus
  // carries four, which is what the descriptor's shape costs: `mag`, `min` and
  // `mip` are three `FilterMode`s in a row with only two variants between them,
  // so no single command can make the trio distinct and three of these each put
  // the single `Linear` in a different slot. Between them they also spell every
  // `SamplerAddressMode` — including the one WebGPU cannot express — both
  // comparison cases and the two anisotropy values this backend has a rule for.
  const samplers = commands.filter(
    (command) => command.name === 'CreateSampler'
  );
  const destroySampler = commands.find(
    (command) => command.name === 'DestroySampler'
  );
  check(
    samplers.length === 4 && destroySampler !== undefined,
    `the committed stream carries four CreateSamplers and a DestroySampler (${samplers.length} creates)`
  );
  const [shadowSampler, borderSampler, coarseSampler, anisoSampler] = samplers;

  // The bind-group-layout pair, from the fixture for the same reason again — and
  // here the corpus buys the whole of the refusal set as well as the creation:
  // one layout holding every `BindingKind` WebGPU can express, one carrying the
  // portable bindless declaration, one with no entries at all, one with a fixed
  // array count, one visible to the two stages WebGPU has no bit for, and one
  // holding a pair of storage textures that differ only in `read_only`. Every
  // one of those is a branch below, replayed as the Rust encoder wrote it.
  const layouts = commands.filter(
    (command) => command.name === 'CreateBindGroupLayout'
  );
  const destroyLayout = commands.find(
    (command) => command.name === 'DestroyBindGroupLayout'
  );
  check(
    layouts.length === 6 && destroyLayout !== undefined,
    `the committed stream carries six CreateBindGroupLayouts and a DestroyBindGroupLayout (${layouts.length} creates)`
  );
  const [
    frameLayout,
    bindlessLayout,
    emptyLayout,
    arrayLayout,
    meshLayout,
    storageImageLayout,
  ] = layouts;

  // The bind-group pair, from the fixture for the same reason again. The corpus
  // carries two: one with a `variable_count` of `None` whose four entries use all
  // three `BindingResource` shapes and carry the `WHOLE_BUFFER` sentinel, and one
  // with `variable_count: Some(2)` and a non-zero `array_index` — the two things
  // WebGPU cannot express, driven as refusals below.
  const groups = commands.filter(
    (command) => command.name === 'CreateBindGroup'
  );
  const destroyGroup = commands.find(
    (command) => command.name === 'DestroyBindGroup'
  );
  check(
    groups.length === 2 && destroyGroup !== undefined,
    `the committed stream carries two CreateBindGroups and a DestroyBindGroup (${groups.length} creates)`
  );
  const [materialGroup, bindlessGroup] = groups;

  // The shader-module pair, from the fixture for the same reason again — and here
  // the corpus buys all four absence conventions across three modules: one with
  // every artifact non-trivial, one whose `wgsl` is `Some("")` (a valid empty
  // module this backend builds), and one whose `wgsl` is `None` (a module this
  // backend refuses, because a WebGPU device compiles only WGSL). Each is a
  // branch below, replayed as the Rust encoder wrote it.
  const shaders = commands.filter(
    (command) => command.name === 'CreateShaderModule'
  );
  const destroyShader = commands.find(
    (command) => command.name === 'DestroyShaderModule'
  );
  check(
    shaders.length === 3 && destroyShader !== undefined,
    `the committed stream carries three CreateShaderModules and a DestroyShaderModule (${shaders.length} creates)`
  );
  const [fullShader, emptyWgslShader, noWgslShader] = shaders;

  // The pipeline-layout pair, from the fixture for the same reason again — the
  // last thing a pipeline is built from. The corpus carries two: one whose set
  // list holds two bind-group layouts (which pins set order) with no push
  // constants, and one whose `push_constants` is `Some` — the case WebGPU cannot
  // express at all, driven as a refusal below.
  const pipelineLayouts = commands.filter(
    (command) => command.name === 'CreatePipelineLayout'
  );
  const destroyPipelineLayout = commands.find(
    (command) => command.name === 'DestroyPipelineLayout'
  );
  check(
    pipelineLayouts.length === 2 && destroyPipelineLayout !== undefined,
    `the committed stream carries two CreatePipelineLayouts and a DestroyPipelineLayout (${pipelineLayouts.length} creates)`
  );
  const [twoSetLayout, pushConstantLayout] = pipelineLayouts;

  // The compute-pipeline pair, from the fixture for the same reason again — the
  // first command that resolves handles into two *different* tables. The corpus
  // carries one create, whose `layout` and `module` name existing handles and
  // whose `workgroupSize` is the non-uniform `[8, 4, 2]`, and one destroy.
  const computePipeline = commands.find(
    (command) => command.name === 'CreateComputePipeline'
  );
  const destroyComputePipeline = commands.find(
    (command) => command.name === 'DestroyComputePipeline'
  );
  check(
    computePipeline !== undefined && destroyComputePipeline !== undefined,
    `the committed stream carries a CreateComputePipeline and a DestroyComputePipeline (${computePipeline ? 'found' : 'missing'})`
  );

  const graphicsPipeline = commands.find(
    (command) => command.name === 'CreateGraphicsPipeline'
  );
  const destroyGraphicsPipeline = commands.find(
    (command) => command.name === 'DestroyGraphicsPipeline'
  );
  check(
    graphicsPipeline !== undefined && destroyGraphicsPipeline !== undefined,
    `the committed stream carries a CreateGraphicsPipeline and a DestroyGraphicsPipeline (${graphicsPipeline ? 'found' : 'missing'})`
  );

  const [flatImage, volumeImage, lutImage] = images;
  const [
    cascadeView,
    volumeView,
    lutView,
    cubeView,
    cubeArrayView,
    stencilView,
  ] = views;

  const swapchainOffscreen = {
    ...createSwapchain,
    surface: createOffscreenSurface.surface,
  };
  const rasterFrame = (replayer) => {
    replayer.replay(frameOf(fullShader, 500n));
    replayer.replay(frameOf(emptyWgslShader, 501n));
    replayer.replay(
      frameOf(emptyPipelineLayoutAt(graphicsPipeline.layout), 502n)
    );
  };

  const ctx = {
    commands,
    enumerate,
    requestDevice,
    createSurface,
    destroySurface,
    createOffscreenSurface,
    surfaceCaps,
    createSwapchain,
    acquireNextFrame,
    destroySwapchain,
    reconfigureSwapchain,
    presentWithWaits,
    presentEmpty,
    swapchainOffscreen,
    destroyBuffer,
    deviceLocalBuffer,
    hostUploadBuffer,
    hostReadbackBuffer,
    pollReadback,
    destroyReadback,
    readbackAfterSemaphore,
    readbackImmediate,
    images,
    views,
    destroyImage,
    destroyImageView,
    flatImage,
    volumeImage,
    lutImage,
    cascadeView,
    volumeView,
    lutView,
    cubeView,
    cubeArrayView,
    stencilView,
    destroySampler,
    shadowSampler,
    borderSampler,
    coarseSampler,
    anisoSampler,
    destroyLayout,
    frameLayout,
    bindlessLayout,
    emptyLayout,
    arrayLayout,
    meshLayout,
    storageImageLayout,
    destroyGroup,
    materialGroup,
    bindlessGroup,
    destroyShader,
    fullShader,
    emptyWgslShader,
    noWgslShader,
    destroyPipelineLayout,
    twoSetLayout,
    pushConstantLayout,
    computePipeline,
    destroyComputePipeline,
    graphicsPipeline,
    destroyGraphicsPipeline,
    rasterFrame,
  };

  await runSession(ctx);
  await runBuffers(ctx);
  await runImages(ctx);
  await runPipelines(ctx);
  await runPasses(ctx);
  await runTransfers(ctx);
  await runCapabilities(ctx);

  if (failures.length > 0) {
    warn(`\ngpu-replay: FAILED (${failures.length})`);
    process.exit(1);
  }
  say('\ngpu-replay: OK');
}

await main();
