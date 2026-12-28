//! Buffer clears, buffer/image/depth copies, copy ordering, and MSAA resolve
//! exercises.

use crcbl::hal::{
    Barriers,
    BufferDesc,
    BufferImageCopy,
    BufferUsage,
    ClearValue,
    ColorAttachment,
    CommandEncoderDesc,
    Extent3d,
    Format,
    ImageAspect,
    ImageBarrier,
    ImageCopy,
    ImageDesc,
    ImageSubresourceLayers,
    ImageSubresourceRange,
    ImageType,
    ImageUsage,
    ImageViewDesc,
    ImageViewType,
    LoadOp,
    MemoryLocation,
    Offset3d,
    Rect2d,
    RenderPassDesc,
    ResourceState,
    StoreOp,
    SubmitInfo,
};

use super::harness::{
    CLEAR,
    Exercise,
    Headless,
    LEVEL_TOLERANCE,
    POISON,
    expected_level,
    poisoned,
};

/// **A second copy into bytes the first just wrote lands after it.**
///
/// Two copies into one buffer, the second overwriting the tail of the first,
/// with the `TransferDst` to `TransferDst` barrier between them the seam asks a
/// caller for — the write-after-write hazard Vulkan requires a barrier for.
/// `crcbl-dx12` maps both sides of that barrier to `COPY_DEST` and records
/// nothing, so on D3D12 this is the question of whether a queue orders two
/// copies by itself: if it does not, the first copy's bytes can land over the
/// second's and the tail reads back as the first pattern.
///
/// The first copy is large and the second small on purpose. The overlap is the
/// last bytes the first copy writes, so a queue that let the second start while
/// the first was still in flight would have to be slow at exactly the place a
/// race is visible. Several rounds, because a race is a probability.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn a_second_copy_into_the_same_bytes_lands_after_the_first() {
    /// Bytes the first copy writes: large enough to still be in flight when the
    /// second is issued, on any queue that would let it be.
    const WHOLE: u64 = 32 << 20;
    /// Bytes the second copy writes, at the end of the destination.
    const TAIL: u64 = 64 << 10;
    /// Independent submissions of the pair.
    const ROUNDS: usize = 8;
    const FIRST: u8 = 0xA1;
    const SECOND: u8 = 0xB2;

    let headless = Headless::open();
    let device = headless.device.as_ref();
    let upload = |label, byte, size| {
        let buffer = device
            .create_buffer(&BufferDesc {
                label: Some(label),
                size,
                usage: BufferUsage::TRANSFER_SRC,
                memory: MemoryLocation::HostUpload,
            })
            .expect("a host-upload buffer");
        device
            .write_buffer(buffer, 0, &vec![byte; size as usize])
            .expect("a host-upload buffer is what write_buffer is for");
        buffer
    };
    let first = upload("first copy source", FIRST, WHOLE);
    let second = upload("second copy source", SECOND, TAIL);
    let destination = device
        .create_buffer(&BufferDesc {
            label: Some("copy after copy destination"),
            size: WHOLE,
            usage: BufferUsage::TRANSFER_DST | BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("a device-local buffer");
    let staging = device
        .create_buffer(&BufferDesc {
            label: Some("copy after copy readback"),
            size: WHOLE,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a host-readback buffer");
    let barrier = |from, to| crcbl::hal::BufferBarrier {
        buffer: destination,
        from,
        to,
        queue_transfer: None,
    };

    for round in 0..ROUNDS {
        let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
            label: Some("copy after copy"),
            queue: headless.queue,
        });
        encoder.pipeline_barrier(&Barriers {
            buffers: &[barrier(
                ResourceState::Undefined,
                ResourceState::TransferDst,
            )],
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
            src: first,
            src_offset: 0,
            dst: destination,
            dst_offset: 0,
            size: WHOLE,
        });
        encoder.pipeline_barrier(&Barriers {
            buffers: &[barrier(
                ResourceState::TransferDst,
                ResourceState::TransferDst,
            )],
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
            src: second,
            src_offset: 0,
            dst: destination,
            dst_offset: WHOLE - TAIL,
            size: TAIL,
        });
        encoder.pipeline_barrier(&Barriers {
            buffers: &[barrier(
                ResourceState::TransferDst,
                ResourceState::TransferSrc,
            )],
            ..Barriers::default()
        });
        encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
            src: destination,
            src_offset: 0,
            dst: staging,
            dst_offset: 0,
            size: WHOLE,
        });
        let commands = encoder.finish().expect("recording succeeded");
        device
            .submit(headless.queue, &SubmitInfo::new(&[commands]))
            .expect("submit");
        device.wait_idle().expect("idle");
        device.destroy_command_buffer(commands);

        let mut read = poisoned(WHOLE as usize);
        headless.readback(staging, WHOLE, &mut read);
        let (head, tail) = read.split_at((WHOLE - TAIL) as usize);
        if let Some(at) = head.iter().position(|byte| *byte != FIRST) {
            panic!(
                "round {round}: byte {at} is {:#04x} where only the first copy wrote, which put \
                 {FIRST:#04x} there",
                head[at]
            );
        }
        if let Some(at) = tail.iter().position(|byte| *byte != SECOND) {
            panic!(
                "round {round}: byte {} of the tail is {:#04x} where the second copy wrote \
                 {SECOND:#04x} after the first wrote {FIRST:#04x} — the two copies were not \
                 ordered, and the barrier between them did not order them",
                WHOLE - TAIL + at as u64,
                tail[at]
            );
        }
    }

    device.destroy_buffer(staging);
    device.destroy_buffer(destination);
    device.destroy_buffer(second);
    device.destroy_buffer(first);
    headless.finish();
}

/// The byte pattern a fill destination holds before the fill, so that a fill
/// which did nothing is distinguishable from one that worked.
///
/// Not `0`, and not any of the fill values below: a destination that still holds
/// this after a `fill_buffer` proves the call was dropped rather than performed.
const FILL_POISON: u32 = 0x5A5A_5A5A;

/// Drives [`CommandEncoder::fill_buffer`](crcbl::hal::CommandEncoder::fill_buffer)
/// and reports what actually reached memory.
///
/// The destination is primed with [`FILL_POISON`] through a copy first, so the
/// three outcomes are separable: zero means it worked, the poison means the
/// call was accepted and dropped, and an error out of `finish` means it was
/// refused.
///
/// It took a `value` and was driven three times — with `0`, with four equal
/// bytes for Metal's byte-wide fill, and with four different ones — until the
/// seam's fill became a clear. The two valued capabilities went with it.
pub(super) fn exercise_clear(headless: &Headless) -> Exercise {
    const BYTES: u64 = 16;
    let device = headless.device.as_ref();

    let prime = device
        .create_buffer(&BufferDesc {
            label: Some("fill prime"),
            size: BYTES,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a host-upload buffer");
    let target = device
        .create_buffer(&BufferDesc {
            label: Some("fill target"),
            size: BYTES,
            usage: BufferUsage::TRANSFER_DST | BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("a device-local buffer");
    let staging = device
        .create_buffer(&BufferDesc {
            label: Some("fill staging"),
            size: BYTES,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a host-readback buffer");

    let primer: Vec<u8> = FILL_POISON
        .to_le_bytes()
        .iter()
        .copied()
        .cycle()
        .take(BYTES as usize)
        .collect();
    device
        .write_buffer(prime, 0, &primer)
        .expect("a host-upload buffer is what write_buffer is for");

    let barrier = |buffer, from, to| crcbl::hal::BufferBarrier {
        buffer,
        from,
        to,
        queue_transfer: None,
    };
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("fill exercise"),
        queue: headless.queue,
    });
    encoder.pipeline_barrier(&Barriers {
        buffers: &[barrier(
            target,
            ResourceState::Undefined,
            ResourceState::TransferDst,
        )],
        ..Barriers::default()
    });
    encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
        src: prime,
        src_offset: 0,
        dst: target,
        dst_offset: 0,
        size: BYTES,
    });
    encoder.pipeline_barrier(&Barriers {
        buffers: &[barrier(
            target,
            ResourceState::TransferDst,
            ResourceState::TransferDst,
        )],
        ..Barriers::default()
    });
    encoder.clear_buffer(target, 0, BYTES);
    encoder.pipeline_barrier(&Barriers {
        buffers: &[barrier(
            target,
            ResourceState::TransferDst,
            ResourceState::TransferSrc,
        )],
        ..Barriers::default()
    });
    encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
        src: target,
        src_offset: 0,
        dst: staging,
        dst_offset: 0,
        size: BYTES,
    });

    let outcome = match encoder.finish() {
        Err(error) => Exercise::Refused(error),
        Ok(commands) => {
            device
                .submit(headless.queue, &SubmitInfo::new(&[commands]))
                .expect("submit");
            device.wait_idle().expect("idle");
            device.destroy_command_buffer(commands);

            let mut bytes = poisoned(BYTES as usize);
            headless.readback(staging, BYTES, &mut bytes);
            let words: Vec<u32> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
                .collect();
            if words.iter().all(|word| *word == 0) {
                Exercise::Worked
            } else if words.iter().all(|word| *word == FILL_POISON) {
                Exercise::SilentlyIgnored
            } else {
                panic!(
                    "clear_buffer left {words:#010x?}, which is neither the zero it writes \
                     nor the {FILL_POISON:#010x} the destination was primed with — so the clear \
                     wrote something, and wrote the wrong thing"
                );
            }
        }
    };

    device.destroy_buffer(staging);
    device.destroy_buffer(target);
    device.destroy_buffer(prime);
    outcome
}

/// The colour format the image-to-image exercise moves.
///
/// `crcbl-webgpu`'s copy-chain probe — the browser-side copy of this same claim,
/// `probe_copychain_image_desc` — moves `Rgba8Unorm`, and this follows it rather
/// than picking a second format: it is the one colour format every API on this
/// seam stores as four tightly packed bytes with no reinterpretation, so a texel
/// that came back changed is the copy's doing and not a conversion's.
const IMAGE_COPY_FORMAT: Format = Format::Rgba8Unorm;

/// Texels across the two images the exercise copies between.
///
/// **256 is what picks this number**, exactly as it picks
/// [`DEPTH_COPY_WIDTH`]: the image is loaded and read back through buffer
/// copies, and WebGPU — with `wgpu` behind it, which is a backend this suite
/// runs — requires a buffer↔image copy's row pitch to be a multiple of 256
/// bytes. An [`IMAGE_COPY_FORMAT`] row this wide is exactly 256 bytes.
const IMAGE_COPY_WIDTH: u32 = 64;

/// Rows the exercise copies.
///
/// More than one, so an image-to-image copy that moved a single row, or that
/// read one image at the other's pitch, fails instead of passing on row 0.
const IMAGE_COPY_HEIGHT: u32 = 4;

/// The texel the destination image is primed with before the image-to-image
/// copy.
///
/// [`FILL_POISON`]'s job for a texture: a destination that still holds this
/// after `copy_image_to_image` proves the call was accepted and dropped rather
/// than performed, which is the [`Exercise::SilentlyIgnored`] the seam's rule
/// against a quiet no-op exists to catch. Distinct from [`POISON`] as well as
/// from the pattern, so "the destination was never overwritten" stays separable
/// from "nothing reached the readback at all".
const IMAGE_COPY_POISON: u32 = 0x3C3C_3C3C;

/// Drives [`Capability::ImageToImageCopy`] and reports whether the destination
/// image ended up holding what the source held.
///
/// # Why this creates its own images
///
/// The fixture's images are the swapchain's, which this suite does not own and
/// cannot make a copy destination. Two `TRANSFER_SRC | TRANSFER_DST` images
/// created here are the whole fixture the capability needs — nothing renders
/// into either, so this asks about
/// [`copy_image_to_image`](crcbl::hal::CommandEncoder::copy_image_to_image)
/// alone rather than about a pass.
///
/// # What is asserted, and why a backend that does nothing cannot pass it
///
/// The shape is `crcbl-webgpu`'s copy-chain probe (`probe.rs`'s
/// `probe_copychain_*`, gated in the browser as group V of
/// `web/tools/probe-groups.mjs`): a pattern goes into a source image, the source
/// is copied to a destination image, and the destination is copied back out to a
/// buffer and read. The browser's copy relies on a fresh WebGPU texture being
/// zero-initialised to tell a dropped copy from a performed one; nothing on this
/// seam promises that, so the destination is **primed** with
/// [`IMAGE_COPY_POISON`] through a buffer→image copy of its own first. That is
/// what makes the three outcomes separable, and every one of them is closed:
///
/// * the pattern in the readback means both copies ran — [`Exercise::Worked`];
/// * [`IMAGE_COPY_POISON`] means the prime landed and the image-to-image copy
///   was accepted and dropped — [`Exercise::SilentlyIgnored`];
/// * an error out of [`finish`](crcbl::hal::CommandEncoder::finish) means it was
///   refused. No backend answers that way today — `crcbl-dx12` did until it
///   implemented the copy — but the arm stays because a refusal deferred to
///   `finish` is how this seam's encoders report one, and a backend that gains
///   the capability later must not be the reason this exercise stops handling
///   it.
///
/// Every texel of the pattern differs from every other, so a copy that moved
/// row 0 into every row, or that read either image at the wrong pitch, comes
/// back as values that are neither the pattern nor the poison and panics rather
/// than passing.
pub(super) fn exercise_image_to_image_copy(headless: &Headless) -> Exercise {
    let device = headless.device.as_ref();
    let texels = (IMAGE_COPY_WIDTH * IMAGE_COPY_HEIGHT) as usize;
    let bytes = (texels * 4) as u64;

    // An odd multiplier, so no two of these texels are equal: a repeated row and
    // a shifted pitch are both visible in the comparison rather than folded into
    // it.
    let pattern: Vec<u8> = (0..texels)
        .flat_map(|index| ((index as u32).wrapping_mul(2_654_435_761) ^ 0x5AA5_0FF0).to_le_bytes())
        .collect();
    // The premise the SilentlyIgnored arm rests on. A pattern texel that
    // happened to equal the poison would make a dropped copy read back as a
    // performed one for that texel, which is the exact confusion the priming
    // exists to remove.
    assert!(
        pattern
            .as_chunks::<4>()
            .0
            .iter()
            .all(|texel| *texel != IMAGE_COPY_POISON.to_le_bytes()),
        "a texel of this exercise's pattern equals IMAGE_COPY_POISON ({IMAGE_COPY_POISON:#010x}), \
         so a copy that was dropped and one that ran are no longer distinguishable"
    );
    let primer: Vec<u8> = IMAGE_COPY_POISON
        .to_le_bytes()
        .iter()
        .copied()
        .cycle()
        .take(bytes as usize)
        .collect();

    let host_buffer = |label, usage, memory| BufferDesc {
        label: Some(label),
        size: bytes,
        usage,
        memory,
    };
    let upload = device
        .create_buffer(&host_buffer(
            "image copy upload",
            BufferUsage::TRANSFER_SRC,
            MemoryLocation::HostUpload,
        ))
        .expect("a host-upload buffer");
    let prime = device
        .create_buffer(&host_buffer(
            "image copy prime",
            BufferUsage::TRANSFER_SRC,
            MemoryLocation::HostUpload,
        ))
        .expect("a host-upload buffer");
    let staging = device
        .create_buffer(&host_buffer(
            "image copy staging",
            BufferUsage::TRANSFER_DST,
            MemoryLocation::HostReadback,
        ))
        .expect("a host-readback buffer");
    device
        .write_buffer(upload, 0, &pattern)
        .expect("a host-upload buffer is what write_buffer is for");
    device
        .write_buffer(prime, 0, &primer)
        .expect("a host-upload buffer is what write_buffer is for");

    let describe = |label| ImageDesc {
        label: Some(label),
        image_type: ImageType::D2,
        extent: Extent3d::d2(IMAGE_COPY_WIDTH, IMAGE_COPY_HEIGHT),
        format: IMAGE_COPY_FORMAT,
        mip_levels: 1,
        samples: 1,
        usage: ImageUsage::TRANSFER_SRC | ImageUsage::TRANSFER_DST,
    };
    let source = device
        .create_image(&describe("image copy source"))
        .expect("a transfer-only colour image");
    let destination = device
        .create_image(&describe("image copy destination"))
        .expect("a transfer-only colour image");

    let subresource = ImageSubresourceLayers {
        aspect: ImageAspect::COLOR,
        mip: 0,
        base_layer: 0,
        layer_count: 1,
    };
    // Whole-subresource, tightly packed and at offset zero, for the same reason
    // the depth exercise's copies are: the row pitch and the buffer offset both
    // carry alignments a partial copy would have to satisfy by hand.
    let buffer_copy = |buffer, image| BufferImageCopy {
        buffer,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image,
        image_subresource: subresource,
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(IMAGE_COPY_WIDTH, IMAGE_COPY_HEIGHT),
    };
    let range = ImageSubresourceRange {
        aspect: ImageAspect::COLOR,
        base_mip: 0,
        mip_count: 1,
        base_layer: 0,
        layer_count: 1,
    };
    let barrier = |image, from, to| ImageBarrier::new(image, range, from, to);

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("image copy exercise"),
        queue: headless.queue,
    });
    encoder.pipeline_barrier(&Barriers {
        images: &[
            barrier(source, ResourceState::Undefined, ResourceState::TransferDst),
            barrier(
                destination,
                ResourceState::Undefined,
                ResourceState::TransferDst,
            ),
        ],
        ..Barriers::default()
    });
    encoder.copy_buffer_to_image(&buffer_copy(upload, source));
    encoder.copy_buffer_to_image(&buffer_copy(prime, destination));
    // The destination stays a transfer destination across its second write, so
    // this pair is the write-after-write barrier between the prime and the copy
    // under test — the same shape `exercise_fill` puts between its prime and its
    // fill.
    encoder.pipeline_barrier(&Barriers {
        images: &[
            barrier(
                source,
                ResourceState::TransferDst,
                ResourceState::TransferSrc,
            ),
            barrier(
                destination,
                ResourceState::TransferDst,
                ResourceState::TransferDst,
            ),
        ],
        ..Barriers::default()
    });
    encoder.copy_image_to_image(&ImageCopy {
        src: source,
        src_subresource: subresource,
        src_offset: Offset3d { x: 0, y: 0, z: 0 },
        dst: destination,
        dst_subresource: subresource,
        dst_offset: Offset3d { x: 0, y: 0, z: 0 },
        extent: Extent3d::d2(IMAGE_COPY_WIDTH, IMAGE_COPY_HEIGHT),
    });
    encoder.pipeline_barrier(&Barriers {
        images: &[barrier(
            destination,
            ResourceState::TransferDst,
            ResourceState::TransferSrc,
        )],
        ..Barriers::default()
    });
    encoder.copy_image_to_buffer(&buffer_copy(staging, destination));

    let outcome = match encoder.finish() {
        Err(error) => Exercise::Refused(error),
        Ok(commands) => {
            device
                .submit(headless.queue, &SubmitInfo::new(&[commands]))
                .expect("submit");
            device.wait_idle().expect("idle");
            device.destroy_command_buffer(commands);

            let mut read = poisoned(bytes as usize);
            headless.readback(staging, bytes, &mut read);
            if read == pattern {
                Exercise::Worked
            } else if read == primer {
                Exercise::SilentlyIgnored
            } else if read.iter().all(|byte| *byte == POISON) {
                // Not a capability verdict: the prime is a buffer→image copy and
                // the read is an image→buffer one, and every backend here
                // performs both. All-poison means neither reached the staging
                // buffer, so this exercise is broken rather than the
                // image-to-image copy refused.
                panic!(
                    "the staging buffer still holds {POISON:#04x} in all {bytes} bytes, so \
                     nothing was copied out of the destination image at all — neither the prime \
                     nor the readback landed, and this exercise proves nothing about \
                     copy_image_to_image either way"
                );
            } else {
                let wrong = read
                    .iter()
                    .zip(&pattern)
                    .position(|(got, want)| got != want)
                    .expect("the two differ, so some byte differs");
                panic!(
                    "the destination image came back changed: byte {wrong} of {bytes} is {:#04x} \
                     and the source held {:#04x}. It is neither the pattern nor the \
                     {IMAGE_COPY_POISON:#010x} the destination was primed with, so the copy moved \
                     something and moved the wrong thing — a pitch, an offset or a subresource \
                     one side read differently from the other.",
                    read[wrong], pattern[wrong],
                );
            }
        }
    };

    device.destroy_image(destination);
    device.destroy_image(source);
    device.destroy_buffer(staging);
    device.destroy_buffer(prime);
    device.destroy_buffer(upload);
    outcome
}

/// The format the depth-copy exercise moves a plane of.
///
/// **[`Format::D16Unorm`] and not the [`Format::D32Float`] a shadow atlas uses**,
/// because this exercise drives the copy in BOTH directions and `D32Float` has
/// only one: WebGPU — and `wgpu` with it, which is a backend this suite runs —
/// reads a float depth plane back to a buffer and has no defined layout to write
/// one from. `D16Unorm` is the depth format every API on this seam moves either
/// way, so a round trip through it asks the whole capability rather than half of
/// it. [`Capability::DepthImageCopy`]'s own documentation carries the table.
const DEPTH_COPY_FORMAT: Format = Format::D16Unorm;

/// Texels across the depth image the exercise round-trips.
///
/// **256 IS WHAT PICKS THIS NUMBER**, not a preference about test data. WebGPU
/// requires a buffer↔image copy's row pitch to be a multiple of 256 bytes and
/// [`BufferImageCopy::buffer_row_length`] is in *texels* with no padding field,
/// so a width whose natural row is not already a multiple of 256 has no legal
/// tightly-packed copy at all on two of this suite's backends. A
/// [`DEPTH_COPY_FORMAT`] row this wide is exactly 256 bytes.
const DEPTH_COPY_WIDTH: u32 = 128;

/// Rows the exercise round-trips.
///
/// More than one, so a copy that transposed its row pitch or moved a single row
/// fails. Every row holds different values — see [`exercise_depth_image_copy`] —
/// so a copy that wrote row 0 four times fails too.
const DEPTH_COPY_HEIGHT: u32 = 4;

/// Drives [`Capability::DepthImageCopy`] in **both** directions and reports
/// whether the depth plane survived the round trip.
///
/// # What is asserted, and why a backend that does nothing cannot pass it
///
/// A pattern is uploaded into the depth plane with
/// [`copy_buffer_to_image`](crcbl::hal::CommandEncoder::copy_buffer_to_image),
/// copied straight back out with
/// [`copy_image_to_buffer`](crcbl::hal::CommandEncoder::copy_image_to_buffer),
/// and compared texel for texel. Every texel differs from every other, so the
/// three ways this passes while being broken are each closed: a copy that moved
/// nothing leaves [`POISON`] in the destination and reads back as
/// [`Exercise::SilentlyIgnored`]; a copy that moved row 0 into every row, or
/// that read the image back at the wrong pitch, reads back values that are not
/// the ones sent. The upload is what makes the readback mean anything — a
/// readback of an image nobody wrote is a comparison against undefined contents,
/// which is a test that passes on a backend that returns whatever was in memory.
///
/// **The image is never an attachment.** It is created `TRANSFER_SRC |
/// TRANSFER_DST` and nothing renders into it, so this asks about the copy alone
/// rather than about a depth pass — which is `tests/forward_e2e/shadow.rs`'s
/// question and needs a pipeline this suite does not build.
pub(super) fn exercise_depth_image_copy(headless: &Headless) -> Exercise {
    let device = headless.device.as_ref();
    let texels = (DEPTH_COPY_WIDTH * DEPTH_COPY_HEIGHT) as usize;
    let bytes = (texels * 2) as u64;

    // Every texel its own value, and the two bytes of each differ from one
    // another: a swapped byte pair, a repeated row and a shifted pitch are all
    // visible in the comparison rather than folded into it.
    let pattern: Vec<u8> = (0..texels)
        .flat_map(|index| {
            let value = (index as u16).wrapping_mul(2749) ^ 0x5AA5;
            value.to_le_bytes()
        })
        .collect();

    let upload = device
        .create_buffer(&BufferDesc {
            label: Some("depth copy upload"),
            size: bytes,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a host-upload buffer");
    let staging = device
        .create_buffer(&BufferDesc {
            label: Some("depth copy staging"),
            size: bytes,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a host-readback buffer");
    let image = device
        .create_image(&ImageDesc {
            label: Some("depth copy image"),
            image_type: ImageType::D2,
            extent: Extent3d::d2(DEPTH_COPY_WIDTH, DEPTH_COPY_HEIGHT),
            format: DEPTH_COPY_FORMAT,
            mip_levels: 1,
            samples: 1,
            usage: ImageUsage::TRANSFER_SRC | ImageUsage::TRANSFER_DST,
        })
        .expect("a transfer-only depth image");
    device
        .write_buffer(upload, 0, &pattern)
        .expect("a host-upload buffer is what write_buffer is for");

    let subresource = ImageSubresourceLayers {
        aspect: ImageAspect::DEPTH,
        mip: 0,
        base_layer: 0,
        layer_count: 1,
    };
    // Whole-subresource, tightly packed and at offset zero. None of the three is
    // decoration: WebGPU permits no partial copy of a depth-stencil image at
    // all, and the row pitch and buffer offset both have alignments a partial
    // one would have to satisfy by hand.
    let copy = |buffer| BufferImageCopy {
        buffer,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image,
        image_subresource: subresource,
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: Extent3d::d2(DEPTH_COPY_WIDTH, DEPTH_COPY_HEIGHT),
    };
    let range = ImageSubresourceRange {
        aspect: ImageAspect::DEPTH,
        base_mip: 0,
        mip_count: 1,
        base_layer: 0,
        layer_count: 1,
    };

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("depth copy exercise"),
        queue: headless.queue,
    });
    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            image,
            range,
            ResourceState::Undefined,
            ResourceState::TransferDst,
        )],
        ..Barriers::default()
    });
    encoder.copy_buffer_to_image(&copy(upload));
    encoder.pipeline_barrier(&Barriers {
        images: &[ImageBarrier::new(
            image,
            range,
            ResourceState::TransferDst,
            ResourceState::TransferSrc,
        )],
        ..Barriers::default()
    });
    encoder.copy_image_to_buffer(&copy(staging));

    let outcome = match encoder.finish() {
        Err(error) => Exercise::Refused(error),
        Ok(commands) => {
            device
                .submit(headless.queue, &SubmitInfo::new(&[commands]))
                .expect("submit");
            device.wait_idle().expect("idle");
            device.destroy_command_buffer(commands);

            let mut read = poisoned(bytes as usize);
            headless.readback(staging, bytes, &mut read);
            if read == pattern {
                Exercise::Worked
            } else if read.iter().all(|byte| *byte == POISON) {
                Exercise::SilentlyIgnored
            } else {
                let wrong = read
                    .iter()
                    .zip(&pattern)
                    .position(|(got, want)| got != want)
                    .expect("the two differ, so some byte differs");
                panic!(
                    "the depth plane came back changed: byte {wrong} of {bytes} is {:#04x} and \
                     {:#04x} was written. Neither direction of this copy is allowed to \
                     reinterpret a depth texel — it is a blit of the plane's own bytes — so this \
                     is a pitch, an aspect or a format the backend read differently from the one \
                     it wrote.",
                    read[wrong], pattern[wrong],
                );
            }
        }
    };

    device.destroy_image(image);
    device.destroy_buffer(staging);
    device.destroy_buffer(upload);
    outcome
}

/// The format the MSAA resolve exercise clears, resolves and reads back.
///
/// **The sRGB one, deliberately.** This exercise owns both its images, so it
/// names a format rather than taking the ring's — and naming the sRGB spelling
/// is what lets the resolved texels be compared against [`expected_level`],
/// which is the same assertion
/// [`a_render_pass_clear_reaches_memory_with_the_colour_it_was_given`] makes
/// about a clear that was never multisampled. A resolve is free of the usual
/// question about *where* an sRGB average happens, because every sample of this
/// attachment holds one value: the mean of four identical samples is that
/// sample whether the hardware averages encoded levels or decoded light.
const MSAA_RESOLVE_FORMAT: Format = Format::Rgba8UnormSrgb;

/// Samples the multisampled colour target carries.
///
/// Four, which is the multisample level every backend on this seam reports —
/// `crcbl-vk`, for one, intersects the three `VkPhysicalDeviceLimits` sample
/// masks that matter. The exercise
/// reads [`crcbl::hal::Limits::max_sample_count`] rather than assuming it, and
/// says so instead of running, on a device that reports less.
const MSAA_RESOLVE_SAMPLES: u32 = 4;

/// Texels across the two targets the exercise resolves between.
///
/// **256 is what picks this number**, exactly as it picks [`IMAGE_COPY_WIDTH`]
/// and [`DEPTH_COPY_WIDTH`]: the resolve target is read back through a buffer
/// copy, and WebGPU — with `wgpu` behind it, which is a backend this suite runs
/// — requires such a copy's row pitch to be a multiple of 256 bytes. An
/// [`MSAA_RESOLVE_FORMAT`] row this wide is exactly 256 bytes.
const MSAA_RESOLVE_WIDTH: u32 = 64;

/// Rows the exercise resolves.
///
/// More than one, so a resolve that wrote a single row, or that walked the
/// destination at the multisampled target's pitch rather than the resolve
/// target's, fails instead of passing on row 0.
const MSAA_RESOLVE_HEIGHT: u32 = 4;

/// The byte every channel of the resolve target holds before the pass.
///
/// [`FILL_POISON`]'s job for this exercise's destination: a resolve target that
/// still holds this after the pass proves the resolve was accepted and dropped
/// rather than performed, which is the [`Exercise::SilentlyIgnored`] the seam's
/// rule against a quiet no-op exists to catch. Distinct from [`POISON`] too, so
/// "the resolve never wrote the target" stays separable from "nothing reached
/// the readback at all"; the exercise asserts it is also far enough from every
/// level [`CLEAR`] encodes to, which is what the `SilentlyIgnored` arm rests on.
const MSAA_RESOLVE_POISON: u8 = 0x69;

/// Why [`exercise_msaa_resolve`] declines a device whose multisample level is
/// below [`MSAA_RESOLVE_SAMPLES`].
///
/// The count itself is printed beside this rather than written into it: a
/// `&'static str` cannot carry the number the device reported.
const NO_MULTISAMPLING: &str = "this device reports a max_sample_count below the 4x this exercise resolves, so there is no \
     multisampled colour target to resolve from — the line above says what it reported";

/// Drives [`Capability::MsaaResolveAttachment`] and reports whether the pass's
/// resolve reached the single-sampled target it named.
///
/// # Why this needs no pipeline
///
/// **A clear needs no pipeline.** A resolve is an *end-of-pass* operation over
/// whatever the samples hold, and [`LoadOp::Clear`] puts a known value in every
/// one of them without a draw. So the pass here has no contents at all: it
/// clears a 4x multisampled colour target to [`CLEAR`], names a single-sampled
/// [`ColorAttachment::resolve`] view, and ends. That is why this one was driven
/// while its render-pass neighbour [`Capability::StencilReference`] was not,
/// until [`Raster`] gave the suite a pipeline to draw through.
///
/// # What is asserted, and why a backend that does nothing cannot pass it
///
/// This was `crcbl-wgpu`'s `an_msaa_pass_resolves_into_its_resolve_target` —
/// the one place in the workspace that attached a resolve view to a real
/// device, in a crate scheduled for deletion — brought to the seam and made
/// stricter in the two ways this suite's other exercises are:
///
/// * the resolve target is **primed** with [`MSAA_RESOLVE_POISON`] through a
///   buffer→image copy first, because a fresh image's contents are undefined on
///   this seam and a backend that dropped the resolve would otherwise be read
///   as one that performed it. The poison surviving is
///   [`Exercise::SilentlyIgnored`], which is exactly the bug that shipped in
///   `crcbl-wgpu` once: every `wgpu::RenderPassColorAttachment` was built with
///   `resolve_target: None`, so the pass rendered and nothing was ever
///   resolved — no error, no log, a wrong picture.
/// * the texels are compared against [`expected_level`] rather than against an
///   ordering. `red < green < blue` holds for [`CLEAR`] both encoded and
///   unencoded, so it cannot tell a target that skipped the sRGB encode from
///   one that applied it; the levels can, and they are 34 to 73 apart.
///
/// An error out of [`finish`](crcbl::hal::CommandEncoder::finish) is the third
/// outcome. No backend answers that way now — `crcbl-dx12` did until it learnt
/// to issue the `ResolveSubresource` after the pass that D3D12 wants instead of
/// a field on the attachment — but the arm stays, because a refusal deferred to
/// `finish` is how this seam's encoders report one.
///
/// # The multisampled *view* is what nothing had asked for before
///
/// [`ImageViewType`] has one D2 spelling and no multisampled one, so a backend
/// has to read the sample count off the image: `crcbl-dx12`'s `view::render_target`
/// does, choosing `D3D12_RTV_DIMENSION_TEXTURE2DMS`, and `crcbl-mtl`'s
/// `conv::view_texture_type` does not — every `ImageViewType::D2` becomes
/// `MTLTextureType::Type2D`, which is not among the types Metal will make a view
/// of a `Type2DMultisample` texture as. The `crcbl-wgpu` test this came from was
/// the only place in the workspace that had ever created a multisampled view at
/// all, and it ran on one backend — so this exercise is the first call to ask
/// `crcbl-mtl` and `crcbl-dx12` for one.
pub(super) fn exercise_msaa_resolve(headless: &Headless) -> Exercise {
    let device = headless.device.as_ref();
    let available = device.caps().limits.max_sample_count;
    if available < MSAA_RESOLVE_SAMPLES {
        eprintln!(
            "crcbl hal seam e2e: max_sample_count is {available}, below the \
             {MSAA_RESOLVE_SAMPLES} this exercise resolves"
        );
        return Exercise::Unexercised(NO_MULTISAMPLING);
    }

    let extent = Extent3d::d2(MSAA_RESOLVE_WIDTH, MSAA_RESOLVE_HEIGHT);
    let bytes = u64::from(MSAA_RESOLVE_WIDTH) * u64::from(MSAA_RESOLVE_HEIGHT) * 4;

    // The multisampled target first, and its failure is the capability's own
    // rather than a broken fixture: a backend that cannot create a multisampled
    // colour image has nothing for a resolve view to resolve *from*.
    let msaa = match device.create_image(&ImageDesc {
        label: Some("msaa resolve source"),
        image_type: ImageType::D2,
        extent,
        format: MSAA_RESOLVE_FORMAT,
        mip_levels: 1,
        samples: MSAA_RESOLVE_SAMPLES,
        // Attachment only: nothing copies this image, and a multisampled
        // transfer source is a usage WebGPU does not have at all.
        usage: ImageUsage::COLOR_ATTACHMENT,
    }) {
        Ok(image) => image,
        Err(error) => return Exercise::Refused(error),
    };
    let resolved = device
        .create_image(&ImageDesc {
            label: Some("msaa resolve target"),
            image_type: ImageType::D2,
            extent,
            format: MSAA_RESOLVE_FORMAT,
            mip_levels: 1,
            samples: 1,
            // Written by the prime, resolved into by the pass, read back out.
            usage: ImageUsage::COLOR_ATTACHMENT
                | ImageUsage::TRANSFER_SRC
                | ImageUsage::TRANSFER_DST,
        })
        .expect("a single-sampled colour image");

    let view = |image, label| ImageViewDesc {
        label: Some(label),
        image,
        view_type: ImageViewType::D2,
        format: MSAA_RESOLVE_FORMAT,
        range: ImageSubresourceRange::all(MSAA_RESOLVE_FORMAT),
    };
    let msaa_view = device
        .create_image_view(&view(msaa, "msaa resolve source view"))
        .expect("a view of the multisampled target");
    let resolved_view = device
        .create_image_view(&view(resolved, "msaa resolve target view"))
        .expect("a view of the resolve target");

    let prime = device
        .create_buffer(&BufferDesc {
            label: Some("msaa resolve prime"),
            size: bytes,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a host-upload buffer");
    let staging = device
        .create_buffer(&BufferDesc {
            label: Some("msaa resolve staging"),
            size: bytes,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a host-readback buffer");

    let primer = vec![MSAA_RESOLVE_POISON; bytes as usize];
    device
        .write_buffer(prime, 0, &primer)
        .expect("a host-upload buffer is what write_buffer is for");

    // What the resolved texels must be: the clear, through the encode its
    // format owes it. Computed once, and asserted to be nothing like the poison
    // — a level that landed within tolerance of it would make a resolve that
    // was dropped and one that ran read back the same, which is the exact
    // confusion the priming exists to remove.
    let want = [
        expected_level(CLEAR[0], MSAA_RESOLVE_FORMAT),
        expected_level(CLEAR[1], MSAA_RESOLVE_FORMAT),
        expected_level(CLEAR[2], MSAA_RESOLVE_FORMAT),
        expected_level(CLEAR[3], MSAA_RESOLVE_FORMAT),
    ];
    assert!(
        want.iter()
            .all(|level| level.abs_diff(MSAA_RESOLVE_POISON) > LEVEL_TOLERANCE),
        "a channel of {CLEAR:?} encodes to {want:?}, within {LEVEL_TOLERANCE} of the \
         {MSAA_RESOLVE_POISON:#04x} the resolve target is primed with, so a resolve that was \
         dropped and one that ran are no longer distinguishable"
    );

    let range = ImageSubresourceRange::all(MSAA_RESOLVE_FORMAT);
    let barrier = |image, from, to| ImageBarrier::new(image, range, from, to);
    let subresource = ImageSubresourceLayers {
        aspect: ImageAspect::COLOR,
        mip: 0,
        base_layer: 0,
        layer_count: 1,
    };
    // Whole-subresource, tightly packed and at offset zero, for the reason
    // `MSAA_RESOLVE_WIDTH` gives: a partial copy carries row-pitch and
    // buffer-offset alignments that would have to be satisfied by hand.
    let buffer_copy = |buffer| BufferImageCopy {
        buffer,
        buffer_offset: 0,
        buffer_row_length: 0,
        buffer_image_height: 0,
        image: resolved,
        image_subresource: subresource,
        image_offset: Offset3d { x: 0, y: 0, z: 0 },
        image_extent: extent,
    };

    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("msaa resolve exercise"),
        queue: headless.queue,
    });
    encoder.pipeline_barrier(&Barriers {
        images: &[
            barrier(
                msaa,
                ResourceState::Undefined,
                ResourceState::ColorAttachment,
            ),
            barrier(
                resolved,
                ResourceState::Undefined,
                ResourceState::TransferDst,
            ),
        ],
        ..Barriers::default()
    });
    encoder.copy_buffer_to_image(&buffer_copy(prime));
    // The resolve target is an attachment for the pass that writes it, so the
    // prime's write is ordered against the resolve by this transition — the
    // same shape `exercise_fill` puts between its prime and its fill, one
    // resource state along.
    encoder.pipeline_barrier(&Barriers {
        images: &[barrier(
            resolved,
            ResourceState::TransferDst,
            ResourceState::ColorAttachment,
        )],
        ..Barriers::default()
    });
    encoder.begin_render_pass(&RenderPassDesc {
        label: Some("msaa resolve clear"),
        color_attachments: &[ColorAttachment {
            view: msaa_view,
            resolve: Some(resolved_view),
            load: LoadOp::Clear,
            store: StoreOp::Store,
            clear: ClearValue::color(CLEAR),
        }],
        depth_stencil_attachment: None,
        render_area: Rect2d::from_size(MSAA_RESOLVE_WIDTH, MSAA_RESOLVE_HEIGHT),
        timestamp_writes: None,
        statistics_writes: None,
    });
    encoder.end_render_pass();
    encoder.pipeline_barrier(&Barriers {
        images: &[barrier(
            resolved,
            ResourceState::ColorAttachment,
            ResourceState::TransferSrc,
        )],
        ..Barriers::default()
    });
    encoder.copy_image_to_buffer(&buffer_copy(staging));

    let outcome = match encoder.finish() {
        Err(error) => Exercise::Refused(error),
        Ok(commands) => {
            device
                .submit(headless.queue, &SubmitInfo::new(&[commands]))
                .expect("submit");
            device.wait_idle().expect("idle");
            device.destroy_command_buffer(commands);

            let mut read = poisoned(bytes as usize);
            headless.readback(staging, bytes, &mut read);
            let off_by = |texel: &[u8]| {
                texel
                    .iter()
                    .zip(&want)
                    .any(|(got, expected)| got.abs_diff(*expected) > LEVEL_TOLERANCE)
            };
            if read == primer {
                Exercise::SilentlyIgnored
            } else if read.iter().all(|byte| *byte == POISON) {
                // Not a capability verdict: the prime is a buffer→image copy
                // and the read an image→buffer one, and every backend that gets
                // this far performs both. All-poison means neither reached the
                // staging buffer, so this exercise is broken rather than the
                // resolve dropped.
                panic!(
                    "the staging buffer still holds {POISON:#04x} in all {bytes} bytes, so nothing \
                     was copied out of the resolve target at all — neither the prime nor the \
                     readback landed, and this exercise proves nothing about the resolve either way"
                );
            } else if let Some((index, texel)) = read
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .find(|(_, texel)| off_by(*texel))
            {
                panic!(
                    "texel {index} of the resolve target came back as {texel:?} and a \
                     {MSAA_RESOLVE_FORMAT:?} target holding the clear {CLEAR:?} must put {want:?} \
                     there (±{LEVEL_TOLERANCE}). It is neither that nor the \
                     {MSAA_RESOLVE_POISON:#04x} the target was primed with, so the resolve wrote \
                     something and wrote the wrong thing.\n  \
                     encoded, which is what an sRGB target owes: {enc:?}\n  \
                     unencoded, which is what the linear values are: {lin:?}\n  \
                     Landing on the unencoded row means the resolve or the clear went through a \
                     view in the linear counterpart of this format.",
                    enc = [
                        expected_level(CLEAR[0], Format::Rgba8UnormSrgb),
                        expected_level(CLEAR[1], Format::Rgba8UnormSrgb),
                        expected_level(CLEAR[2], Format::Rgba8UnormSrgb),
                    ],
                    lin = [
                        expected_level(CLEAR[0], Format::Rgba8Unorm),
                        expected_level(CLEAR[1], Format::Rgba8Unorm),
                        expected_level(CLEAR[2], Format::Rgba8Unorm),
                    ],
                );
            } else {
                eprintln!(
                    "crcbl hal seam e2e: the {MSAA_RESOLVE_SAMPLES}x clear resolved to \
                     {:?} in {MSAA_RESOLVE_FORMAT:?}, against {want:?}",
                    &read[0..4]
                );
                Exercise::Worked
            }
        }
    };

    device.destroy_buffer(staging);
    device.destroy_buffer(prime);
    device.destroy_image_view(resolved_view);
    device.destroy_image_view(msaa_view);
    device.destroy_image(resolved);
    device.destroy_image(msaa);
    outcome
}
