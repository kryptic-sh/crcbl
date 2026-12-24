// Images, image views, format/usage/aspect mappings, samplers, address modes, and anisotropy checks.

import {
  Replayer,
  webgpuAddressModesFor,
  webgpuMaxAnisotropyFor,
  webgpuTextureAspectFor,
  webgpuTextureFormatFor,
  webgpuTextureUsageFor,
} from '../../engine/gpu-replay.js';
import {
  creatableImages,
  frameOf,
  handle,
  readyWithDevice,
  readyWithImages,
  stubDevice,
  stubGpu,
} from './stubs.mjs';
import {
  GPU_TEXTURE_USAGE,
  SUBRESOURCE_ALL,
  LOD_NO_LIMIT,
  check,
  checkEqual,
} from './harness.mjs';

/**
 * @param {object} ctx Shared fixture commands and helpers from `gpu-replay.mjs`.
 */
export async function runImages(ctx) {
  const {
    createOffscreenSurface,
    createSwapchain,
    acquireNextFrame,
    destroySwapchain,
    swapchainOffscreen,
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
  } = ctx;

  // ---- the image pair ------------------------------------------------------
  //
  // The buffer pair's shape with a descriptor that loses more: `ImageDesc`'s
  // fields become a `GPUTextureDescriptor`'s, through three tables
  // that each have something to refuse. What is checked is what reached
  // `createTexture`, what the table holds afterwards, and where each refusal
  // went.
  {
    // **The descriptor WebGPU is handed**, field for field, from the fixture's
    // own labelled 2D image.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(flatImage, 40n));
    checkEqual(
      device.createdTextures,
      [
        {
          label: 'gbuffer albedo',
          dimension: '2d',
          size: { width: 1280, height: 720, depthOrArrayLayers: 3 },
          format: 'rgba8unorm-srgb',
          mipLevelCount: 11,
          sampleCount: 1,
          // TEXTURE_BINDING (0x4) for SAMPLED and RENDER_ATTACHMENT (0x10) for
          // COLOR_ATTACHMENT, which is the only attachment bit WebGPU has.
          usage: 0x14,
        },
      ],
      'a CreateImage reaches the device as one GPUTextureDescriptor'
    );
    const made = replayer.images.get(flatImage.image);
    check(
      made !== undefined &&
        made.width === 1280 &&
        made.height === 720 &&
        made.depthOrArrayLayers === 3 &&
        made.format === 'rgba8unorm-srgb' &&
        made.mipLevelCount === 11 &&
        made.usage === 0x14,
      `and the image is findable at its handle with the extent, format, mip count and usage asked for (${made?.width}x${made?.height}x${made?.depthOrArrayLayers}, ${made?.format}, ${made?.mipLevelCount} mips, usage 0x${made?.usage?.toString(16)})`
    );
    check(
      replayer.images.get(
        handle(flatImage.image.index, flatImage.image.generation + 1)
      ) === undefined,
      'a lookup with a stale generation does not find the live image'
    );
    check(
      !replayer.hasReplies &&
        replayer.inFlight === 0 &&
        replayer.pendingErrors === 0 &&
        replayer.takeError() === null,
      `an image command queues no reply, starts nothing and reports no error (queued ${replayer.hasReplies}, in flight ${replayer.inFlight}, errors ${replayer.pendingErrors})`
    );
  }
  {
    // **The volume**, which is the case `depth_or_layers` exists to make
    // dangerous: the same three numbers describe a 64-deep 3D texture here and
    // 64 flat slices in the image above, and only the dimension says which.
    // WebGPU folds the two meanings into `depthOrArrayLayers` on exactly the
    // same rule, so what this checks is that the fold survived rather than that
    // a number was copied.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(volumeImage, 41n));
    checkEqual(
      device.createdTextures,
      [
        {
          dimension: '3d',
          size: { width: 160, height: 90, depthOrArrayLayers: 64 },
          format: 'r16float',
          mipLevelCount: 7,
          sampleCount: 4,
          // STORAGE_BINDING (0x8) for STORAGE and COPY_SRC (0x1) for
          // TRANSFER_SRC.
          usage: 0x09,
        },
      ],
      'a D3 image is a 3d texture whose depthOrArrayLayers is its depth'
    );
    check(
      !('label' in (device.createdTextures[0] ?? {})),
      `a descriptor with no label passes none rather than an empty one (${JSON.stringify(device.createdTextures[0]?.label)})`
    );
  }
  {
    // The `D1` case, with the empty label the seam distinguishes from none and
    // with `mip_levels` and `samples` **passed on as zero**. No device accepts
    // either, and that is deliberately not this file's business: an invalid
    // descriptor is a creation failure the browser reports, exactly as a size no
    // device will allocate is for a buffer.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(creatableImages(images)[2], 42n));
    checkEqual(
      device.createdTextures,
      [
        {
          label: '',
          dimension: '1d',
          size: { width: 256, height: 1, depthOrArrayLayers: 1 },
          format: 'r8unorm',
          mipLevelCount: 0,
          sampleCount: 0,
          // COPY_DST (0x2) for TRANSFER_DST and TEXTURE_BINDING (0x4) for
          // SAMPLED, which is what `creatableImages` narrowed this one to.
          usage: 0x06,
        },
      ],
      'a D1 image passes its zero mip and sample counts on rather than second-guessing them'
    );
    // …and as the fixture actually wrote it, with `ImageUsage::all()`, the same
    // command is a refusal: that word carries `PRESENT`.
    const asWritten = await readyWithDevice();
    asWritten.replayer.replay(frameOf(lutImage, 43n));
    const reason = asWritten.replayer.takeError();
    check(
      asWritten.device.createdTextures.length === 0 &&
        asWritten.replayer.images.size === 0 &&
        String(reason).includes('PRESENT'),
      `an ImageUsage flag with no GPUTextureUsage bit is refused and named (${asWritten.device.createdTextures.length} created, ${JSON.stringify(reason)})`
    );
  }
  {
    // **A destroy destroys the texture as well as the slot**, which is the whole
    // reason this seam destroys explicitly rather than dropping a reference.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(flatImage, 44n));
    const made = replayer.images.get(flatImage.image);
    replayer.replay(frameOf({ ...destroyImage, image: flatImage.image }, 45n));
    check(
      made?.destroys === 1 &&
        replayer.images.get(flatImage.image) === undefined &&
        replayer.images.size === 0,
      `DestroyImage destroys the texture and lets go of the slot (${made?.destroys} destroys, ${replayer.images.size} held)`
    );
  }
  {
    // **A destroy of an ACQUIRED image lets the slot go and leaves the texture
    // alone.** An offscreen swapchain's ring is `imageCount` textures this
    // replayer created once and hands out in turn, so the handle an acquire
    // files is **borrowed**: destroying the texture under it takes a slot the
    // engine is still being given every few frames, and every later frame drawn
    // into that slot goes to a destroyed texture. The engine retires an
    // acquired pair at the next acquire — it must, or the tables grow by one
    // per frame — so this is the ordinary path rather than a corner.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(createOffscreenSurface, 2n));
    replayer.replay(frameOf(swapchainOffscreen, 3n));
    // The textures themselves, off the swapchain the replayer built — `device`'s
    // `createdTextures` is the descriptors it was asked for, not the objects.
    const ring = replayer.swapchains.get(createSwapchain.swapchain)?.ring ?? [];
    replayer.replay(
      frameOf({ ...acquireNextFrame, swapchain: createSwapchain.swapchain }, 4n)
    );
    const acquired = replayer.images.get(acquireNextFrame.image);
    replayer.replay(
      frameOf({ ...destroyImage, image: acquireNextFrame.image }, 5n)
    );
    check(
      acquired === ring[0] &&
        ring.every((texture) => texture.destroys === 0) &&
        replayer.images.get(acquireNextFrame.image) === undefined &&
        replayer.images.size === 0 &&
        replayer.takeError() === null,
      `DestroyImage on an acquired ring slot forgets the handle and keeps the texture (${ring.map((texture) => texture.destroys).join(',')} destroys, ${replayer.images.size} held)`
    );
    // And the ring is still a ring: the next acquire hands out the slot after
    // the one just forgotten, rather than failing on a destroyed texture.
    replayer.replay(
      frameOf({ ...acquireNextFrame, swapchain: createSwapchain.swapchain }, 6n)
    );
    check(
      replayer.images.get(acquireNextFrame.image) === ring[1] &&
        replayer.takeError() === null,
      `and the ring keeps turning after it (${replayer.images.get(acquireNextFrame.image) === ring[1]})`
    );
  }
  {
    // **The swapchain still owns them**, so releasing it is what destroys the
    // ring — the arm that fails if "borrowed" were read as "never destroyed".
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(createOffscreenSurface, 2n));
    replayer.replay(frameOf(swapchainOffscreen, 3n));
    const ring = replayer.swapchains.get(createSwapchain.swapchain)?.ring ?? [];
    replayer.replay(
      frameOf({ ...acquireNextFrame, swapchain: createSwapchain.swapchain }, 4n)
    );
    replayer.replay(
      frameOf({ ...destroySwapchain, swapchain: createSwapchain.swapchain }, 5n)
    );
    check(
      ring.length > 0 && ring.every((texture) => texture.destroys === 1),
      `DestroySwapchain destroys the ring it made (${ring.map((texture) => texture.destroys).join(',')})`
    );
  }
  {
    // **A destroy of an empty slot**, which the fixture's own carries: its
    // handle is one no create in the corpus ever used.
    const { replayer } = await readyWithDevice();
    let thrown = null;
    try {
      replayer.replay(frameOf(destroyImage, 46n));
      replayer.replay(frameOf(destroyImageView, 47n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        replayer.images.size === 0 &&
        replayer.imageViews.size === 0,
      `a destroy for a handle nothing created is a no-op for both kinds (${String(thrown)})`
    );
  }
  {
    // **A DESTROY NAMING A STALE GENERATION RELEASES NOTHING.** The live
    // occupant of a reissued index must survive with its `destroy()` never
    // called — a destroyed texture something still holds a handle to is worse
    // than a leaked one.
    const { replayer } = await readyWithDevice();
    const reissued = handle(
      flatImage.image.index,
      flatImage.image.generation + 1
    );
    replayer.replay(frameOf({ ...flatImage, image: reissued }, 48n));
    const live = replayer.images.get(reissued);
    let thrown = null;
    try {
      replayer.replay(
        frameOf({ ...destroyImage, image: flatImage.image }, 49n)
      );
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        live !== undefined &&
        live.destroys === 0 &&
        replayer.images.get(reissued) === live &&
        replayer.images.size === 1,
      `a DestroyImage naming a stale generation is a no-op and leaves the live image alone (${String(thrown)}, ${live?.destroys} destroys, ${replayer.images.size} held)`
    );
  }
  {
    // **An ImageType no table claims.** A decoder that grew a variant this file
    // has not, and the one enum here where a default would be silent: guessing
    // `'2d'` for a `D3` turns a volume into a stack of slices, and the bytes are
    // identical either way.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf({ ...flatImage, imageType: 'D4' }, 50n));
    const reason = replayer.takeError();
    check(
      device.createdTextures.length === 0 &&
        replayer.images.size === 0 &&
        String(reason).includes('ImageType::D4'),
      `an ImageType with no GPUTextureDimension is refused rather than defaulted (${JSON.stringify(reason)})`
    );
  }
  {
    // **An image command before any device opened**, which is the buffer pair's
    // ordering rule one command kind further along.
    const replayer = new Replayer({ gpu: stubGpu(async () => null) });
    replayer.replay(frameOf(flatImage, 51n));
    const reason = replayer.takeError();
    check(
      replayer.images.size === 0 &&
        String(reason).includes('before any device opened'),
      `a CreateImage with no device is refused and says so (${JSON.stringify(reason)})`
    );
  }
  {
    // **A `createTexture` that throws.** Most WebGPU failures arrive on the
    // device's error channel instead, but an allocation failure may throw, and a
    // throw out of `replay` would abandon every command after it in the frame.
    const device = stubDevice([], {
      refuseTextures: new Error('out of memory'),
    });
    const { replayer } = await readyWithDevice({ device });
    let thrown = null;
    try {
      replayer.replay(frameOf(flatImage, 52n));
    } catch (error) {
      thrown = error;
    }
    const reason = replayer.takeError();
    check(
      thrown === null &&
        replayer.images.size === 0 &&
        String(reason).includes('out of memory'),
      `a createTexture that throws is recorded rather than thrown on (${String(thrown)}, ${JSON.stringify(reason)})`
    );
  }

  // ---- the view pair -------------------------------------------------------
  //
  // The one creation that reads a table: a `GPUTextureView` comes from the
  // texture rather than from the device, so the image handle in the descriptor
  // has to resolve before there is anything to call. That is what the first
  // checks here are about, and the sentinel resolution is what the rest are.
  {
    // **The descriptor the image is handed**, from the fixture's cube view —
    // every subresource field holding its own number, so a transposition inside
    // the range is visible.
    const { replayer, images: made } = await readyWithImages(images);
    replayer.replay(frameOf(cubeView, 60n));
    const image = replayer.images.get(made[0].image);
    checkEqual(
      image?.views,
      [
        {
          label: 'sky cube',
          dimension: 'cube',
          format: 'rgba8unorm',
          // ImageAspect::COLOR is 'all': a colour format has one plane and
          // 'all' is the only aspect WebGPU accepts for it.
          aspect: 'all',
          baseMipLevel: 13,
          mipLevelCount: 14,
          baseArrayLayer: 15,
          arrayLayerCount: 16,
        },
      ],
      'a CreateImageView reaches the image it names as one GPUTextureViewDescriptor'
    );
    const view = replayer.imageViews.get(cubeView.view);
    check(
      view !== undefined && view.of === image,
      `and the view is findable at its handle, and is a view of *that* image (${view?.of === image})`
    );
    check(
      replayer.imageViews.get(
        handle(cubeView.view.index, cubeView.view.generation + 1)
      ) === undefined,
      'a lookup with a stale generation does not find the live view'
    );
  }
  {
    // **THE SENTINEL BECOMES AN ABSENCE.** `ImageSubresourceRange::ALL` is
    // `0xFFFFFFFF` on the wire and WebGPU spells "the rest" as an absent
    // descriptor member, so what reaches `createView` must not carry the number
    // at all — passing it on would be refused by the browser and look like a
    // corrupt stream. The fixture puts the sentinel in `mip_count` on one view
    // and in `layer_count` on another, so neither can hide the other.
    const { replayer, images: made } = await readyWithImages(images);
    replayer.replay(frameOf(volumeView, 61n));
    replayer.replay(frameOf(cubeArrayView, 62n));
    const volume = replayer.images.get(made[1].image);
    checkEqual(
      volume?.views,
      [
        {
          dimension: '3d',
          format: 'r16float',
          aspect: 'all',
          baseMipLevel: 5,
          // No `mipLevelCount`: this is the sentinel, resolved.
          baseArrayLayer: 6,
          arrayLayerCount: 7,
        },
        {
          dimension: 'cube-array',
          format: 'bgra8unorm-srgb',
          aspect: 'all',
          baseMipLevel: 17,
          mipLevelCount: 8,
          baseArrayLayer: 18,
          // …and no `arrayLayerCount` here, which is the half a subtraction
          // would get wrong: WebGPU's default for an absent one depends on the
          // view's dimension, and is 6 for a 'cube' however many layers the
          // texture has.
        },
      ],
      'ImageSubresourceRange::ALL reaches the browser as an absent member, in either count'
    );
    const carried = (volume?.views ?? []).flatMap((desc) =>
      Object.entries(desc).filter(([, value]) => value === SUBRESOURCE_ALL)
    );
    check(
      carried.length === 0,
      `and nothing in either descriptor carries ${SUBRESOURCE_ALL} (${JSON.stringify(carried)})`
    );
  }
  {
    // **Every aspect the fixture spells**, through the commands rather than
    // through the table alone: a stencil-only view of a depth-stencil image, and
    // the `D1` view whose colour aspect is `'all'`.
    const { replayer, images: made } = await readyWithImages(images);
    replayer.replay(frameOf(stencilView, 63n));
    replayer.replay(frameOf(lutView, 64n));
    const lut = replayer.images.get(made[2].image);
    checkEqual(
      (lut?.views ?? []).map((desc) => [desc.dimension, desc.aspect]),
      [
        ['2d', 'stencil-only'],
        ['1d', 'all'],
      ],
      'ImageAspect::STENCIL is stencil-only and ImageAspect::COLOR is all'
    );
  }
  {
    // **A view naming an image that resolves to nothing**, in all three of the
    // ways it can, and none of them may throw: a view arriving before its image
    // is a far side that got its ordering wrong mid-frame, and a throw would
    // abandon every command after it in the frame.
    const { replayer, images: made } = await readyWithImages(images);
    const never = handle(200, 1);
    const stale = handle(made[0].image.index, made[0].image.generation + 1);
    let thrown = null;
    try {
      replayer.replay(frameOf({ ...cubeView, image: never }, 65n));
      replayer.replay(frameOf({ ...cubeView, image: stale }, 66n));
      // …and one whose image existed and has since been destroyed, which is the
      // case a table keyed on presence alone would still resolve.
      replayer.replay(frameOf({ ...destroyImage, image: made[1].image }, 67n));
      replayer.replay(frameOf(volumeView, 68n));
    } catch (error) {
      thrown = error;
    }
    const reasons = [
      replayer.takeError(),
      replayer.takeError(),
      replayer.takeError(),
    ];
    check(
      thrown === null &&
        replayer.imageViews.size === 0 &&
        reasons.every(
          (reason) =>
            typeof reason === 'string' && reason.includes('no live image under')
        ),
      `a CreateImageView naming an unresolvable image goes to the error queue and does not throw (${String(thrown)}, ${JSON.stringify(reasons)})`
    );
    check(
      replayer.takeError() === null,
      'and there is one error per view rather than one per frame'
    );
  }
  {
    // **A format this device did not enable the feature for.** The fixture's
    // cascade view asks for `D32FloatS8Uint`, which WebGPU gates behind
    // `depth32float-stencil8` — so the same command is a refusal on one device
    // and a view on another, which is what says the check reads the *device's*
    // features rather than a constant.
    const plain = await readyWithImages(images);
    plain.replayer.replay(frameOf(cascadeView, 73n));
    const reason = plain.replayer.takeError();
    check(
      plain.replayer.imageViews.size === 0 &&
        String(reason).includes('depth32float-stencil8'),
      `a Format the device did not enable the feature for is refused and names the feature (${JSON.stringify(reason)})`
    );

    const capable = await readyWithImages(images, {
      device: stubDevice(['depth32float-stencil8']),
    });
    capable.replayer.replay(frameOf(cascadeView, 74n));
    const view = capable.replayer.imageViews.get(cascadeView.view);
    checkEqual(
      capable.replayer.images.get(capable.images[0].image)?.views,
      [
        {
          label: 'cascade 2',
          dimension: '2d-array',
          format: 'depth32float-stencil8',
          // ImageAspect::DEPTH | STENCIL is 'all' too, and it is not a
          // collision with COLOR's: the format says which planes exist.
          aspect: 'all',
          baseMipLevel: 1,
          mipLevelCount: 2,
          baseArrayLayer: 3,
          arrayLayerCount: 4,
        },
      ],
      'and the same command is a view on a device that did enable it'
    );
    check(
      view !== undefined && capable.replayer.takeError() === null,
      `with nothing in the error queue (${JSON.stringify(capable.replayer.takeError())})`
    );
  }
  {
    // **A destroy lets go of the view**, and there is nothing else to let go
    // of: a `GPUTextureView` has no `destroy()` at all, so the slot is the whole
    // of the release.
    const { replayer } = await readyWithImages(images);
    replayer.replay(frameOf(cubeView, 75n));
    const reissued = handle(cubeView.view.index, cubeView.view.generation + 1);
    replayer.replay(frameOf({ ...destroyImageView, view: reissued }, 76n));
    check(
      replayer.imageViews.get(cubeView.view) !== undefined &&
        replayer.imageViews.size === 1,
      `a DestroyImageView naming a stale generation leaves the live view alone (${replayer.imageViews.size} held)`
    );
    replayer.replay(frameOf({ ...destroyImageView, view: cubeView.view }, 77n));
    check(
      replayer.imageViews.get(cubeView.view) === undefined &&
        replayer.imageViews.size === 0,
      `and one naming the live handle lets go of it (${replayer.imageViews.size} held)`
    );
  }
  {
    // **Four kinds, one set of handle bits.** The image and its view carry
    // identical bits here — as the probe's own do, deliberately — and neither
    // table may see the other: the opcode is the only thing that says which
    // table an id indexes.
    const { replayer } = await readyWithDevice();
    const same = flatImage.image;
    replayer.replay(frameOf({ ...flatImage, image: same }, 80n));
    replayer.replay(frameOf({ ...cubeView, view: same, image: same }, 81n));
    const image = replayer.images.get(same);
    const view = replayer.imageViews.get(same);
    check(
      image !== undefined &&
        view !== undefined &&
        view.of === image &&
        replayer.images.size === 1 &&
        replayer.imageViews.size === 1,
      `a view may carry its image's handle bits without either table losing an entry (${replayer.images.size} images, ${replayer.imageViews.size} views)`
    );
    replayer.replay(frameOf({ ...destroyImageView, view: same }, 82n));
    check(
      replayer.images.get(same) === image && image.destroys === 0,
      `and destroying the view leaves the image alone (${image?.destroys} destroys)`
    );
  }

  // ---- the ImageUsage → GPUTextureUsage mapping, flag by flag --------------
  //
  // Spelled out rather than compared against the table it is testing, for the
  // buffer mapping's reason. Each flag on its own, so one wired to the wrong bit
  // names itself instead of hiding inside a union.
  {
    for (const [name, bit, webgpu] of [
      ['TRANSFER_SRC', GPU_TEXTURE_USAGE.COPY_SRC, 'COPY_SRC'],
      ['TRANSFER_DST', GPU_TEXTURE_USAGE.COPY_DST, 'COPY_DST'],
      ['SAMPLED', GPU_TEXTURE_USAGE.TEXTURE_BINDING, 'TEXTURE_BINDING'],
      ['STORAGE', GPU_TEXTURE_USAGE.STORAGE_BINDING, 'STORAGE_BINDING'],
      [
        'COLOR_ATTACHMENT',
        GPU_TEXTURE_USAGE.RENDER_ATTACHMENT,
        'RENDER_ATTACHMENT',
      ],
      [
        'DEPTH_STENCIL_ATTACHMENT',
        GPU_TEXTURE_USAGE.RENDER_ATTACHMENT,
        'RENDER_ATTACHMENT',
      ],
    ]) {
      checkEqual(
        webgpuTextureUsageFor([name]),
        { bits: bit, unsatisfiable: [] },
        `ImageUsage::${name} maps to GPUTextureUsage.${webgpu} and to nothing else`
      );
    }
    // The two attachment flags share a bit, which is not a loss: WebGPU has one
    // attachment usage and reads which kind off the format. Asserted rather than
    // left implicit in the rows above, because it is the one place two seam
    // values legitimately produce the same number.
    checkEqual(
      webgpuTextureUsageFor(['COLOR_ATTACHMENT', 'DEPTH_STENCIL_ATTACHMENT']),
      { bits: GPU_TEXTURE_USAGE.RENDER_ATTACHMENT, unsatisfiable: [] },
      'both attachment flags are RENDER_ATTACHMENT, which WebGPU splits by format'
    );
    // The one flag with nothing behind it. A presentable image is not something
    // `createTexture` can make at all — a canvas's texture comes from
    // `getCurrentTexture()` — so it is named rather than dropped, and the bits
    // that did map are still reported.
    checkEqual(
      webgpuTextureUsageFor(['SAMPLED', 'PRESENT']),
      {
        bits: GPU_TEXTURE_USAGE.TEXTURE_BINDING,
        unsatisfiable: ['ImageUsage::PRESENT'],
      },
      'ImageUsage::PRESENT has no GPUTextureUsage bit and comes back unsatisfiable'
    );
  }

  // ---- the Format → GPUTextureFormat mapping, row by row -------------------
  //
  // Every one of the seam's formats, its WebGPU name written out here, and the
  // `GPUFeatureName` gating it where one does. The gated rows are driven twice —
  // against a device that enabled the feature and one that did not — because the
  // whole point of reading the *device's* features is that the answer moves.
  {
    /** Every `Format` name, its WebGPU spelling, and its gate. */
    const rows = [
      ['R8_UNORM', 'r8unorm', null],
      ['RG8_UNORM', 'rg8unorm', null],
      ['RGBA8_UNORM', 'rgba8unorm', null],
      ['RGBA8_UNORM_SRGB', 'rgba8unorm-srgb', null],
      ['BGRA8_UNORM', 'bgra8unorm', null],
      ['BGRA8_UNORM_SRGB', 'bgra8unorm-srgb', null],
      ['RGB10A2_UNORM', 'rgb10a2unorm', null],
      // WebGPU renamed this one: `rg11b10ufloat` carries R:11 G:11 B:10, which
      // is what the seam spells `R11g11b10Float`.
      ['R11G11B10_FLOAT', 'rg11b10ufloat', null],
      ['R16_FLOAT', 'r16float', null],
      ['RG16_FLOAT', 'rg16float', null],
      ['RGBA16_FLOAT', 'rgba16float', null],
      ['R32_FLOAT', 'r32float', null],
      ['RG32_FLOAT', 'rg32float', null],
      ['RGBA32_FLOAT', 'rgba32float', null],
      ['R32_UINT', 'r32uint', null],
      ['RG32_UINT', 'rg32uint', null],
      ['D32_FLOAT', 'depth32float', null],
      ['D32_FLOAT_S8_UINT', 'depth32float-stencil8', 'depth32float-stencil8'],
      // **The one inexact row.** WebGPU deleted `depth24unorm-stencil8`, and
      // what is left promises *at least* 24 bits of unsigned-normalised depth —
      // so this widens what the caller gets rather than narrowing it, and the
      // seam has no call that could see the difference.
      ['D24_UNORM_S8_UINT', 'depth24plus-stencil8', null],
      ['D16_UNORM', 'depth16unorm', null],
      ['BC1_RGBA_UNORM', 'bc1-rgba-unorm', 'texture-compression-bc'],
      ['BC1_RGBA_UNORM_SRGB', 'bc1-rgba-unorm-srgb', 'texture-compression-bc'],
      ['BC3_RGBA_UNORM', 'bc3-rgba-unorm', 'texture-compression-bc'],
      ['BC3_RGBA_UNORM_SRGB', 'bc3-rgba-unorm-srgb', 'texture-compression-bc'],
      ['BC4_R_UNORM', 'bc4-r-unorm', 'texture-compression-bc'],
      ['BC5_RG_UNORM', 'bc5-rg-unorm', 'texture-compression-bc'],
      ['BC6H_RGB_UFLOAT', 'bc6h-rgb-ufloat', 'texture-compression-bc'],
      ['BC7_RGBA_UNORM', 'bc7-rgba-unorm', 'texture-compression-bc'],
      ['BC7_RGBA_UNORM_SRGB', 'bc7-rgba-unorm-srgb', 'texture-compression-bc'],
    ];
    const everything = new Set([
      'texture-compression-bc',
      'depth32float-stencil8',
    ]);
    const wrong = [];
    const ungated = [];
    for (const [name, webgpu, feature] of rows) {
      const granted = webgpuTextureFormatFor(name, everything);
      if (granted.name !== webgpu || granted.reason !== null) {
        wrong.push(`${name}: ${JSON.stringify(granted)}`);
      }
      // On a device with nothing enabled, a gated format is refused with the
      // feature named and an ungated one still answers.
      const bare = webgpuTextureFormatFor(name, new Set());
      if (feature === null) {
        if (bare.name !== webgpu)
          ungated.push(`${name}: ${JSON.stringify(bare)}`);
      } else if (bare.name !== null || !String(bare.reason).includes(feature)) {
        ungated.push(`${name}: ${JSON.stringify(bare)}`);
      }
    }
    check(
      wrong.length === 0,
      wrong[0] ??
        `every crcbl_hal::Format has the GPUTextureFormat this file names (${rows.length} of them)`
    );
    check(
      ungated.length === 0,
      ungated[0] ??
        'and a device with no features gets the ungated ones and a named refusal for the rest'
    );
    // The device's features and never the adapter's, which is the distinction
    // the whole check rests on: an adapter that could have granted the feature
    // says nothing about a device nobody asked for it for.
    check(
      webgpuTextureFormatFor('BC7_RGBA_UNORM', undefined).name === null,
      'a source with no features at all refuses a gated format rather than throwing'
    );
    // A format with no row is this file and `gpu-reply.js`'s FORMAT table having
    // drifted, and is refused rather than answered with a neighbour: a nearby
    // format is a colour-space or precision bug nothing downstream could
    // attribute.
    const drifted = webgpuTextureFormatFor('ASTC_4X4_UNORM', everything);
    check(
      drifted.name === null &&
        String(drifted.reason).includes('ASTC_4X4_UNORM'),
      `a Format this file has no row for is refused and named (${JSON.stringify(drifted)})`
    );
  }

  // ---- the ImageAspect → GPUTextureAspect mapping --------------------------
  //
  // A bitflags set meeting a three-valued enum: eight combinations spellable,
  // three words to spell them in. Every combination is driven, because the four
  // with no spelling are exactly the ones a translation would silently round to
  // `'all'`.
  {
    for (const [aspect, spelled] of [
      [['COLOR'], 'all'],
      [['DEPTH', 'STENCIL'], 'all'],
      [['DEPTH'], 'depth-only'],
      [['STENCIL'], 'stencil-only'],
    ]) {
      checkEqual(
        webgpuTextureAspectFor(aspect),
        { aspect: spelled, reason: null },
        `ImageAspect::${aspect.join(' | ')} is GPUTextureAspect '${spelled}'`
      );
    }
    const refused = [];
    for (const aspect of [
      [],
      ['COLOR', 'DEPTH'],
      ['COLOR', 'STENCIL'],
      ['COLOR', 'DEPTH', 'STENCIL'],
    ]) {
      const answer = webgpuTextureAspectFor(aspect);
      if (answer.aspect !== null || answer.reason === null) {
        refused.push(`${JSON.stringify(aspect)}: ${JSON.stringify(answer)}`);
      }
    }
    check(
      refused.length === 0,
      refused[0] ??
        'and every aspect combination WebGPU has no word for is refused rather than rounded to all'
    );
  }

  // ---- the sampler pair ----------------------------------------------------
  //
  // The creation with the most to decide and the least to check afterwards: a
  // `GPUSampler` reports its `label` and nothing else, so every claim below is
  // made against the `GPUSamplerDescriptor` the device was *handed* rather than
  // against what it answered. Three of the nine seam fields arrive as something
  // WebGPU cannot hold, and each of the three has its own block.
  {
    // **The descriptor WebGPU is handed**, field for field, from the fixture's
    // labelled shadow sampler — the one of the four this backend can build.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(shadowSampler, 90n));
    checkEqual(
      device.createdSamplers,
      [
        {
          label: 'shadow pcf',
          // U, V and W in the descriptor's order, and three different modes so a
          // translation that wrote one of them into all three cannot pass.
          addressModeU: 'repeat',
          addressModeV: 'mirror-repeat',
          addressModeW: 'clamp-to-edge',
          magFilter: 'linear',
          minFilter: 'nearest',
          // WebGPU spells the seam's `mip_filter` `mipmapFilter`, and an
          // unrecognised member is not an error — WebIDL ignores it and the
          // sampler gets the default `'nearest'` instead. Named here so the
          // spelling is what the check is about.
          mipmapFilter: 'nearest',
          lodMinClamp: 0.5,
          // **The sentinel, resolved to itself and written explicitly.**
          lodMaxClamp: LOD_NO_LIMIT,
          maxAnisotropy: 1,
          // The reversed-Z shadow test. `'less'` would be its exact inverse and
          // the browser would accept it just as happily.
          compare: 'greater',
        },
      ],
      'a CreateSampler reaches the device as one GPUSamplerDescriptor'
    );
    const made = replayer.samplers.get(shadowSampler.sampler);
    check(
      made !== undefined && made.label === 'shadow pcf',
      `and the sampler is findable at its handle with the label that was asked for (${JSON.stringify(made?.label)})`
    );
    check(
      replayer.samplers.get(
        handle(
          shadowSampler.sampler.index,
          shadowSampler.sampler.generation + 1
        )
      ) === undefined,
      'a lookup with a stale generation does not find the live sampler'
    );
    check(
      !replayer.hasReplies &&
        replayer.inFlight === 0 &&
        replayer.pendingErrors === 0 &&
        replayer.takeError() === null,
      `a sampler command queues no reply, starts nothing and reports no error (queued ${replayer.hasReplies}, in flight ${replayer.inFlight}, errors ${replayer.pendingErrors})`
    );
  }
  {
    // **THE SENTINEL IS A MEMBER, NOT AN ABSENCE — WHICH IS THE OPPOSITE OF THE
    // VIEW'S RANGE.** `ImageSubresourceRange::ALL` reaches `createView` by being
    // left out, because WebGPU's default for an absent `arrayLayerCount` really
    // is "the rest". `lod_max`'s `f32::MAX` cannot: WebGPU's default for an
    // absent `lodMaxClamp` is a *number*, so omitting the member would swap "no
    // limit" for a clamp — and a mip clamp is not something a `GPUSampler`, a
    // draw, or an error channel ever reports, so nothing downstream could
    // attribute the softness that follows.
    //
    // Two claims, because one of them alone would pass on an omission: that the
    // member is present, and that it holds the number the wire carried.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(shadowSampler, 91n));
    const [desc] = device.createdSamplers;
    check(
      desc !== undefined && 'lodMaxClamp' in desc,
      `lodMaxClamp is written rather than omitted (members: ${Object.keys(desc ?? {}).join(', ')})`
    );
    check(
      desc?.lodMaxClamp === LOD_NO_LIMIT,
      `and it carries the wire's own f32::MAX rather than a resolution of it (${desc?.lodMaxClamp})`
    );
    check(
      shadowSampler.lodMax === LOD_NO_LIMIT,
      `the command under test really carries the sentinel (${shadowSampler.lodMax})`
    );
    // …and `lodMinClamp` is written too, for the same reason one step less
    // dramatic: its WebGPU default is 0, which is also the seam's, so an
    // omission would be invisible on every descriptor but this one.
    check(
      desc !== undefined && 'lodMinClamp' in desc && desc.lodMinClamp === 0.5,
      `lodMinClamp is written too and carries what the wire said (${desc?.lodMinClamp})`
    );
  }
  {
    // **An absent comparison is an absent member**, not one holding `undefined`
    // — the care `#createImageView` takes with the range's counts, applied to
    // the one optional member here. `CompareOp::Never` is code 0 on the wire, so
    // "no comparison" and "a comparison that always fails" are a byte apart, and
    // a sampler built with the second returns zero everywhere.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf({ ...shadowSampler, compare: null }, 92n));
    replayer.replay(
      frameOf(
        {
          ...shadowSampler,
          sampler: handle(shadowSampler.sampler.index + 1, 1),
          compare: 'Never',
        },
        93n
      )
    );
    checkEqual(
      device.createdSamplers.map((desc) => [
        'compare' in desc,
        desc.compare ?? null,
      ]),
      [
        [false, null],
        [true, 'never'],
      ],
      'compare: None is an absent member and compare: Some(Never) is a present one'
    );
  }
  {
    // **`ClampToBorder` HAS NO `GPUAddressMode` AND IS REFUSED**, which is
    // `BufferUsage::DEVICE_ADDRESS`'s decision applied to an enum. Both of the
    // fixture's commands that carry it are driven, because they carry it on
    // *different axes* and the refusal has to say which — all three members are
    // the same enum, so a message naming only the variant leaves a reader
    // guessing.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(borderSampler, 94n));
    const atU = replayer.takeError();
    replayer.replay(frameOf(coarseSampler, 95n));
    const atV = replayer.takeError();
    check(
      device.createdSamplers.length === 0 &&
        replayer.samplers.size === 0 &&
        String(atU).includes('U is ClampToBorder') &&
        String(atV).includes('V is ClampToBorder'),
      `a SamplerAddressMode with no GPUAddressMode is refused and names its axis (${JSON.stringify([atU, atV])})`
    );
  }
  {
    // **A FRACTIONAL ANISOTROPY IS FLOORED, AND A LARGE ONE IS NOT WRAPPED.**
    // `maxAnisotropy` is a `GPUSize32` and WebIDL's conversion to one is
    // modular rather than clamping, so `4.5` would reach the device as `4` by
    // truncation and `4294967297` as `1` — the first is what this file chooses
    // deliberately and the second is what it exists to prevent. The fixture's
    // all-linear sampler asks for the fractional one.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf(anisoSampler, 96n));
    check(
      anisoSampler.anisotropy === 4.5 &&
        device.createdSamplers[0]?.maxAnisotropy === 4,
      `a fractional anisotropy is floored rather than rounded (${anisoSampler.anisotropy} → ${device.createdSamplers[0]?.maxAnisotropy})`
    );
    check(
      replayer.samplers.get(anisoSampler.sampler) !== undefined &&
        replayer.takeError() === null,
      'and the sampler is made, because all three of its filters are linear'
    );
  }
  {
    // …and the same value with a filter that is not `'linear'` is refused,
    // which is WebGPU's own rule rather than arithmetic: a descriptor breaking
    // it is answered with a `GPUSampler` object and a validation error a turn
    // later, so the handle would hold an invalid sampler and every draw using it
    // would fail again with nothing naming the creation. The fixture's coarse
    // sampler carries anisotropy 16 with two nearest filters — and also a
    // `ClampToBorder`, so the address modes are replaced here to leave this
    // check about the one rule it is named for.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(
      frameOf(
        { ...coarseSampler, addressMode: ['Repeat', 'Repeat', 'Repeat'] },
        97n
      )
    );
    const reason = replayer.takeError();
    check(
      device.createdSamplers.length === 0 &&
        replayer.samplers.size === 0 &&
        String(reason).includes("all three are 'linear'"),
      `an anisotropy above 1 beside a non-linear filter is refused and says why (${JSON.stringify(reason)})`
    );
  }
  {
    // **A CLAMP THAT IS NOT FINITE IS REFUSED HERE**, because `lodMinClamp` and
    // `lodMaxClamp` are WebIDL `float`s: a NaN or an infinity is a `TypeError`
    // out of `createSampler` naming neither the member nor the value, which this
    // method would then report as "could not be created" and nothing more. The
    // wire carries every `f32` bit pattern, so this is the half that has to say
    // which of them WebGPU cannot hold.
    const { replayer, device } = await readyWithDevice();
    const reasons = [];
    for (const [at, field] of [
      ['lodMin', 'lod_min'],
      ['lodMax', 'lod_max'],
    ]) {
      replayer.replay(frameOf({ ...shadowSampler, [at]: Infinity }, 98n));
      reasons.push(replayer.takeError());
      replayer.replay(frameOf({ ...shadowSampler, [at]: NaN }, 99n));
      reasons.push([field, replayer.takeError()]);
    }
    check(
      device.createdSamplers.length === 0 &&
        replayer.samplers.size === 0 &&
        reasons.every((reason) => String(reason).includes('clamp')),
      `an infinite or NaN lod clamp is refused rather than thrown at the browser (${JSON.stringify(reasons)})`
    );
  }
  {
    // **A filter or a comparison no table here claims** is a decoder that has
    // grown a variant this file has not. Refused rather than defaulted, for the
    // reason `#createImage` refuses an unknown `ImageType`: a `GPUSamplerDescriptor`
    // ignores a member it does not recognise, so a wrong *name* would build a
    // sampler with WebGPU's default filter and say nothing.
    const { replayer, device } = await readyWithDevice();
    replayer.replay(frameOf({ ...shadowSampler, mipFilter: 'Cubic' }, 100n));
    const filter = replayer.takeError();
    replayer.replay(frameOf({ ...shadowSampler, compare: 'Nearer' }, 101n));
    const compare = replayer.takeError();
    check(
      device.createdSamplers.length === 0 &&
        String(filter).includes('FilterMode::') &&
        String(filter).includes('Cubic') &&
        String(compare).includes('CompareOp::Nearer'),
      `a FilterMode or CompareOp with no WebGPU spelling is refused and named (${JSON.stringify([filter, compare])})`
    );
  }
  {
    // **A destroy lets go of the sampler, and there is nothing else to let go
    // of**: a `GPUSampler` has no `destroy()` at all, so the slot is the whole
    // of the release — `#destroyImageView`'s shape. Both no-ops are driven, and
    // the stale one first: the live occupant of a reissued index must survive.
    const { replayer } = await readyWithDevice();
    replayer.replay(frameOf(shadowSampler, 102n));
    const live = replayer.samplers.get(shadowSampler.sampler);
    const reissued = handle(
      shadowSampler.sampler.index,
      shadowSampler.sampler.generation + 1
    );
    let thrown = null;
    try {
      replayer.replay(frameOf({ ...destroySampler, sampler: reissued }, 103n));
      // …and the fixture's own destroy, whose handle no create here ever used.
      replayer.replay(frameOf(destroySampler, 104n));
    } catch (error) {
      thrown = error;
    }
    check(
      thrown === null &&
        replayer.samplers.get(shadowSampler.sampler) === live &&
        replayer.samplers.size === 1,
      `a DestroySampler naming a stale generation or an empty slot is a no-op (${String(thrown)}, ${replayer.samplers.size} held)`
    );
    replayer.replay(
      frameOf({ ...destroySampler, sampler: shadowSampler.sampler }, 105n)
    );
    check(
      replayer.samplers.get(shadowSampler.sampler) === undefined &&
        replayer.samplers.size === 0,
      `and one naming the live handle lets go of it (${replayer.samplers.size} held)`
    );
  }
  {
    // **Five kinds, one set of handle bits.** The probe's sampler carries the
    // same eight bytes as its image, its view, its buffer and its surface,
    // deliberately — so this is the shape a replayer with one table would break,
    // and there are now five tables that must not see each other.
    const { replayer } = await readyWithDevice();
    const same = flatImage.image;
    replayer.replay(frameOf({ ...flatImage, image: same }, 106n));
    replayer.replay(frameOf({ ...cubeView, view: same, image: same }, 107n));
    replayer.replay(frameOf({ ...shadowSampler, sampler: same }, 108n));
    const image = replayer.images.get(same);
    check(
      image !== undefined &&
        replayer.imageViews.get(same) !== undefined &&
        replayer.samplers.get(same) !== undefined &&
        replayer.images.size === 1 &&
        replayer.imageViews.size === 1 &&
        replayer.samplers.size === 1,
      `a sampler may carry an image's and a view's handle bits without any table losing an entry (${replayer.images.size} images, ${replayer.imageViews.size} views, ${replayer.samplers.size} samplers)`
    );
    replayer.replay(frameOf({ ...destroySampler, sampler: same }, 109n));
    check(
      replayer.images.get(same) === image &&
        image.destroys === 0 &&
        replayer.imageViews.get(same) !== undefined,
      `and destroying the sampler leaves the image and the view alone (${image?.destroys} destroys)`
    );
  }
  {
    // **A sampler command before any device opened**, and **a `createSampler`
    // that throws** — the two failures every creation here shares, driven for
    // this one because an error that goes nowhere is the same bug as a dropped
    // reply one seam over.
    const bare = new Replayer({ gpu: stubGpu(async () => null) });
    bare.replay(frameOf(shadowSampler, 110n));
    const early = bare.takeError();

    const device = stubDevice([], {
      refuseSamplers: new Error('out of memory'),
    });
    const { replayer } = await readyWithDevice({ device });
    let thrown = null;
    try {
      replayer.replay(frameOf(shadowSampler, 111n));
    } catch (error) {
      thrown = error;
    }
    const refused = replayer.takeError();
    check(
      bare.samplers.size === 0 &&
        String(early).includes('before any device opened') &&
        thrown === null &&
        replayer.samplers.size === 0 &&
        String(refused).includes('out of memory'),
      `a CreateSampler with no device, and a createSampler that throws, are both recorded rather than thrown on (${JSON.stringify([early, refused])}, ${String(thrown)})`
    );
  }

  // ---- the SamplerAddressMode → GPUAddressMode mapping, row by row ---------
  //
  // Spelled out rather than compared against the table it is testing, for the
  // usage mappings' reason. Each mode in each of the three positions, so one
  // wired to the wrong word names itself instead of hiding behind its neighbour.
  {
    const wrong = [];
    for (const [name, webgpu] of [
      ['Repeat', 'repeat'],
      ['MirrorRepeat', 'mirror-repeat'],
      ['ClampToEdge', 'clamp-to-edge'],
    ]) {
      const answer = webgpuAddressModesFor([name, name, name]);
      if (answer.reason !== null || answer.modes.some((m) => m !== webgpu)) {
        wrong.push(`${name}: ${JSON.stringify(answer)}`);
      }
    }
    check(
      wrong.length === 0,
      wrong[0] ??
        'every SamplerAddressMode WebGPU can express maps to the GPUAddressMode this file names'
    );
    // The order is U, V, W and is not sorted, symmetrical or otherwise
    // recoverable: three different modes at once is the only shape that says so.
    checkEqual(
      webgpuAddressModesFor(['ClampToEdge', 'Repeat', 'MirrorRepeat']),
      { modes: ['clamp-to-edge', 'repeat', 'mirror-repeat'], reason: null },
      'and the three come back in the order the wire had them'
    );
    // The one with no row. Named per axis, because all three members are the
    // same enum and a message naming only the variant leaves a reader guessing.
    const refusedPerAxis = [];
    for (const at of [0, 1, 2]) {
      const modes = ['Repeat', 'Repeat', 'Repeat'];
      modes[at] = 'ClampToBorder';
      const answer = webgpuAddressModesFor(modes);
      const axis = 'UVW'[at];
      if (
        answer.modes !== null ||
        !String(answer.reason).includes(`${axis} is ClampToBorder`)
      ) {
        refusedPerAxis.push(`${axis}: ${JSON.stringify(answer)}`);
      }
    }
    check(
      refusedPerAxis.length === 0,
      refusedPerAxis[0] ??
        'ClampToBorder has no GPUAddressMode and is refused by the axis that carried it'
    );
    // A mode with no row at all is this file and `gpu-stream.js`'s table having
    // drifted, and is refused rather than answered with a neighbour.
    const drifted = webgpuAddressModesFor([
      'MirrorClampToEdge',
      'Repeat',
      'Repeat',
    ]);
    check(
      drifted.modes === null &&
        String(drifted.reason).includes('MirrorClampToEdge'),
      `a SamplerAddressMode this file has no row for is refused and named (${JSON.stringify(drifted)})`
    );
  }

  // ---- the anisotropy rule, case by case -----------------------------------
  //
  // A float meeting a `GPUSize32` whose WebIDL conversion is **modular**, so
  // every case is decided in `gpu-replay.js` rather than left to the browser.
  // The rows below are the whole rule, and the ones that pass are as important
  // as the ones that do not: flattening every ask to 1 would also make every
  // refusal here vacuous.
  {
    const linear = ['linear', 'linear', 'linear'];
    const mixed = ['linear', 'nearest', 'linear'];
    for (const [anisotropy, filters, expected, what] of [
      [1, mixed, 1, '1.0 disables anisotropy and needs no linear filter'],
      [1.9, mixed, 1, 'a value under 2 floors to 1, which is still disabled'],
      [4.5, linear, 4, 'a fractional value floors rather than rounding up'],
      [16, linear, 16, 'an integer ask beside linear filters is passed on'],
      [
        0xffff_ffff,
        linear,
        0xffff_ffff,
        'the largest GPUSize32 is still a value',
      ],
    ]) {
      checkEqual(
        webgpuMaxAnisotropyFor(anisotropy, filters),
        { maxAnisotropy: expected, reason: null },
        `maxAnisotropy: ${what}`
      );
    }
    const refusals = [];
    for (const [anisotropy, filters, phrase, what] of [
      [Number.NaN, linear, 'not a ratio', 'a NaN is not a ratio'],
      [Infinity, linear, 'not a ratio', 'an infinity is not a ratio'],
      [0.5, linear, 'below the 1.0', 'a value below the seam’s own floor'],
      [0, linear, 'below the 1.0', 'zero, which WebGPU validates against too'],
      [
        4_294_967_296,
        linear,
        'past the largest maxAnisotropy',
        'one past a GPUSize32, which WebIDL would wrap to 0',
      ],
      [
        LOD_NO_LIMIT,
        linear,
        'past the largest maxAnisotropy',
        'f32::MAX, which is lod_max’s sentinel and not this field’s',
      ],
      [
        16,
        mixed,
        "all three are 'linear'",
        'an ask above 1 beside a nearest filter',
      ],
    ]) {
      const answer = webgpuMaxAnisotropyFor(anisotropy, filters);
      if (
        answer.maxAnisotropy !== null ||
        !String(answer.reason).includes(phrase)
      ) {
        refusals.push(`${what}: ${JSON.stringify(answer)}`);
      }
    }
    check(
      refusals.length === 0,
      refusals[0] ??
        'and every anisotropy WebGPU cannot carry is refused with the reason named'
    );
  }
}
