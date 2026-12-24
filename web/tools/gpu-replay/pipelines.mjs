// Bind-group layouts, bind groups, shader modules, pipeline layouts, and compute/graphics pipelines.

import { Replayer } from '../../engine/gpu-replay.js';
import {
  frameOf,
  handle,
  readyWithDevice,
  stubDevice,
  stubGpu,
} from './stubs.mjs';
import {
  BUFFER_WHOLE,
  check,
  checkEqual,
  emptyLayoutAt,
  storageBufferAt,
  sampledImageAt,
  viewOf,
  samplerAt,
  emptyPipelineLayoutAt,
  rasterReady,
} from './harness.mjs';

/**
 * @param {object} ctx Shared fixture commands and helpers from `gpu-replay.mjs`.
 */
export async function runPipelines(ctx) {
  const {
    commands,
    images,
    views,
    flatImage,
    cubeView,
    shadowSampler,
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
  } = ctx;

  // ---- the bind-group-layout pair ------------------------------------------
  //
  // The creation whose descriptor WebGPU has the least room for, and the first
  // whose body is a **list**. A `GPUBindGroupLayout` reports its `label` and
  // nothing else — no entries, no bindings, no visibility — so every claim below
  // is made against the `GPUBindGroupLayoutDescriptor` the device was *handed*,
  // as the sampler's are.
  {
    // **The whole descriptor, entry for entry**, from the fixture's long layout
    // — every `BindingKind` this backend can express, each with both values of
    // every `bool` it carries. Spelled out rather than derived: a list built by
    // calling the translation would agree with it whatever it said.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(frameLayout, 120n));
    checkEqual(
      device.createdLayouts,
      [
        {
          label: 'frame',
          entries: [
            {
              binding: 0,
              visibility: 0x1, // GPUShaderStage.VERTEX
              buffer: { type: 'read-only-storage', hasDynamicOffset: false },
            },
            {
              binding: 1,
              visibility: 0x4, // GPUShaderStage.COMPUTE
              buffer: { type: 'storage', hasDynamicOffset: true },
            },
            {
              binding: 2,
              visibility: 0x1 | 0x2,
              buffer: { type: 'uniform', hasDynamicOffset: true },
            },
            {
              binding: 3,
              visibility: 0x2, // GPUShaderStage.FRAGMENT
              buffer: { type: 'uniform', hasDynamicOffset: false },
            },
            {
              binding: 4,
              visibility: 0x2,
              texture: {
                sampleType: 'depth',
                viewDimension: '2d-array',
                multisampled: false,
              },
            },
            { binding: 5, visibility: 0x2, sampler: { type: 'comparison' } },
            {
              binding: 6,
              visibility: 0x2,
              texture: {
                sampleType: 'float',
                viewDimension: 'cube',
                multisampled: false,
              },
            },
            { binding: 7, visibility: 0x4, sampler: { type: 'filtering' } },
          ],
        },
      ],
      'a CreateBindGroupLayout reaches the device as one GPUBindGroupLayoutDescriptor'
    );
    const made = replayer.bindGroupLayouts.get(frameLayout.layout);
    check(
      made !== undefined && made.label === 'frame',
      `and the layout is findable at its handle with the label that was asked for (${JSON.stringify(made?.label)})`
    );
    check(
      replayer.bindGroupLayouts.get(
        handle(frameLayout.layout.index, frameLayout.layout.generation + 1)
      ) === undefined,
      'a lookup with a stale generation does not find the live layout'
    );
    check(
      !replayer.hasReplies &&
        replayer.inFlight === 0 &&
        replayer.pendingErrors === 0 &&
        replayer.takeError() === null,
      `a layout command queues no reply, starts nothing and reports no error (queued ${replayer.hasReplies}, in flight ${replayer.inFlight}, errors ${replayer.pendingErrors})`
    );
  }
  {
    // **THE ENTRIES KEEP THE SLICE'S ORDER AND ARE NOT KEYED BY BINDING
    // NUMBER.** `docs/browser.md` requires it because a
    // `VARIABLE_COUNT` entry must be *last in the slice* as well as
    // highest-numbered, and the fixture's storage-image layout is what makes it
    // checkable from this side: its two entries share binding 11 and differ in
    // exactly one field, so a replayer that built its list from a map keyed on
    // `binding` would hand the device one entry instead of two.
    //
    // It is driven exactly as the Rust encoder wrote it — no field replaced —
    // because a storage texture is now expressible, and the one field the two
    // entries differ in is `read_only`, which becomes the `access` asserted
    // below. So this check reads the ordering it is named for off the very
    // member the fold would corrupt.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(storageImageLayout, 121n));
    checkEqual(
      device.createdLayouts[0]?.entries?.map((entry) => [
        entry.binding,
        entry.storageTexture?.access,
        entry.storageTexture?.format,
        entry.storageTexture?.viewDimension,
      ]),
      [
        [11, 'write-only', 'rgba8unorm', '2d'],
        [11, 'read-only', 'rgba8unorm', '2d'],
      ],
      'two entries sharing a binding number both reach the device, in slice order'
    );
    check(
      replayer.bindGroupLayouts.get(storageImageLayout.layout) !== undefined &&
        replayer.takeError() === null,
      'and the layout is built: a duplicate binding is the browser’s to refuse, not this file’s'
    );
  }
  {
    // **THE `u32::MAX` COUNT IS REFUSED, AND SO IS EVERY OTHER COUNT BUT ONE.**
    // WebGPU core has no binding arrays: `GPUBindGroupLayoutEntry` has no
    // `count` member and no `GPUBindGroup` syntax fills one. Accepting either of
    // these and building a single-descriptor binding is the worst outcome
    // available — every later write to slot 1 upward would name a descriptor
    // that does not exist, and the browser would report it against the *bind
    // group* rather than against the layout that was wrong.
    //
    // The two carry different messages deliberately: the sentinel is the
    // portable bindless declaration and a fixed count is a caller asking for an
    // array of a size it knows, and a reader has to be able to tell which
    // arrived.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(arrayLayout, 122n));
    const fixed = replayer.takeError();
    // The bindless layout's own flags are refused before its count is reached,
    // so the sentinel is driven with them cleared — the count is what this check
    // is named for, and the flags have their own block below.
    const sentinelOnly = {
      ...bindlessLayout,
      entries: bindlessLayout.entries.map((entry) => ({ ...entry, flags: [] })),
    };
    replayer.replay(frameOf(sentinelOnly, 123n));
    const sentinel = replayer.takeError();
    check(
      device.createdLayouts.length === 0 &&
        replayer.bindGroupLayouts.size === 0 &&
        String(fixed).includes('64 descriptors') &&
        String(sentinel).includes('as many descriptors as the device can hold'),
      `a count that is not 1 is refused, and the u32::MAX sentinel says which it was (${JSON.stringify([fixed, sentinel])})`
    );
    check(
      arrayLayout.entries[0]?.count === 64 &&
        sentinelOnly.entries[1]?.count === 0xffff_ffff,
      `the commands under test really carry the counts (${arrayLayout.entries[0]?.count}, ${sentinelOnly.entries[1]?.count})`
    );
  }
  {
    // **EVERY `BindingFlags` IS REFUSED, AND THE REFUSAL NAMES THEM.** All three
    // require `Features::DESCRIPTOR_INDEXING`, which this backend never reports
    // because WebGPU has no bindless model at all — so a layout setting any of
    // them is one this seam cannot build. `BindingFlags`'s own docs make the
    // loudness obligatory: "a bindless array quietly downgraded to a fixed one
    // reads garbage at index 4097."
    //
    // Each flag on its own as well as the fixture's set of three, because one
    // standing for the others is a reading the loop would hide — and
    // `VARIABLE_COUNT` in particular is the one whose *ordering* rule this file
    // then does not have to re-check, precisely because it never gets this far.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(bindlessLayout, 124n));
    const all = replayer.takeError();
    const named = [];
    for (const [at, flag] of [
      'PARTIALLY_BOUND',
      'UPDATE_AFTER_BIND',
      'VARIABLE_COUNT',
    ].entries()) {
      replayer.replay(
        frameOf(
          {
            ...frameLayout,
            entries: [{ ...frameLayout.entries[0], flags: [flag] }],
          },
          BigInt(125 + at)
        )
      );
      named.push(String(replayer.takeError()));
    }
    check(
      device.createdLayouts.length === 0 &&
        replayer.bindGroupLayouts.size === 0 &&
        String(all).includes('BindingFlags::VARIABLE_COUNT') &&
        named.every((reason, at) =>
          reason.includes(
            `BindingFlags::${['PARTIALLY_BOUND', 'UPDATE_AFTER_BIND', 'VARIABLE_COUNT'][at]}`
          )
        ),
      `every BindingFlags is refused and named, one at a time and together (${JSON.stringify([all, ...named])})`
    );
  }
  {
    // **`MESH` AND `TASK` HAVE NO `GPUShaderStage` BIT AND ARE REFUSED**, which
    // is `ImageUsage::PRESENT`'s decision applied to a stage. Dropping the bit
    // would be worse than refusing: a layout narrower than the caller asked for
    // does not fail at creation, it fails at the *pipeline*, as a shader reading
    // a binding the layout says it may not see.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(meshLayout, 130n));
    const mesh = replayer.takeError();
    replayer.replay(
      frameOf({ ...meshLayout, entries: [meshLayout.entries[1]] }, 131n)
    );
    const task = replayer.takeError();
    check(
      device.createdLayouts.length === 0 &&
        replayer.bindGroupLayouts.size === 0 &&
        String(mesh).includes('ShaderStages::MESH') &&
        String(task).includes('ShaderStages::TASK'),
      `a visibility naming a stage WebGPU has no bit for is refused and named (${JSON.stringify([mesh, task])})`
    );
  }
  {
    // **A STORAGE TEXTURE IS EXPRESSIBLE AND STILL NOT UNCONDITIONAL**, which
    // is what replaced the flat refusal this block used to hold. WebGPU's
    // storage-binding format list is short — no sRGB, no depth or stencil, no
    // block-compressed format — and `GPUStorageTextureBindingLayout` forbids the
    // two cube view dimensions besides. Neither is a validation the browser does
    // early: it answers a bad layout with an object and an error a turn of the
    // event loop later, so the handle would be filed and every bind group made
    // against it would fail instead, naming the group.
    //
    // Driven off the fixture's own layout with one field moved at a time, so
    // each refusal is the field it names and not a second one riding along.
    const forbidden = [
      ['RGBA8_UNORM_SRGB', {}, 'rgba8unorm-srgb'],
      ['D32_FLOAT', {}, 'depth32float'],
      ['BC7_RGBA_UNORM', {}, 'bc7-rgba-unorm'],
      // The one that is only *nearly* allowed: WebGPU gates it behind the
      // `bgra8unorm-storage` feature, which the seam has no bit to ask for.
      ['BGRA8_UNORM', {}, 'bgra8unorm'],
      ['RGBA8_UNORM', { viewType: 'Cube' }, 'cube'],
      ['RGBA8_UNORM', { viewType: 'CubeArray' }, 'cube-array'],
    ];
    const refused = [];
    for (const [format, override, phrase] of forbidden) {
      const { replayer, device } = await readyWithDevice();
      replayer.replay(
        frameOf(
          {
            ...storageImageLayout,
            entries: [
              {
                ...storageImageLayout.entries[0],
                kind: {
                  ...storageImageLayout.entries[0].kind,
                  format,
                  ...override,
                },
              },
            ],
          },
          132n
        )
      );
      const reason = replayer.takeError();
      refused.push(
        device.createdLayouts.length === 0 &&
          replayer.bindGroupLayouts.size === 0 &&
          String(reason).includes('StorageImage') &&
          String(reason).includes(phrase)
          ? null
          : `${format}${JSON.stringify(override)}: ${JSON.stringify(reason)}`
      );
    }
    check(
      refused.every((wrong) => wrong === null),
      `a storage texture WebGPU forbids is refused by name (${JSON.stringify(refused.filter(Boolean))})`
    );
  }
  {
    // **AN EMPTY ENTRY LIST IS A LAYOUT**, which is the length a loop most
    // easily treats as nothing to do. WebGPU accepts one, and this seam has to
    // pass it on rather than skip the creation: the handle wasm allocated has to
    // hold something, or every bind group made against it fails instead.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(emptyLayout, 133n));
    checkEqual(
      device.createdLayouts,
      // A present-and-empty label, which is not an absent one: the fixture's
      // third layout carries `Some("")`.
      [{ label: '', entries: [] }],
      'a layout with no entries is created with an empty entry list'
    );
    check(
      replayer.bindGroupLayouts.get(emptyLayout.layout) !== undefined &&
        replayer.takeError() === null,
      'and it lands in the table like any other'
    );
  }
  {
    // **A destroy lets go of the layout, and there is nothing else to let go
    // of**: a `GPUBindGroupLayout` has no `destroy()`, so the slot is the whole
    // of the release. Both no-ops are driven, and the stale one first: the live
    // occupant of a reissued index must survive.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(frameLayout, 134n));
    const live = replayer.bindGroupLayouts.get(frameLayout.layout);
    const reissued = handle(
      frameLayout.layout.index,
      frameLayout.layout.generation + 1
    );
    let thrown = null;
    try {
      replayer.replay(frameOf({ ...destroyLayout, layout: reissued }, 135n));
      // …and the fixture's own destroy, whose handle no create here ever used.
      replayer.replay(frameOf(destroyLayout, 136n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        replayer.bindGroupLayouts.get(frameLayout.layout) === live &&
        replayer.bindGroupLayouts.size === 1,
      `a DestroyBindGroupLayout naming a stale generation or an empty slot is a no-op (${String(thrown)}, ${replayer.bindGroupLayouts.size} held)`
    );
    replayer.replay(
      frameOf({ ...destroyLayout, layout: frameLayout.layout }, 137n)
    );
    check(
      replayer.bindGroupLayouts.get(frameLayout.layout) === undefined &&
        replayer.bindGroupLayouts.size === 0,
      `and one naming the live handle lets go of it (${replayer.bindGroupLayouts.size} held)`
    );
  }
  {
    // **Six kinds, one set of handle bits.** The probe's layout carries the same
    // eight bytes as its sampler, its image, its view, its buffer and its
    // surface, deliberately — so this is the shape a replayer with one table
    // would break, and there are now six tables that must not see each other.
    const { replayer } = await readyWithDevice();
    const same = flatImage.image;
    replayer.replay(frameOf({ ...flatImage, image: same }, 138n));
    replayer.replay(frameOf({ ...cubeView, view: same, image: same }, 139n));
    replayer.replay(frameOf({ ...shadowSampler, sampler: same }, 140n));
    replayer.replay(frameOf({ ...frameLayout, layout: same }, 141n));
    const image = replayer.images.get(same);
    check(
      image !== undefined &&
        replayer.imageViews.get(same) !== undefined &&
        replayer.samplers.get(same) !== undefined &&
        replayer.bindGroupLayouts.get(same) !== undefined &&
        replayer.bindGroupLayouts.size === 1,
      `a layout may carry an image's, a view's and a sampler's handle bits without any table losing an entry (${replayer.images.size} images, ${replayer.imageViews.size} views, ${replayer.samplers.size} samplers, ${replayer.bindGroupLayouts.size} layouts)`
    );
    replayer.replay(frameOf({ ...destroyLayout, layout: same }, 142n));
    check(
      replayer.images.get(same) === image &&
        image.destroys === 0 &&
        replayer.samplers.get(same) !== undefined,
      `and destroying the layout leaves the image and the sampler alone (${image?.destroys} destroys)`
    );
  }
  {
    // **A layout command before any device opened**, and **a
    // `createBindGroupLayout` that throws** — the two failures every creation
    // here shares.
    const bare = new Replayer({ gpu: stubGpu(async () => null) });
    bare.replay(frameOf(frameLayout, 143n));
    const early = bare.takeError();

    const device = stubDevice([], {
      refuseLayouts: new Error('too many bind group layouts'),
    });
    const { replayer } = await readyWithDevice({ device });
    let thrown = null;
    try {
      replayer.replay(frameOf(frameLayout, 144n));
    } catch (error) {
      thrown = error;
    }
    const refused = replayer.takeError();
    check(
      bare.bindGroupLayouts.size === 0 &&
        String(early).includes('before any device opened') &&
        thrown === null &&
        replayer.bindGroupLayouts.size === 0 &&
        String(refused).includes('too many bind group layouts'),
      `a CreateBindGroupLayout with no device, and a createBindGroupLayout that throws, are both recorded rather than thrown on (${JSON.stringify([early, refused])}, ${String(thrown)})`
    );
  }

  // ---- the bind-group pair -------------------------------------------------
  //
  // The first creation that reads FOUR tables — its layout, and each entry's
  // resource out of the buffer, image-view or sampler table — and the first whose
  // entries carry handles into three different tables at once. A handle carries no
  // kind, so the entry's discriminant is the only thing that says which table an
  // id indexes; the checks below drive a group whose handles resolve, three that
  // name a missing resource of each kind, and the two shapes WebGPU cannot
  // express. A `GPUBindGroup` reports its `label` and nothing else, so every claim
  // is made against the `GPUBindGroupDescriptor` the device was *handed*, as the
  // sampler's and the layout's are.
  {
    // **THE HAPPY PATH: the fixture's material group, built against resources
    // created at the handles it names.** Every entry resolves against the right
    // table, the buffer offset and size reach the descriptor, and — the field
    // this whole command exists to put in front of a device — the `WHOLE_BUFFER`
    // sentinel reaches WebGPU as an *absent* `size` member rather than as
    // `18446744073709551615`, which is how WebGPU spells "to the end".
    const { replayer, device } = await readyWithDevice();
    const bufA = materialGroup.entries[0].resource.buffer;
    const bufB = materialGroup.entries[3].resource.buffer;
    const view = materialGroup.entries[1].resource.view;
    const sampler = materialGroup.entries[2].resource.sampler;
    const image = handle(220, 1);
    replayer.replay(frameOf(emptyLayoutAt(materialGroup.layout), 200n));
    replayer.replay(frameOf(storageBufferAt(bufA), 201n));
    replayer.replay(frameOf(storageBufferAt(bufB), 202n));
    replayer.replay(frameOf(sampledImageAt(image), 203n));
    replayer.replay(frameOf(viewOf(view, image), 204n));
    replayer.replay(frameOf(samplerAt(sampler), 205n));
    replayer.replay(frameOf(materialGroup, 206n));

    const bd = device.createdGroups[0];
    const built =
      device.createdGroups.length === 1 &&
      bd.layout === replayer.bindGroupLayouts.get(materialGroup.layout) &&
      bd.entries.length === 4 &&
      bd.entries[0].binding === 0 &&
      bd.entries[0].resource.buffer === replayer.buffers.get(bufA) &&
      bd.entries[0].resource.offset === 256 &&
      bd.entries[0].resource.size === 1024 &&
      bd.entries[1].binding === 1 &&
      bd.entries[1].resource === replayer.imageViews.get(view) &&
      bd.entries[2].binding === 2 &&
      bd.entries[2].resource === replayer.samplers.get(sampler) &&
      bd.entries[3].binding === 3 &&
      bd.entries[3].resource.buffer === replayer.buffers.get(bufB) &&
      bd.entries[3].resource.offset === 0;
    check(
      built,
      built
        ? 'a CreateBindGroup reaches the device as one GPUBindGroupDescriptor, each entry resolved against the right table'
        : `the built descriptor is not what was asked for (${JSON.stringify(bd, (_, v) => (typeof v === 'bigint' ? String(v) : v))})`
    );
    // **The sentinel, on its own line.** A real numbered size passes through and
    // the sentinel becomes an absent member — a check on both, because a
    // translation that omitted *every* size, or passed the max integer on, would
    // fail one half or the other.
    check(
      bd.entries[0].resource.size === 1024 &&
        !('size' in bd.entries[3].resource) &&
        materialGroup.entries[3].resource.size === BUFFER_WHOLE,
      `WHOLE_BUFFER resolves to an absent size member while a real size passes through (${'size' in bd.entries[3].resource}, ${materialGroup.entries[3].resource.size})`
    );
    check(
      replayer.bindGroups.get(materialGroup.group) !== undefined &&
        !replayer.hasReplies &&
        replayer.takeError() === null,
      `and the group lands in its table, queues no reply and reports no error (queued ${replayer.hasReplies})`
    );
  }
  {
    // **A `variable_count` of `Some` is refused — a runtime-sized array WebGPU
    // has none of.** It could only pair with a `VARIABLE_COUNT` layout, which the
    // layout command already refuses, so it never reaches a layout this replayer
    // holds, and refusing it here is the only honest answer. Refused *before* the
    // layout is even looked up.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(bindlessGroup, 210n));
    const reason = replayer.takeError();
    check(
      device.createdGroups.length === 0 &&
        replayer.bindGroups.size === 0 &&
        bindlessGroup.variableCount === 2 &&
        String(reason).includes('variable_count') &&
        String(reason).includes('runtime-sized'),
      `a Some variable_count is refused as a runtime-sized array (${JSON.stringify(reason)})`
    );
  }
  {
    // **A non-zero `array_index` is refused — the bindless write path, which
    // WebGPU cannot express.** A `GPUBindGroupEntry` indexes by `binding` only,
    // and slice 5d refused every layout with a count above one, so no layout this
    // replayer holds could accept an element past the first. Driven with the
    // fixture's bindless group and its `variable_count` cleared. Its layout and
    // both the views its two entries name are created first, so the refusal is the
    // `array_index` on the *second* entry and not a missing layout or a missing
    // resource on the first — which resolves cleanly at `array_index` 0.
    const { replayer, device } = await readyWithDevice();
    const image = handle(230, 1);
    replayer.replay(frameOf(emptyLayoutAt(bindlessGroup.layout), 218n));
    replayer.replay(frameOf(sampledImageAt(image), 219n));
    replayer.replay(
      frameOf(viewOf(bindlessGroup.entries[0].resource.view, image), 220n)
    );
    replayer.replay(
      frameOf(viewOf(bindlessGroup.entries[1].resource.view, image), 220n)
    );
    replayer.replay(frameOf({ ...bindlessGroup, variableCount: null }, 221n));
    const reason = replayer.takeError();
    check(
      device.createdGroups.length === 0 &&
        replayer.bindGroups.size === 0 &&
        bindlessGroup.entries[1].arrayIndex === 1 &&
        String(reason).includes('array index') &&
        String(reason).includes('binding only'),
      `a non-zero array_index is refused as the bindless write path WebGPU has no syntax for (${JSON.stringify(reason)})`
    );
  }
  {
    // **A handle that resolves to nothing goes to the error queue and names which
    // resource and which kind** — `#createImageView`'s judgement applied to three
    // tables at once, and never a throw: a bind group naming a stale handle is a
    // far side that got its ordering wrong, and taking the frame down would
    // abandon every command after it. One case per table, plus the layout, plus
    // a discriminant no arm claims.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(emptyLayoutAt(handle(50, 1)), 230n));
    const against = (resource) => ({
      name: 'CreateBindGroup',
      group: handle(60, 1),
      label: null,
      layout: handle(50, 1),
      entries: [{ binding: 0, arrayIndex: 0, resource }],
      variableCount: null,
    });
    let thrown = null;
    let noBuffer;
    let noView;
    let noSampler;
    let noKind;
    let noLayout;
    try {
      replayer.replay(
        frameOf(
          against({
            name: 'Buffer',
            buffer: handle(70, 7),
            offset: 0n,
            size: 16n,
          }),
          231n
        )
      );
      noBuffer = replayer.takeError();
      replayer.replay(
        frameOf(against({ name: 'ImageView', view: handle(71, 7) }), 232n)
      );
      noView = replayer.takeError();
      replayer.replay(
        frameOf(against({ name: 'Sampler', sampler: handle(72, 7) }), 233n)
      );
      noSampler = replayer.takeError();
      // A discriminant no arm claims — the decoder refuses this before replay, so
      // it can only arrive from a bug, and the arm is here to name it rather than
      // bind it as a neighbour.
      replayer.replay(frameOf(against({ name: 'Nonsense' }), 234n));
      noKind = replayer.takeError();
      // …and the layout itself missing, which is looked up before any entry.
      replayer.replay(
        frameOf(
          {
            name: 'CreateBindGroup',
            group: handle(61, 1),
            label: null,
            layout: handle(99, 9),
            entries: [],
            variableCount: null,
          },
          235n
        )
      );
      noLayout = replayer.takeError();
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        replayer.bindGroups.size === 0 &&
        String(noBuffer).includes('no live buffer') &&
        String(noView).includes('no live image view') &&
        String(noSampler).includes('no live sampler') &&
        String(noKind).includes('BindingResource::Nonsense') &&
        String(noLayout).includes('no live bind group layout'),
      `an unresolvable buffer, view, sampler, discriminant or layout each names itself without throwing (${String(thrown)}, ${JSON.stringify([noBuffer, noView, noSampler, noKind, noLayout])})`
    );
  }
  {
    // **A bind group may carry its layout's handle bits.** The probe files six
    // kinds under one set of bits, deliberately, so this is the shape a replayer
    // with one table would break: the group is built against a layout whose handle
    // is the same eight bytes, and both tables keep their entry.
    const { replayer } = await readyWithDevice();
    const same = handle(1, 1);
    replayer.replay(frameOf(emptyLayoutAt(same), 240n));
    replayer.replay(
      frameOf(
        {
          name: 'CreateBindGroup',
          group: same,
          label: null,
          layout: same,
          entries: [],
          variableCount: null,
        },
        241n
      )
    );
    check(
      replayer.bindGroupLayouts.get(same) !== undefined &&
        replayer.bindGroups.get(same) !== undefined &&
        replayer.bindGroupLayouts.size === 1 &&
        replayer.bindGroups.size === 1,
      `a bind group may carry its layout's handle bits without either table losing an entry (${replayer.bindGroupLayouts.size} layouts, ${replayer.bindGroups.size} groups)`
    );
  }
  {
    // **A destroy lets go of the group, and there is nothing else to let go of**:
    // a `GPUBindGroup` has no `destroy()`, so the slot is the whole of the
    // release. Both no-ops are driven, and the stale one first: the live occupant
    // of a reissued index must survive.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(emptyLayoutAt(handle(50, 1)), 250n));
    const group = handle(60, 1);
    replayer.replay(
      frameOf(
        {
          name: 'CreateBindGroup',
          group,
          label: null,
          layout: handle(50, 1),
          entries: [],
          variableCount: null,
        },
        251n
      )
    );
    const live = replayer.bindGroups.get(group);
    const reissued = handle(group.index, group.generation + 1);
    let thrown = null;
    try {
      replayer.replay(frameOf({ ...destroyGroup, group: reissued }, 252n));
      // …and the fixture's own destroy, whose handle no create here ever used.
      replayer.replay(frameOf(destroyGroup, 253n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        replayer.bindGroups.get(group) === live &&
        replayer.bindGroups.size === 1,
      `a DestroyBindGroup naming a stale generation or an empty slot is a no-op (${String(thrown)}, ${replayer.bindGroups.size} held)`
    );
    replayer.replay(frameOf({ ...destroyGroup, group }, 254n));
    check(
      replayer.bindGroups.get(group) === undefined &&
        replayer.bindGroups.size === 0,
      `and one naming the live handle lets go of it (${replayer.bindGroups.size} held)`
    );
  }
  {
    // **A bind group before any device opened**, and **a `createBindGroup` that
    // throws** — the two failures every creation here shares.
    const bare = new Replayer({ gpu: stubGpu(async () => null) });
    bare.replay(frameOf(materialGroup, 260n));
    const early = bare.takeError();

    const device = stubDevice([], {
      refuseGroups: new Error('too many bind groups'),
    });
    const { replayer } = await readyWithDevice({ device });
    replayer.replay(frameOf(emptyLayoutAt(handle(50, 1)), 261n));
    let thrown = null;
    try {
      replayer.replay(
        frameOf(
          {
            name: 'CreateBindGroup',
            group: handle(60, 1),
            label: null,
            layout: handle(50, 1),
            entries: [],
            variableCount: null,
          },
          262n
        )
      );
    } catch (error) {
      thrown = error;
    }
    const refused = replayer.takeError();
    check(
      bare.bindGroups.size === 0 &&
        String(early).includes('before any device opened') &&
        thrown === null &&
        replayer.bindGroups.size === 0 &&
        String(refused).includes('too many bind groups'),
      `a CreateBindGroup with no device, and a createBindGroup that throws, are both recorded rather than thrown on (${JSON.stringify([early, refused])}, ${String(thrown)})`
    );
  }

  // ---- the shader-module pair ----------------------------------------------
  {
    // **ONLY WGSL CROSSES TO THE BROWSER, AND EVERY OTHER ARTIFACT IS DROPPED.**
    // The full module carries `spirv`, `wgsl`, `msl` and `dxil`; a WebGPU device
    // compiles only WGSL, so what reaches `createShaderModule` is `{ label, code }`
    // and nothing else. The SPIR-V words, the MSL source and the DXIL containers
    // are for the Rust decoders — `crcbl-dx12` reads the DXIL, `crcbl-mtl` the MSL
    // — and have no WebGPU path, so they are read off the wire and then dropped.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(fullShader, 300n));
    checkEqual(
      device.createdShaderModules,
      [{ label: 'mesh.slang', code: fullShader.wgsl }],
      'a CreateShaderModule reaches the device as { label, code } with only its WGSL'
    );
    const made = replayer.shaderModules.get(fullShader.module);
    check(
      made !== undefined && made.label === 'mesh.slang',
      `and the module is findable at its handle with the label asked for (${JSON.stringify(made?.label)})`
    );
    check(
      replayer.shaderModules.get(
        handle(fullShader.module.index, fullShader.module.generation + 1)
      ) === undefined,
      'a lookup with a stale generation does not find the live module'
    );
    check(
      !replayer.hasReplies &&
        replayer.inFlight === 0 &&
        replayer.pendingErrors === 0 &&
        replayer.takeError() === null,
      `a shader-module command queues no reply, starts nothing and reports no error (queued ${replayer.hasReplies}, in flight ${replayer.inFlight}, errors ${replayer.pendingErrors})`
    );
  }
  {
    // **`Some("")` IS A VALID EMPTY MODULE AND BUILDS.** An empty WGSL string is a
    // module with no entry points — a real thing — and must not be confused with
    // `None`; a replayer that refused it would turn a real, if useless, module
    // into a failure the seam does not have. So `code: ''` reaches the device and
    // the module is filed, with nothing on the error queue.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(emptyWgslShader, 301n));
    checkEqual(
      device.createdShaderModules,
      [{ label: 'empty.wgsl', code: '' }],
      'a Some("") WGSL builds a module with no entry points rather than being refused'
    );
    check(
      replayer.shaderModules.get(emptyWgslShader.module) !== undefined &&
        replayer.takeError() === null,
      'the empty module is built and the device reported nothing'
    );
  }
  {
    // **A MODULE CARRYING NO WGSL IS REFUSED, BY NAME, AND NOTHING REACHES THE
    // DEVICE.** `ShaderModuleDesc::unusable`: a WebGPU backend compiles only WGSL,
    // and this module — `spirv` empty, `wgsl` `None`, `msl` `Some("")`, `dxil` one
    // pair — carries MSL and DXIL and no WGSL. Refused synchronously, as
    // `#createBuffer` refuses a usage WebGPU has no bit for, rather than built
    // empty: an empty module filed under the handle is a shader no pipeline can
    // use, and every pipeline naming it would fail with the reason nowhere near
    // the creation. The message names both sides of the gap.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(noWgslShader, 302n));
    const refused = replayer.takeError();
    check(
      device.createdShaderModules.length === 0 &&
        replayer.shaderModules.size === 0 &&
        typeof refused === 'string' &&
        refused.includes('can only compile WGSL') &&
        refused.includes('MSL and DXIL'),
      `a module with no WGSL is refused before the device is asked, naming what it was given (${JSON.stringify(refused)})`
    );
  }
  {
    // **A shader module before any device is refused, like every device method.**
    // `Device::create_shader_module` is a device method, so a stream carrying one
    // before its `RequestDevice` settled is asking the replayer for what it has
    // not got — recorded rather than thrown, for the buffer pair's reason.
    const bare = new Replayer({ gpu: stubGpu(async () => null) });
    bare.replay(frameOf(fullShader, 303n));
    const early = bare.takeError();
    check(
      typeof early === 'string' && early.includes('before any device opened'),
      `a shader module before a device is a device error, not a throw (${JSON.stringify(early)})`
    );
  }
  {
    // **THE DESTROYS: AN EMPTY SLOT IS A NO-OP AND A STALE GENERATION LEAVES THE
    // LIVE OCCUPANT ALONE.** `crcbl-render` leans on this destroy hardest — it
    // pre-allocates the handle, destroys it, and only then applies `?` — so a
    // destroy naming a generation the slot has moved past must not release the
    // reissued index's current module, and a destroy naming an empty slot must not
    // throw. Both are the one branch {@link HandleTable#remove} answers `undefined`
    // for.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(fullShader, 304n));
    const live = replayer.shaderModules.get(fullShader.module);
    const reissued = handle(
      fullShader.module.index,
      fullShader.module.generation + 1
    );
    let thrown = null;
    try {
      replayer.replay(frameOf({ ...destroyShader, module: reissued }, 305n));
      replayer.replay(frameOf(destroyShader, 306n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        live !== undefined &&
        replayer.shaderModules.get(fullShader.module) === live,
      `a stale-generation destroy leaves the live module and an empty-slot destroy does not throw (${String(thrown)})`
    );
    replayer.replay(
      frameOf({ ...destroyShader, module: fullShader.module }, 307n)
    );
    check(
      replayer.shaderModules.get(fullShader.module) === undefined,
      'and destroying the module by its own handle releases it'
    );
  }

  // ---- the pipeline-layout pair --------------------------------------------
  //
  // The last thing a pipeline is built from, and the second creation that reads
  // the bind-group-layout table: a pipeline layout's set list is what a shader's
  // `@group(n)` indexes. A `GPUPipelineLayout` reports its `label` and nothing
  // else — not its bind-group layouts, not its push-constant ranges (WebGPU has
  // none) — so every claim below is made against the `GPUPipelineLayoutDescriptor`
  // the device was *handed*, as the layout's and the group's are.
  {
    // **The set list resolves in order, and the layout builds.** The two
    // bind-group layouts the fixture's pipeline layout names are created first,
    // and the descriptor the device is handed carries the two resolved
    // `GPUBindGroupLayout` objects in set order — distinct objects, so a decoder
    // that reversed the list would be caught here rather than only at the shader.
    const { replayer, device } = await readyWithDevice();
    const [setA, setB] = twoSetLayout.bindGroupLayouts;
    replayer.replay(frameOf(emptyLayoutAt(setA), 320n));
    replayer.replay(frameOf(emptyLayoutAt(setB), 321n));
    replayer.replay(frameOf(twoSetLayout, 322n));
    const pd = device.createdPipelineLayouts[0];
    const built =
      device.createdPipelineLayouts.length === 1 &&
      pd.label === 'gbuffer' &&
      pd.bindGroupLayouts.length === 2 &&
      pd.bindGroupLayouts[0] === replayer.bindGroupLayouts.get(setA) &&
      pd.bindGroupLayouts[1] === replayer.bindGroupLayouts.get(setB) &&
      pd.bindGroupLayouts[0] !== pd.bindGroupLayouts[1] &&
      twoSetLayout.pushConstants === null;
    check(
      built,
      built
        ? 'a CreatePipelineLayout reaches the device as one GPUPipelineLayoutDescriptor, its set list resolved in order'
        : `the built descriptor is not what was asked for (${JSON.stringify(pd, (_, v) => (typeof v === 'bigint' ? String(v) : v))})`
    );
    check(
      replayer.pipelineLayouts.get(twoSetLayout.layout) !== undefined &&
        !replayer.hasReplies &&
        replayer.pendingErrors === 0 &&
        replayer.takeError() === null,
      `and the layout lands in its table, queues no reply and reports no error (queued ${replayer.hasReplies})`
    );
  }
  {
    // **A `Some` push-constant range is refused — WebGPU has no push constants at
    // all.** WGSL cannot express one, so `Features::PUSH_CONSTANTS` is never
    // reported and there is no `GPUPipelineLayout` member to carry the range;
    // `Device::create_pipeline_layout`'s own docs require this fail loudly rather
    // than dropping the writes later. Refused *before* the set list is looked up,
    // so the fixture's push-constant layout is driven with none of its set
    // layouts created and the refusal is still the push constants.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(pushConstantLayout, 323n));
    const reason = replayer.takeError();
    check(
      device.createdPipelineLayouts.length === 0 &&
        replayer.pipelineLayouts.size === 0 &&
        pushConstantLayout.pushConstants !== null &&
        String(reason).includes('push-constant range') &&
        String(reason).includes('no push constants'),
      `a Some push-constant range is refused as something WebGPU cannot express (${JSON.stringify(reason)})`
    );
  }
  {
    // **A set handle that resolves to nothing goes to the error queue and names
    // which set index** — `#createBindGroup`'s judgement applied to the set list,
    // and never a throw. Index 0 resolves and index 1 does not, so the message is
    // about set 1 and not a push-constant refusal or a wholly empty table.
    const { replayer, device } = await readyWithDevice();
    const present = handle(300, 1);
    const missing = handle(301, 7);
    replayer.replay(frameOf(emptyLayoutAt(present), 330n));
    let thrown = null;
    let reason = null;
    try {
      replayer.replay(
        frameOf(
          {
            name: 'CreatePipelineLayout',
            layout: handle(310, 1),
            label: null,
            bindGroupLayouts: [present, missing],
            pushConstants: null,
          },
          331n
        )
      );
      reason = replayer.takeError();
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        device.createdPipelineLayouts.length === 0 &&
        replayer.pipelineLayouts.size === 0 &&
        String(reason).includes('set 1') &&
        String(reason).includes('no live bind group layout'),
      `an unresolvable set handle is refused to the error queue naming its index, without throwing (${String(thrown)}, ${JSON.stringify(reason)})`
    );
  }
  {
    // **Destroys: a stale generation is a no-op that leaves the live occupant, and
    // an empty slot does not throw** — the ordinary case here, since every layout
    // the replayer refuses above leaves its handle empty for the caller to destroy
    // anyway.
    const { replayer } = await readyWithDevice();
    const [setA, setB] = twoSetLayout.bindGroupLayouts;
    replayer.replay(frameOf(emptyLayoutAt(setA), 340n));
    replayer.replay(frameOf(emptyLayoutAt(setB), 341n));
    replayer.replay(frameOf(twoSetLayout, 342n));
    const live = replayer.pipelineLayouts.get(twoSetLayout.layout);
    const stale = handle(
      twoSetLayout.layout.index,
      twoSetLayout.layout.generation + 1
    );
    let thrown = null;
    try {
      replayer.replay(
        frameOf({ ...destroyPipelineLayout, layout: stale }, 343n)
      );
      replayer.replay(frameOf(destroyPipelineLayout, 344n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        live !== undefined &&
        replayer.pipelineLayouts.get(twoSetLayout.layout) === live,
      `a stale-generation destroy leaves the live pipeline layout and an empty-slot destroy does not throw (${String(thrown)})`
    );
    replayer.replay(
      frameOf({ ...destroyPipelineLayout, layout: twoSetLayout.layout }, 345n)
    );
    check(
      replayer.pipelineLayouts.get(twoSetLayout.layout) === undefined,
      'and destroying the layout by its own handle releases it'
    );
  }

  // ---- the compute-pipeline pair -------------------------------------------
  //
  // The first command that resolves handles into two *different* non-buffer
  // tables: `layout` against the pipeline-layout table and `module` against the
  // shader-module table. A `GPUComputePipeline` reports its `label` and answers
  // `getBindGroupLayout(n)`; the descriptor the device is *handed* is what the
  // checks below read, as the layout's and the group's are — and the one field
  // that matters most about it is the one that is not there.
  //
  // The fixture's compute pipeline names `fullShader`'s module handle and
  // `twoSetLayout`'s layout handle, so those two are what the frame builds first.
  {
    // **The happy path: layout and module resolve, and the pipeline builds — with
    // NO workgroup-size member on the descriptor.** WebGPU reads the workgroup
    // size from the module's `@workgroup_size` and `GPUComputePipelineDescriptor`
    // has no member for it, so the replayer drops the field it carried; the
    // `compute` stage the device is handed is exactly `{ module, entryPoint }`,
    // its two resolved objects, and the two ids resolved out of two different
    // tables.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(fullShader, 400n));
    replayer.replay(
      frameOf(emptyPipelineLayoutAt(computePipeline.layout), 401n)
    );
    replayer.replay(frameOf(computePipeline, 402n));
    const pd = device.createdComputePipelines[0];
    const built =
      device.createdComputePipelines.length === 1 &&
      pd.label === 'cull' &&
      pd.layout === replayer.pipelineLayouts.get(computePipeline.layout) &&
      pd.compute.module ===
        replayer.shaderModules.get(computePipeline.module) &&
      pd.compute.entryPoint === computePipeline.entryPoint &&
      // The compute stage is its two members and nothing else — no workgroup size
      // smuggled inside it.
      Object.keys(pd.compute).sort().join(',') === 'entryPoint,module';
    check(
      built,
      built
        ? 'a CreateComputePipeline reaches the device with its layout and module resolved out of two different tables'
        : `the built descriptor is not what was asked for (${JSON.stringify(pd, (_, v) => (typeof v === 'bigint' ? String(v) : v))})`
    );
    // **The workgroup size is carried in Rust but not passed to WebGPU.** Asserted
    // on the descriptor built for the browser, at the top level and inside the
    // stage, because `GPUComputePipelineDescriptor` has no member for it — dropping
    // it changes nothing, unlike dropping a push-constant range.
    const dropped =
      !('workgroupSize' in pd) &&
      !('workgroup_size' in pd) &&
      !('workgroupSize' in pd.compute) &&
      !('workgroup_size' in pd.compute);
    check(
      dropped,
      dropped
        ? 'the workgroup size is carried on the wire and dropped rather than passed to createComputePipeline'
        : `a workgroup-size member reached the descriptor (${JSON.stringify(pd, (_, v) => (typeof v === 'bigint' ? String(v) : v))})`
    );
    check(
      replayer.computePipelines.get(computePipeline.pipeline) !== undefined &&
        !replayer.hasReplies &&
        replayer.pendingErrors === 0 &&
        replayer.takeError() === null,
      `and the pipeline lands in its table, queues no reply and reports no error (queued ${replayer.hasReplies})`
    );
  }
  {
    // **An unresolvable layout goes to the error queue naming the layout, and an
    // unresolvable module names the module — two DISTINCT messages.** This is the
    // whole reason the pair of tables is worth stating: a stale layout and a stale
    // module must not read the same in the log. Neither throws. The module is
    // built for the layout case and the layout for the module case, so each isolates
    // the one handle that could not be resolved.
    const layoutCase = await readyWithDevice();
    layoutCase.replayer.replay(frameOf(fullShader, 410n));
    let layoutThrew = null;
    let layoutReason = null;
    try {
      layoutCase.replayer.replay(frameOf(computePipeline, 411n));
      layoutReason = layoutCase.replayer.takeError();
    } catch (error) {
      layoutThrew = error;
    }

    const moduleCase = await readyWithDevice();
    moduleCase.replayer.replay(
      frameOf(emptyPipelineLayoutAt(computePipeline.layout), 420n)
    );
    let moduleThrew = null;
    let moduleReason = null;
    try {
      moduleCase.replayer.replay(frameOf(computePipeline, 421n));
      moduleReason = moduleCase.replayer.takeError();
    } catch (error) {
      moduleThrew = error;
    }

    const distinct =
      layoutThrew === null &&
      moduleThrew === null &&
      layoutCase.device.createdComputePipelines.length === 0 &&
      moduleCase.device.createdComputePipelines.length === 0 &&
      layoutCase.replayer.computePipelines.size === 0 &&
      moduleCase.replayer.computePipelines.size === 0 &&
      String(layoutReason).includes('pipeline layout') &&
      String(layoutReason).includes('as its layout') &&
      !String(layoutReason).includes('shader module') &&
      String(moduleReason).includes('shader module') &&
      String(moduleReason).includes('as its compute stage') &&
      !String(moduleReason).includes('pipeline layout') &&
      String(layoutReason) !== String(moduleReason);
    check(
      distinct,
      distinct
        ? 'an unresolvable layout and an unresolvable module each go to the error queue naming which, in two distinct messages'
        : `the two failures are not distinct (${JSON.stringify(layoutThrew ?? moduleThrew)}, layout ${JSON.stringify(layoutReason)}, module ${JSON.stringify(moduleReason)})`
    );
  }
  {
    // **A compute pipeline before any device is refused, like every device
    // method** — recorded rather than thrown, for the buffer pair's reason.
    const bare = new Replayer({ gpu: stubGpu(async () => null) });
    bare.replay(frameOf(computePipeline, 430n));
    const early = bare.takeError();
    check(
      typeof early === 'string' && early.includes('before any device opened'),
      `a compute pipeline before a device is a device error, not a throw (${JSON.stringify(early)})`
    );
  }
  {
    // **Destroys: a stale generation is a no-op that leaves the live occupant, and
    // an empty slot does not throw** — the ordinary case here, since every pipeline
    // the replayer refuses above leaves its handle empty for the caller to destroy
    // anyway.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(fullShader, 440n));
    replayer.replay(
      frameOf(emptyPipelineLayoutAt(computePipeline.layout), 441n)
    );
    replayer.replay(frameOf(computePipeline, 442n));
    const live = replayer.computePipelines.get(computePipeline.pipeline);
    const stale = handle(
      computePipeline.pipeline.index,
      computePipeline.pipeline.generation + 1
    );
    let thrown = null;
    try {
      replayer.replay(
        frameOf({ ...destroyComputePipeline, pipeline: stale }, 443n)
      );
      replayer.replay(frameOf(destroyComputePipeline, 444n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        live !== undefined &&
        replayer.computePipelines.get(computePipeline.pipeline) === live,
      `a stale-generation destroy leaves the live compute pipeline and an empty-slot destroy does not throw (${String(thrown)})`
    );
    replayer.replay(
      frameOf(
        { ...destroyComputePipeline, pipeline: computePipeline.pipeline },
        445n
      )
    );
    check(
      replayer.computePipelines.get(computePipeline.pipeline) === undefined,
      'and destroying the pipeline by its own handle releases it'
    );
  }

  // ---- the graphics pipeline: the largest descriptor on the seam ----------
  //
  // The corpus `CreateGraphicsPipeline` names `fullShader`'s module for its
  // vertex stage, `emptyWgslShader`'s for its fragment stage, and a pipeline
  // layout at its own `layout` handle — three ids into two tables — and its depth
  // format is `D32_FLOAT_S8_UINT`, which is gated behind `depth32float-stencil8`.
  // So the frame that builds it opens a device with that feature and creates the
  // two shaders and the layout first.
  {
    // **The happy path: three handles resolve and the pipeline builds.** The
    // descriptor the device is handed is what proves the imperfect mappings: the
    // vertex stage carries an empty `buffers` array (vertex pulling has no
    // vertex-buffer layout), the fragment is present with its two targets, the
    // depth-stencil carries `stencilFront`/`stencilBack` but no `stencilReference`
    // — that is a per-pass value, and nothing on the wire carries one — and the
    // multisample count is the 4 the corpus asked for.
    const { replayer, device } = await rasterReady();
    rasterFrame(replayer);
    replayer.replay(frameOf(graphicsPipeline, 503n));
    const pd = device.createdRenderPipelines[0];
    const built =
      device.createdRenderPipelines.length === 1 &&
      pd.label === 'gbuffer' &&
      pd.layout === replayer.pipelineLayouts.get(graphicsPipeline.layout) &&
      pd.vertex.module ===
        replayer.shaderModules.get(graphicsPipeline.vertexModule) &&
      pd.vertex.entryPoint === 'vertexMain' &&
      Array.isArray(pd.vertex.buffers) &&
      pd.vertex.buffers.length === 0 &&
      pd.fragment.module ===
        replayer.shaderModules.get(graphicsPipeline.fragment.module) &&
      pd.fragment.entryPoint === 'fragmentMain' &&
      pd.fragment.targets.length === 2 &&
      pd.multisample.count === 4;
    check(
      built,
      built
        ? 'a CreateGraphicsPipeline reaches the device with its layout and two shader stages resolved, and vertex.buffers empty'
        : `the built render pipeline is not what was asked for (${JSON.stringify(pd, (_, v) => (typeof v === 'bigint' ? String(v) : v))})`
    );
    // **No stencil reference reaches WebGPU, and none is on the wire either** —
    // it belongs to the pass, on the seam as in WebGPU. Asserted on the
    // descriptor: the depth-stencil has stencil faces but no `stencilReference`
    // and no bare `reference` anywhere.
    const referenceDropped =
      pd.depthStencil !== undefined &&
      pd.depthStencil.stencilFront !== undefined &&
      pd.depthStencil.stencilBack !== undefined &&
      !('stencilReference' in pd.depthStencil) &&
      !('reference' in pd.depthStencil) &&
      !('reference' in pd.depthStencil.stencilFront);
    check(
      referenceDropped,
      referenceDropped
        ? 'no stencil reference reaches createRenderPipeline (it is a per-pass value, and the wire carries none)'
        : `a stencil reference reached the descriptor (${JSON.stringify(pd.depthStencil)})`
    );
    // **The bias constant reaches `depthBias` as the integer the seam counted.**
    // `crcbl_hal::DepthBias::constant` is an `i32` for the reason `GPUDepthBias`
    // is one, so there is no rounding step between them — this is what says the
    // replayer added none, and that the constant did not swap places with one of
    // the two floats beside it on the wire.
    const biasCarried =
      Number.isInteger(pd.depthStencil.depthBias) &&
      pd.depthStencil.depthBias ===
        graphicsPipeline.depthStencil.bias.constant &&
      pd.depthStencil.depthBiasSlopeScale ===
        graphicsPipeline.depthStencil.bias.slopeScale &&
      pd.depthStencil.depthBiasClamp ===
        graphicsPipeline.depthStencil.bias.clamp;
    check(
      biasCarried,
      biasCarried
        ? 'the depth bias reaches createRenderPipeline as the integer constant and two floats the wire carried'
        : `the depth bias is not what the stream asked for (${JSON.stringify(pd.depthStencil)})`
    );
    check(
      replayer.graphicsPipelines.get(graphicsPipeline.pipeline) !== undefined &&
        !replayer.hasReplies &&
        replayer.pendingErrors === 0 &&
        replayer.takeError() === null,
      `and the render pipeline lands in its table, queues no reply and reports no error (queued ${replayer.hasReplies})`
    );
  }
  {
    // **Three handle misses, three DISTINCT messages** — the layout, the vertex
    // module, and the fragment module. Each case builds everything but the one
    // handle it is isolating, so the message names exactly which could not be
    // resolved and none reads like another.
    const layoutCase = await rasterReady();
    layoutCase.replayer.replay(frameOf(fullShader, 510n));
    layoutCase.replayer.replay(frameOf(emptyWgslShader, 511n));
    layoutCase.replayer.replay(frameOf(graphicsPipeline, 512n));
    const layoutReason = layoutCase.replayer.takeError();

    const vertexCase = await rasterReady();
    vertexCase.replayer.replay(frameOf(emptyWgslShader, 520n));
    vertexCase.replayer.replay(
      frameOf(emptyPipelineLayoutAt(graphicsPipeline.layout), 521n)
    );
    vertexCase.replayer.replay(frameOf(graphicsPipeline, 522n));
    const vertexReason = vertexCase.replayer.takeError();

    const fragmentCase = await rasterReady();
    fragmentCase.replayer.replay(frameOf(fullShader, 530n));
    fragmentCase.replayer.replay(
      frameOf(emptyPipelineLayoutAt(graphicsPipeline.layout), 531n)
    );
    fragmentCase.replayer.replay(frameOf(graphicsPipeline, 532n));
    const fragmentReason = fragmentCase.replayer.takeError();

    const distinct =
      layoutCase.device.createdRenderPipelines.length === 0 &&
      vertexCase.device.createdRenderPipelines.length === 0 &&
      fragmentCase.device.createdRenderPipelines.length === 0 &&
      String(layoutReason).includes('as its layout') &&
      String(vertexReason).includes('as its vertex stage') &&
      String(fragmentReason).includes('as its fragment stage') &&
      new Set([
        String(layoutReason),
        String(vertexReason),
        String(fragmentReason),
      ]).size === 3;
    check(
      distinct,
      distinct
        ? 'an unresolvable layout, vertex module and fragment module each go to the error queue naming which, in three distinct messages'
        : `the three failures are not distinct (layout ${JSON.stringify(layoutReason)}, vertex ${JSON.stringify(vertexReason)}, fragment ${JSON.stringify(fragmentReason)})`
    );
  }
  {
    // **Every "WebGPU cannot express it" refusal fires and is named**, each on a
    // device where the pipeline would otherwise build. Nothing throws; each is a
    // device error, and nothing is filed.
    const cases = [
      [
        {
          ...graphicsPipeline,
          primitive: { ...graphicsPipeline.primitive, polygonMode: 'Line' },
        },
        'PolygonMode::Line',
        () => rasterReady(),
      ],
      [
        {
          ...graphicsPipeline,
          primitive: { ...graphicsPipeline.primitive, depthClamp: true },
        },
        'depth-clip-control',
        () => rasterReady(),
      ],
      [
        {
          ...graphicsPipeline,
          multisample: { ...graphicsPipeline.multisample, samples: 3 },
        },
        'must be 1 or 4',
        () => rasterReady(),
      ],
      // The depth format is gated, so the same command is a refusal on a device
      // without the feature — the pipeline the happy path built.
      [graphicsPipeline, 'depth32float-stencil8', () => readyWithDevice()],
    ];
    /** @type {string[]} */
    const wrong = [];
    for (const [command, needle, ready] of cases) {
      const { replayer, device } = await ready();
      // Build the two shaders and the layout so the refusal is about the field
      // and not a missing handle.
      replayer.replay(frameOf(fullShader, 540n));
      replayer.replay(frameOf(emptyWgslShader, 541n));
      replayer.replay(
        frameOf(emptyPipelineLayoutAt(graphicsPipeline.layout), 542n)
      );
      let thrown = null;
      try {
        replayer.replay(frameOf(command, 543n));
      } catch (error) {
        thrown = error;
      }
      const reason = replayer.takeError();
      if (
        thrown !== null ||
        device.createdRenderPipelines.length !== 0 ||
        replayer.graphicsPipelines.size !== 0 ||
        !String(reason).includes(needle)
      ) {
        wrong.push(
          `${needle}: thrown ${String(thrown)}, reason ${JSON.stringify(reason)}`
        );
      }
    }
    check(
      wrong.length === 0,
      wrong[0] ??
        'PolygonMode::Line, depth_clamp without the feature, a bad sample count and a gated depth format are each refused by name, none thrown'
    );
  }
  {
    // **The gated depth format builds on a device that DID enable the feature** —
    // the half that keeps the refusal above honest, so it is refusing what the
    // device lacks rather than everything.
    const { replayer, device } = await rasterReady();
    rasterFrame(replayer);
    replayer.replay(frameOf(graphicsPipeline, 550n));
    check(
      device.createdRenderPipelines.length === 1 &&
        replayer.graphicsPipelines.get(graphicsPipeline.pipeline) !== undefined,
      'the D32_FLOAT_S8_UINT depth format builds on a device that enabled depth32float-stencil8'
    );
  }
  {
    // **A depth-only pass: fragment None omits the whole GPUFragmentState.** The
    // vertex stage still resolves; the descriptor carries no `fragment` member.
    const depthOnly = { ...graphicsPipeline, fragment: null, colorTargets: [] };
    const { replayer, device } = await rasterReady();
    replayer.replay(frameOf(fullShader, 560n));
    replayer.replay(
      frameOf(emptyPipelineLayoutAt(graphicsPipeline.layout), 561n)
    );
    replayer.replay(frameOf(depthOnly, 562n));
    const pd = device.createdRenderPipelines[0];
    check(
      pd !== undefined &&
        !('fragment' in pd) &&
        replayer.graphicsPipelines.get(graphicsPipeline.pipeline) !==
          undefined &&
        replayer.takeError() === null,
      `a fragment: null pipeline omits the GPUFragmentState member entirely (${pd ? JSON.stringify(Object.keys(pd)) : 'not built'})`
    );
  }
  {
    // **A graphics pipeline before any device is refused, like every device
    // method** — recorded rather than thrown.
    const bare = new Replayer({ gpu: stubGpu(async () => null) });
    bare.replay(frameOf(graphicsPipeline, 570n));
    const early = bare.takeError();
    check(
      typeof early === 'string' && early.includes('before any device opened'),
      `a graphics pipeline before a device is a device error, not a throw (${JSON.stringify(early)})`
    );
  }
  {
    // **Destroys: a stale generation leaves the live occupant, and an empty slot
    // does not throw** — the ordinary case here, since every refused pipeline
    // leaves its handle empty for the caller to destroy anyway.
    const { replayer } = await rasterReady();
    rasterFrame(replayer);
    replayer.replay(frameOf(graphicsPipeline, 580n));
    const live = replayer.graphicsPipelines.get(graphicsPipeline.pipeline);
    const stale = handle(
      graphicsPipeline.pipeline.index,
      graphicsPipeline.pipeline.generation + 1
    );
    let thrown = null;
    try {
      replayer.replay(
        frameOf({ ...destroyGraphicsPipeline, pipeline: stale }, 581n)
      );
      replayer.replay(frameOf(destroyGraphicsPipeline, 582n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        live !== undefined &&
        replayer.graphicsPipelines.get(graphicsPipeline.pipeline) === live,
      `a stale-generation destroy leaves the live graphics pipeline and an empty-slot destroy does not throw (${String(thrown)})`
    );
    replayer.replay(
      frameOf(
        { ...destroyGraphicsPipeline, pipeline: graphicsPipeline.pipeline },
        583n
      )
    );
    check(
      replayer.graphicsPipelines.get(graphicsPipeline.pipeline) === undefined,
      'and destroying the render pipeline by its own handle releases it'
    );
  }
}
