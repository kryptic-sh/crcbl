//! Push-constant exercises across compute and graphics stages.

use crcbl::hal::{
    Barriers,
    BufferDesc,
    BufferUsage,
    CommandEncoderDesc,
    HalError,
    MemoryLocation,
    PrimitiveState,
    ResourceState,
    SubmitInfo,
};

use super::harness::{
    Exercise,
    Headless,
    poisoned,
};
use super::raster::{
    RASTER_BACKGROUND,
    RASTER_FIRST,
    RASTER_HEIGHT,
    RASTER_SECOND,
    RASTER_WIDTH,
    Raster,
    raster_drawn,
    raster_levels,
    raster_pipeline,
    raster_texel,
    raster_texel_is,
};

/// The word every element of the push-constant destination holds before the
/// dispatch.
///
/// [`FILL_POISON`]'s job for this exercise, and a different value from it and
/// from [`IMAGE_COPY_POISON`] so that "this destination was never written" stays
/// separable from "some other exercise's primer reached it". A destination that
/// still holds this after the dispatch is a dispatch that produced nothing at
/// all — which is a different reading from the constants having gone missing,
/// and [`push_constant_dispatch`] keeps the two apart.
const PUSH_CONSTANT_POISON: u32 = 0x5A5A_A5A5;

/// The block [`exercise_push_constants_on_compute`] pushes.
///
/// **One distinct word per index, not a repeated value.**
/// `push_constant_probe.slang` writes `values[i]` into element `i` of its
/// destination and reads nothing else, so a block that arrived shifted — a range
/// whose offset a backend applied twice, a root-constant slot off by one —
/// comes back as the right four words in the wrong four elements. A repeated
/// value could not tell that from a correct dispatch; this pattern makes the
/// comparison name the element that moved.
///
/// Each word differs from every other in both halves, so a rotation and a
/// byte-swap are both visible rather than folded into each other.
const PUSHED: crcbl::shaders::push_constant_probe::Constants =
    crcbl::shaders::push_constant_probe::Constants {
        values: [0x1111_0001, 0x2222_0002, 0x3333_0003, 0x4444_0004],
    };

// The premise both `SilentlyIgnored` arms rest on, checked at compile time
// because every side is a constant. A pushed word equal to the poison would make
// a dispatch that never ran read back as one that worked, and a pushed word of
// zero would do the same for a block that arrived empty — which are the two
// confusions those arms exist to separate.
const _: () = {
    let mut index = 0;
    while index < crcbl::shaders::push_constant_probe::WORD_COUNT {
        assert!(
            PUSHED.values[index] != PUSH_CONSTANT_POISON,
            "a word of PUSHED equals PUSH_CONSTANT_POISON, so a dispatch that never ran and one \
             that delivered the block are no longer distinguishable"
        );
        assert!(
            PUSHED.values[index] != 0,
            "a word of PUSHED is zero, so a push-constant block that arrived empty and one that \
             was delivered are no longer distinguishable"
        );
        index += 1;
    }
};

/// Drives [`Capability::PushConstants`] through **both** halves of the surface
/// it names, and reports the first one that is not [`Exercise::Worked`].
///
/// The capability is stage-agnostic by its own definition — `push_constants` and
/// the `PipelineLayoutDesc::push_constants` range they are written through — and
/// for a long time only [`exercise_push_constants_on_compute`] existed, so it
/// counted as driven on every backend while nothing anywhere pushed a constant
/// through a graphics pipeline. The plumbing is genuinely different there: D3D12
/// computes the root parameter's shader visibility from the range's stages,
/// Metal has one argument table per stage and sends the block with
/// `setVertexBytes:`/`setFragmentBytes:` — recorded rather than written eagerly —
/// and Vulkan's stage mask is a value a compute-only range never varies.
/// [`exercise_push_constants_on_graphics`] is the other half.
///
/// **Sequential rather than combined**, because the two halves are not
/// independent answers about one device: the graphics half builds its own
/// pipeline layout with its own range, and a backend that refuses at layout
/// creation refuses both. Running it after a compute half that did not work
/// would report the same refusal twice and hide which one was asked first.
pub(super) fn exercise_push_constants(headless: &Headless) -> Exercise {
    match exercise_push_constants_on_compute(headless, PushOrder::AfterPipeline) {
        Exercise::Worked => exercise_push_constants_on_graphics(headless),
        other => other,
    }
}

/// Drives [`Capability::PushConstants`] from a compute dispatch and reports
/// whether the words the caller pushed are the words the shader read.
///
/// # Why this one needs its own fixture
///
/// [`ComputeProbe`] cannot answer it. Its layout declares
/// `push_constants: None` and `compute_probe.slang` reads its element count from
/// a bound uniform, so nothing in that dispatch could distinguish a push constant
/// that arrived from one that never left. This builds the second compute
/// fixture in the file instead: one storage buffer, no uniform, no source — and
/// `crcbl_shaders::PUSH_CONSTANT_PROBE`, whose only input besides the destination
/// binding is the block.
///
/// # What is asserted, and why a backend that does nothing cannot pass it
///
/// The destination is primed with [`PUSH_CONSTANT_POISON`] through a copy from a
/// host buffer — a copy rather than a `fill_buffer`, for the reason
/// [`ComputeProbe::run`] gives: wgpu offers only a zero fill, and zero is exactly
/// the value an unwritten destination is indistinguishable from. Then
/// [`PUSHED`] goes in through
/// [`push_constants`](crcbl::hal::CommandEncoder::push_constants), one group is
/// dispatched, and the buffer is read back and compared word for word:
///
/// * the pattern — the shader obtained four values it had no other way to reach,
///   at the elements the block's offsets put them. [`Exercise::Worked`].
/// * [`PUSH_CONSTANT_POISON`] throughout — the prime landed and the dispatch
///   produced nothing at all. [`Exercise::SilentlyIgnored`].
/// * zeros throughout — the prime was overwritten, so the shader ran, and the
///   block it read was empty. This is what a `push_constants` call that was
///   accepted and dropped actually looks like, and it is deliberately a
///   *different* value from the poison so the two stay apart:
///   [`Exercise::SilentlyIgnored`] as well, because both are the seam accepting
///   a request and changing nothing observable.
/// * anything else — the constants reached the shader wrong, and the panic names
///   the first element that disagreed.
///
/// # A refusal can arrive at three different points
///
/// [`Capability::PushConstants`] is the one capability whose refusal the seam
/// pins to a *place*: `crcbl_hal::pipeline` requires
/// [`PipelineLayoutDesc::push_constants`](crcbl::hal::PipelineLayoutDesc) to fail
/// at layout creation rather than have the writes dropped later. `crcbl-mtl`
/// and `crcbl-dx12` do exactly that today — both return
/// [`HalError::Unsupported`] from `create_pipeline_layout`. But a backend that
/// gains the range and not the write would refuse at pipeline creation, and one
/// that defers its errors would refuse at
/// [`finish`](crcbl::hal::CommandEncoder::finish), so all three points return
/// [`Exercise::Refused`] rather than the first one alone. Anything less and the
/// two open `PushConstants` divergence rows would have to be re-plumbed the day
/// they are closed.
///
/// The shader module is the one step that panics instead. It is reached only
/// after the layout was accepted, which no backend without push constants gets
/// to — and the artifact ships SPIR-V, MSL and DXIL but deliberately no WGSL,
/// because WGSL has no push constants at all. A backend that accepted the range
/// and then rejected the artifact is a fixture that needs looking at, not a
/// capability answer.
///
/// # Why the shader selects components with a switch rather than indexing
///
/// **Fixed, and recorded because the measurement is the reason the shader is
/// written the way it is.** It was once a real failure of the fixture rather
/// than of any backend, and it made a `CRCBL_GPU=vk` run go red on an AMD card
/// while passing on a software one. `push_constant_probe.slang` used to read
/// `constants.values[index]` with `index` taken from `SV_DispatchThreadID`,
/// which Slang emits as an `OpAccessChain` into the push-constant vector with a
/// per-invocation index.
/// NIR defines the offset of a `load_push_constant` as dynamically uniform, so
/// ACO is entitled to scalarise it — and does. Measured here on Mesa 26.1.7:
/// `RADV_DEBUG=shaders` shows `v_readfirstlane_b32 s3, v0` ahead of the
/// `s_load_b32`, so every invocation reads the block at lane 0's offset and all
/// four elements come back holding `values[0]`. Both RADV adapters on this
/// machine — a discrete Navi31 and an integrated Raphael — answer that way;
/// llvmpipe, which addresses per lane, returns the four words correctly.
///
/// Nothing this file could do fixed it: the exercise, the range and the write were
/// all correct, and the shader was what had to change. It now selects constant
/// components (`values.x`/`.y`/`.z`/`.w` through a `switch`) rather than
/// indexing through a pointer, which keeps the one-`uint4` layout the source
/// argues for and takes the divergent index out of the load. The exercise
/// passes on both RADV adapters here as well as on llvmpipe.
///
/// **Do not put the index back.** It reads more naturally and it is the form
/// that was measured wrong.
fn exercise_push_constants_on_compute(headless: &Headless, order: PushOrder) -> Exercise {
    use crcbl::shaders::push_constant_probe::{
        CONSTANTS_BYTES,
        WORD_COUNT,
        WORKGROUP_SIZE,
    };

    let device = headless.device.as_ref();
    let bytes = u64::from(CONSTANTS_BYTES);

    let prime = device
        .create_buffer(&BufferDesc {
            label: Some("push constant prime"),
            size: bytes,
            usage: BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::HostUpload,
        })
        .expect("a host-upload buffer");
    let destination = device
        .create_buffer(&BufferDesc {
            label: Some("push constant destination"),
            size: bytes,
            usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST | BufferUsage::TRANSFER_SRC,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("a device-local buffer");
    let staging = device
        .create_buffer(&BufferDesc {
            label: Some("push constant readback"),
            size: bytes,
            usage: BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::HostReadback,
        })
        .expect("a host-readback buffer");

    let primer: Vec<u8> = core::iter::repeat_n(PUSH_CONSTANT_POISON, WORD_COUNT)
        .flat_map(u32::to_le_bytes)
        .collect();
    device
        .write_buffer(prime, 0, &primer)
        .expect("a host-upload buffer is what write_buffer is for");

    // One binding, because the shader has one: the block is the only other
    // thing the dispatch reads, which is what makes the readback evidence about
    // the block rather than about whatever else was bound.
    let layout_entries = [crcbl::hal::BindGroupLayoutEntry {
        binding: 0,
        visibility: crcbl::hal::ShaderStages::COMPUTE,
        kind: crcbl::hal::BindingKind::StorageBuffer {
            read_only: false,
            dynamic: false,
            stride: size_of::<u32>() as u32,
        },
        count: 1,
        flags: crcbl::hal::BindingFlags::empty(),
    }];
    let bind_group_layout = device
        .create_bind_group_layout(&crcbl::hal::BindGroupLayoutDesc {
            label: Some("push constant probe"),
            entries: &layout_entries,
        })
        .expect("a one-binding layout");
    let group_entries = [crcbl::hal::BindGroupEntry {
        binding: 0,
        array_index: 0,
        resource: crcbl::hal::BindingResource::whole_buffer(destination),
    }];
    let bind_group = device
        .create_bind_group(&crcbl::hal::BindGroupDesc {
            label: Some("push constant probe"),
            layout: bind_group_layout,
            entries: &group_entries,
            variable_count: None,
        })
        .expect("a bind group");

    let set_layouts = [bind_group_layout];
    // The range the artifacts were measured at: the SPIR-V decorates the block's
    // only member `Offset 0` and nothing sits in front of it on any target, so
    // the whole block is one range starting at zero.
    let outcome = match device.create_pipeline_layout(&crcbl::hal::PipelineLayoutDesc {
        label: Some("push constant probe"),
        bind_group_layouts: &set_layouts,
        push_constants: Some(crcbl::hal::PushConstantRange {
            stages: crcbl::hal::ShaderStages::COMPUTE,
            offset: 0,
            size: CONSTANTS_BYTES,
        }),
    }) {
        Err(error) => Exercise::Refused(error),
        Ok(pipeline_layout) => {
            let module = device
                .create_shader_module(&crcbl::hal::ShaderModuleDesc {
                    label: Some("push_constant_probe.slang"),
                    spirv: crcbl::shaders::PUSH_CONSTANT_PROBE.spirv(),
                    // `None`, and that is the artifact rather than an omission:
                    // the source declares no `wgsl` target because WGSL has no
                    // push constants.
                    wgsl: crcbl::shaders::PUSH_CONSTANT_PROBE.wgsl(),
                    msl: crcbl::shaders::PUSH_CONSTANT_PROBE.msl(),
                    dxil: &crcbl::shaders::PUSH_CONSTANT_PROBE.dxil_containers(),
                })
                .expect(
                    "this backend accepted a push-constant range and then refused the committed \
                     push_constant_probe artifact — see the note above; that is a fixture problem \
                     rather than a capability answer",
                );
            let entry_point = crcbl::shaders::PUSH_CONSTANT_PROBE
                .entry_point(crcbl::shaders::Stage::Compute)
                .expect("the probe has exactly one compute entry point");
            let outcome = match device.create_compute_pipeline(&crcbl::hal::ComputePipelineDesc {
                label: Some("push constant probe"),
                layout: pipeline_layout,
                compute: crcbl::hal::ShaderEntry {
                    module,
                    entry_point,
                },
                workgroup_size: [WORKGROUP_SIZE, 1, 1],
            }) {
                Err(error) => Exercise::Refused(error),
                Ok(pipeline) => {
                    let push = |e: &mut dyn crcbl::hal::CommandEncoder| {
                        e.push_constants(
                            crcbl::hal::ShaderStages::COMPUTE,
                            0,
                            &PUSHED.to_bytes(),
                            pipeline_layout,
                        );
                    };
                    let outcome =
                        push_constant_dispatch(headless, prime, destination, staging, bytes, |e| {
                            if order == PushOrder::BeforePipeline {
                                push(e);
                            }
                            e.bind_compute_pipeline(pipeline);
                            e.bind_group(0, bind_group, &[], pipeline_layout);
                            if order == PushOrder::AfterPipeline {
                                push(e);
                            }
                            // One group, which is wider than WORD_COUNT on
                            // purpose: the shader's bounds check is a branch this
                            // dispatch really takes.
                            e.dispatch(1, 1, 1);
                        });
                    device.destroy_compute_pipeline(pipeline);
                    outcome
                }
            };
            device.destroy_shader_module(module);
            device.destroy_pipeline_layout(pipeline_layout);
            outcome
        }
    };

    device.destroy_bind_group(bind_group);
    device.destroy_bind_group_layout(bind_group_layout);
    device.destroy_buffer(staging);
    device.destroy_buffer(destination);
    device.destroy_buffer(prime);
    outcome
}

/// Where [`exercise_push_constants_on_compute`] records its `push_constants`
/// call relative to binding the pipeline it dispatches with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PushOrder {
    /// The order the capability exercise uses, and every renderer here.
    AfterPipeline,
    /// Before any pipeline is bound, which the seam permits — `push_constants`
    /// names its layout — and which
    /// [`push_constants_recorded_before_their_pipeline_reach_the_dispatch`]
    /// holds a backend to.
    BeforePipeline,
}

/// **Push constants recorded before their pipeline reach the dispatch.**
///
/// The seam's `push_constants` names the layout it writes through, so nothing
/// requires a pipeline to be bound first, and Vulkan's `vkCmdPushConstants`
/// needs none. D3D12's root constants are arguments to the command list's
/// root signature, and before a pipeline there is none unless the backend sets
/// the layout's own — the defect `bind_group` had, where AMD's driver removed
/// the device at `Close` while WARP recorded the call.
///
/// [`Capability::PushConstants`] decides whether there is anything to ask: a
/// device that declares it absent refuses at layout creation, which the
/// capability test already holds it to.
#[test]
#[ignore = "needs a real GPU and a backend pin; run tests/run-hal-seam-e2e.sh"]
fn push_constants_recorded_before_their_pipeline_reach_the_dispatch() {
    use crcbl::hal::{
        Capability,
        Support,
    };

    let headless = Headless::open_with_every_optional_feature();
    match headless.device.supports(Capability::PushConstants) {
        Support::Yes => {
            match exercise_push_constants_on_compute(&headless, PushOrder::BeforePipeline) {
                Exercise::Worked => {}
                other => panic!(
                    "push constants recorded before the pipeline did not reach the dispatch, where \
                 the same recording with the push after the pipeline does: {other:?}"
                ),
            }
        }
        Support::No(why) | Support::NotOnThisDevice(why) => eprintln!(
            "crcbl hal seam e2e: this device declares no push constants ({why}), so there is no \
             order to ask about"
        ),
    }

    headless.finish();
}

/// Primes the destination, runs `record` inside a compute pass, and reads the
/// destination back as words — or hands back the error `finish` refused with.
///
/// Split out of [`exercise_push_constants_on_compute`] so the recording — which
/// is the only part that is about push constants — sits next to the pipeline it
/// needs, with the barriers and the submit out of the way, and shared with
/// [`exercise_bindless_descriptor_array`] once that arrived: the two differ in
/// what they record and in what the words are compared against, and in nothing
/// between. The barrier shape is [`ComputeProbe::run`]'s, and for its reasons.
///
/// # Errors
///
/// Whatever [`finish`](crcbl::hal::CommandEncoder::finish) refused with, for a
/// backend that defers its errors to the end of recording. Every caller turns
/// that into [`Exercise::Refused`].
pub(super) fn primed_dispatch(
    headless: &Headless,
    prime: crcbl::hal::BufferHandle,
    destination: crcbl::hal::BufferHandle,
    staging: crcbl::hal::BufferHandle,
    bytes: u64,
    record: impl FnOnce(&mut dyn crcbl::hal::CommandEncoder),
) -> Result<Vec<u32>, HalError> {
    let device = headless.device.as_ref();
    let barrier = |buffer, from, to| crcbl::hal::BufferBarrier {
        buffer,
        from,
        to,
        queue_transfer: None,
    };
    let mut encoder = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("push constant exercise"),
        queue: headless.queue,
    });
    encoder.pipeline_barrier(&Barriers {
        buffers: &[barrier(
            destination,
            ResourceState::Undefined,
            ResourceState::TransferDst,
        )],
        ..Barriers::default()
    });
    encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
        src: prime,
        src_offset: 0,
        dst: destination,
        dst_offset: 0,
        size: bytes,
    });
    encoder.pipeline_barrier(&Barriers {
        buffers: &[barrier(
            destination,
            ResourceState::TransferDst,
            ResourceState::ShaderReadWrite,
        )],
        ..Barriers::default()
    });

    encoder.begin_compute_pass(&crcbl::hal::ComputePassDesc {
        label: Some("push constant probe"),
        timestamp_writes: None,
        statistics_writes: None,
    });
    record(encoder.as_mut());
    encoder.end_compute_pass();

    encoder.pipeline_barrier(&Barriers {
        buffers: &[barrier(
            destination,
            ResourceState::ShaderReadWrite,
            ResourceState::TransferSrc,
        )],
        ..Barriers::default()
    });
    encoder.copy_buffer_to_buffer(&crcbl::hal::BufferCopy {
        src: destination,
        src_offset: 0,
        dst: staging,
        dst_offset: 0,
        size: bytes,
    });

    let commands = encoder.finish()?;
    device
        .submit(headless.queue, &SubmitInfo::new(&[commands]))
        .expect("submit");
    device.wait_idle().expect("idle");
    device.destroy_command_buffer(commands);

    let mut read = poisoned(bytes as usize);
    headless.readback(staging, bytes, &mut read);
    Ok(read
        .as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
        .collect())
}

/// Says which of the three outcomes a push-constant dispatch produced.
///
/// The classification is what is left of [`primed_dispatch`]'s old body once the
/// mechanics moved out: the words come from a dispatch of
/// `push_constant_probe.slang`, and every arm below is about [`PUSHED`].
fn push_constant_dispatch(
    headless: &Headless,
    prime: crcbl::hal::BufferHandle,
    destination: crcbl::hal::BufferHandle,
    staging: crcbl::hal::BufferHandle,
    bytes: u64,
    record: impl FnOnce(&mut dyn crcbl::hal::CommandEncoder),
) -> Exercise {
    let words = match primed_dispatch(headless, prime, destination, staging, bytes, record) {
        Err(error) => return Exercise::Refused(error),
        Ok(words) => words,
    };

    if words == PUSHED.values {
        Exercise::Worked
    } else if words.iter().all(|word| *word == PUSH_CONSTANT_POISON) {
        // The prime is all that ever reached the buffer, so the dispatch itself
        // produced nothing.
        eprintln!(
            "crcbl hal seam e2e: the destination still holds {PUSH_CONSTANT_POISON:#010x} \
             throughout, so the dispatch wrote nothing at all"
        );
        Exercise::SilentlyIgnored
    } else if words.iter().all(|word| *word == 0) {
        // **The shape a dropped `push_constants` actually takes**, and it is not
        // the poison: the dispatch ran — the poison is gone, so the shader did
        // write every element — and the block it read was empty. Measured rather
        // than assumed, by deleting the `push_constants` call from the recording
        // above and running it: the readback came back four zeros where the
        // poison had been. A backend that accepts the write and never delivers
        // it lands here, which is the outcome the seam's rule against a quiet
        // no-op exists to catch.
        eprintln!(
            "crcbl hal seam e2e: the dispatch overwrote the prime with zeros, so the shader ran \
             and the push-constant block it read was empty"
        );
        Exercise::SilentlyIgnored
    } else {
        let index = words
            .iter()
            .zip(PUSHED.values)
            .position(|(got, want)| *got != want)
            .expect("the two agree word for word only on the arm above");
        panic!(
            "element {index} of the destination came back {:#010x} where {:#010x} was pushed. The \
             dispatch left {words:#010x?} and the block pushed was {:#010x?}. The shader writes \
             values[i] into element i and reads nothing else, so every word here came out of the \
             block and landed in the wrong place — the right constants written somewhere else, \
             which is a wrong picture with a clean log. Three things produce it, and the readback \
             above says which: the range reached the shader at the wrong offset, only part of the \
             block was delivered, or every element holds one and the same pushed word. That \
             last shape had a known cause once — a driver scalarising a divergent index into the \
             block — and the shader was changed to a component `switch` so it cannot arise that \
             way any more; see `exercise_push_constants_on_compute`. Seeing it now is a new \
             defect rather than that one.",
            words[index], PUSHED.values[index], PUSHED.values,
        )
    }
}

/// The clip-space rectangle the **first** draw's block spans.
///
/// The left band of the colour target, full height. Full height is not decoration:
/// the seam samples the target's centre row, and a rectangle symmetric about
/// `y = 0` is one whose coverage of that row does not depend on which sign
/// convention clip-space Y carries — [`RASTER_TRIANGLE`]'s reason for being
/// symmetric about `x = 0`, and the same reason this exercise separates its two
/// draws by *column* and never by row.
const PUSH_CONSTANT_FIRST_RECT: [f32; 4] = [-0.9, -1.0, -0.1, 1.0];

/// The clip-space rectangle the **second** draw's block spans: the right band,
/// disjoint from [`PUSH_CONSTANT_FIRST_RECT`] with the target's middle columns
/// left as background between them.
const PUSH_CONSTANT_SECOND_RECT: [f32; 4] = [0.1, -1.0, 0.9, 1.0];

/// The column [`exercise_push_constants_on_graphics`] reads the first draw's
/// verdict from, well inside [`PUSH_CONSTANT_FIRST_RECT`] and well outside the
/// second's — which the exercise checks rather than assumes.
const PUSH_CONSTANT_FIRST_COLUMN: u32 = RASTER_WIDTH / 4;

/// The column the second draw's verdict is read from.
const PUSH_CONSTANT_SECOND_COLUMN: u32 = RASTER_WIDTH - RASTER_WIDTH / 4;

/// Whether the centre of `column` falls strictly inside the clip-space span
/// `rect` covers.
///
/// The premise both verdicts rest on, so it is computed from the rectangle the
/// shader is actually handed rather than restated as a pixel range beside it: a
/// rectangle edited without its sample column moving with it would otherwise
/// read the background and be scored as a block that never arrived.
fn push_constant_column_is_covered(rect: [f32; 4], column: u32) -> bool {
    let [min_x, _, max_x, _] = rect;
    let centre = (f64::from(column) + 0.5) / f64::from(RASTER_WIDTH) * 2.0 - 1.0;
    centre > f64::from(min_x) && centre < f64::from(max_x)
}

/// What the two draws left in the colour target.
#[derive(Debug)]
struct BandRead {
    /// The texel at [`PUSH_CONSTANT_FIRST_COLUMN`] of the centre row.
    first: [u8; 4],
    /// The texel at [`PUSH_CONSTANT_SECOND_COLUMN`] of the centre row.
    second: [u8; 4],
    /// Texels that are not [`RASTER_BACKGROUND`], for a panic that has to say
    /// what the pass actually covered.
    drawn: usize,
}

impl BandRead {
    fn from_bytes(read: &[u8]) -> Self {
        let row = RASTER_HEIGHT / 2;
        Self {
            first: raster_texel(read, PUSH_CONSTANT_FIRST_COLUMN, row),
            second: raster_texel(read, PUSH_CONSTANT_SECOND_COLUMN, row),
            drawn: raster_drawn(read),
        }
    }

    /// The two texels and the levels each colour in play would have put there.
    fn diagnosis(&self) -> String {
        format!(
            "column {PUSH_CONSTANT_FIRST_COLUMN} is {:?} and column {PUSH_CONSTANT_SECOND_COLUMN} \
             is {:?}, with {} of {} texels not the background.\n  background {:?}\n  first {:?}\n  \
             second {:?}",
            self.first,
            self.second,
            self.drawn,
            RASTER_WIDTH * RASTER_HEIGHT,
            raster_levels(RASTER_BACKGROUND),
            raster_levels(RASTER_FIRST),
            raster_levels(RASTER_SECOND),
        )
    }
}

/// Drives [`Capability::PushConstants`] from a graphics pipeline: **two draws in
/// one render pass, with different blocks, each asserting it saw its own.**
///
/// # Two draws, because one cannot tell a copied block from a shared one
///
/// A single draw is satisfied by any implementation that delivers *a* block —
/// including one that keeps a pointer into a shadow a later
/// [`push_constants`](crcbl::hal::CommandEncoder::push_constants) splices in
/// place, which is exactly what `crcbl-mtl`'s `RenderCommand::PushConstants`
/// carries a `Vec<u8>` copy to prevent. So this pushes one block, draws, pushes
/// a second, and draws again, and the two draws are told apart in the picture
/// rather than by which call was made.
///
/// # The two stages read different halves of the block
///
/// `push_constant_raster.slang` takes its **rectangle** from the block in the
/// vertex stage and its **colour** from the block in the fragment stage, and
/// pulls no vertices from anywhere — the pipeline layout carries no bind group
/// at all. So a pixel of the expected colour in the expected column is a value
/// the pipeline had no source for other than the block, and a block that reached
/// one stage and not the other is visible rather than folded into one verdict:
///
/// * the fragment stage alone — `rect` arrived zero, all four corners collapse
///   onto the clip-space origin and **nothing is drawn at all**;
/// * the vertex stage alone — the bands are drawn in black, which no colour here
///   is, and the final arm names the texel.
///
/// # What each reading means
///
/// The first draw's block spans [`PUSH_CONSTANT_FIRST_RECT`] in [`RASTER_FIRST`]
/// and the second's spans [`PUSH_CONSTANT_SECOND_RECT`] in [`RASTER_SECOND`],
/// two disjoint columns of the target:
///
/// * each column its own colour — every draw saw its own block, in both stages.
///   [`Exercise::Worked`].
/// * both columns the background — neither rectangle arrived, so the block was
///   accepted and never delivered. [`Exercise::SilentlyIgnored`], which is what
///   the seam's rule against a quiet no-op is for.
/// * the first column drawn and the second background — **the second draw saw
///   the first draw's block**, and this is the failure the two-draw shape exists
///   to catch.
/// * the first column background and the second drawn — the first draw saw the
///   *second's* block, which is what a write applied to the whole pass rather
///   than to the draws after it looks like.
/// * anything else — the panic prints both texels and every colour in play.
///
/// # A refusal can arrive at three different points
///
/// [`exercise_push_constants_on_compute`]'s note applies unchanged, with one
/// addition: this layout's range names `ShaderStages::VERTEX | FRAGMENT` where
/// that one names `ShaderStages::COMPUTE`, so a backend that has push constants
/// for compute and not for the graphics stages refuses *here* and is reported
/// rather than hidden. That is the whole point of the second half.
fn exercise_push_constants_on_graphics(headless: &Headless) -> Exercise {
    use crcbl::shaders::push_constant_raster::{
        CONSTANTS_BYTES,
        Constants,
        VERTEX_COUNT,
    };

    let device = headless.device.as_ref();

    // The premise both verdicts rest on: each draw's sample column is inside its
    // own rectangle and outside the other's, so "which block did this draw see"
    // is answerable from one texel per draw.
    for (which, rect, own, other) in [
        (
            "first",
            PUSH_CONSTANT_FIRST_RECT,
            PUSH_CONSTANT_FIRST_COLUMN,
            PUSH_CONSTANT_SECOND_COLUMN,
        ),
        (
            "second",
            PUSH_CONSTANT_SECOND_RECT,
            PUSH_CONSTANT_SECOND_COLUMN,
            PUSH_CONSTANT_FIRST_COLUMN,
        ),
    ] {
        assert!(
            push_constant_column_is_covered(rect, own),
            "the {which} draw's rectangle {rect:?} does not cover column {own}, which is where \
             this exercise reads its verdict"
        );
        assert!(
            !push_constant_column_is_covered(rect, other),
            "the {which} draw's rectangle {rect:?} covers column {other}, which is the other \
             draw's verdict — the two draws would no longer be separable"
        );
    }

    // Both graphics stages, because the shader reads the block from both — and
    // because a mask naming one is a mask a backend can get right by accident.
    let stages = crcbl::hal::ShaderStages::VERTEX | crcbl::hal::ShaderStages::FRAGMENT;

    // The fixture whole, for its colour target and its prime/clear/readback: the
    // geometry it stages and the layout it builds belong to `triangle.slang` and
    // go unused here, which costs two buffers and buys the same pass every other
    // raster exercise is read out of.
    let raster = Raster::open(headless);
    // No bind group: the shader pulls no vertices and reads nothing but the
    // block, which is what makes the picture evidence about the block.
    let outcome = match device.create_pipeline_layout(&crcbl::hal::PipelineLayoutDesc {
        label: Some("push constant raster"),
        bind_group_layouts: &[],
        push_constants: Some(crcbl::hal::PushConstantRange {
            stages,
            offset: 0,
            size: CONSTANTS_BYTES,
        }),
    }) {
        Err(error) => Exercise::Refused(error),
        Ok(pipeline_layout) => {
            let module = device
                .create_shader_module(&crcbl::hal::ShaderModuleDesc {
                    label: Some("push_constant_raster.slang"),
                    spirv: crcbl::shaders::PUSH_CONSTANT_RASTER.spirv(),
                    // `None`, and that is the artifact rather than an omission:
                    // the source declares no `wgsl` target because WGSL has no
                    // push constants.
                    wgsl: crcbl::shaders::PUSH_CONSTANT_RASTER.wgsl(),
                    msl: crcbl::shaders::PUSH_CONSTANT_RASTER.msl(),
                    dxil: &crcbl::shaders::PUSH_CONSTANT_RASTER.dxil_containers(),
                })
                .expect(
                    "this backend accepted a push-constant range over the graphics stages and then \
                     refused the committed push_constant_raster artifact — that is a fixture \
                     problem rather than a capability answer",
                );
            let outcome = match raster_pipeline(
                device,
                "push constant raster",
                pipeline_layout,
                module,
                &crcbl::shaders::PUSH_CONSTANT_RASTER,
                PrimitiveState::default(),
                None,
            ) {
                Err(error) => Exercise::Refused(error),
                Ok(pipeline) => {
                    let block = |color, rect| Constants { color, rect }.to_bytes();
                    let first = block(RASTER_FIRST, PUSH_CONSTANT_FIRST_RECT);
                    let second = block(RASTER_SECOND, PUSH_CONSTANT_SECOND_RECT);
                    let read =
                        raster.render_target(headless, "push constant raster", None, |encoder| {
                            encoder.bind_graphics_pipeline(pipeline);
                            encoder.push_constants(stages, 0, &first, pipeline_layout);
                            encoder.draw(0..VERTEX_COUNT, 0..1);
                            encoder.push_constants(stages, 0, &second, pipeline_layout);
                            encoder.draw(0..VERTEX_COUNT, 0..1);
                        });
                    device.destroy_graphics_pipeline(pipeline);
                    match read {
                        Err(error) => Exercise::Refused(error),
                        Ok(read) => push_constant_bands(&BandRead::from_bytes(&read)),
                    }
                }
            };
            device.destroy_shader_module(module);
            device.destroy_pipeline_layout(pipeline_layout);
            outcome
        }
    };

    raster.destroy(device);
    outcome
}

/// Which of [`exercise_push_constants_on_graphics`]' readings `read` is.
///
/// Split out so the arms and their messages sit together rather than four
/// levels inside the resource handling above.
fn push_constant_bands(read: &BandRead) -> Exercise {
    let background = raster_levels(RASTER_BACKGROUND);
    let first_drew = raster_texel_is(&read.first, raster_levels(RASTER_FIRST));
    let second_drew = raster_texel_is(&read.second, raster_levels(RASTER_SECOND));
    let first_clear = raster_texel_is(&read.first, background);
    let second_clear = raster_texel_is(&read.second, background);

    if first_drew && second_drew {
        Exercise::Worked
    } else if first_clear && second_clear {
        // The pass ran — `Raster::render_target` has already refused a target
        // that still holds the prime — and neither rectangle reached the vertex
        // stage, so both quads collapsed to no area. This is what a
        // `push_constants` call that was accepted and dropped looks like on a
        // graphics pipeline.
        eprintln!(
            "crcbl hal seam e2e: the pass cleared and neither draw covered anything, so no \
             rectangle reached the vertex stage and the push-constant block was never delivered"
        );
        Exercise::SilentlyIgnored
    } else if first_drew && second_clear {
        panic!(
            "the second draw drew the FIRST draw's rectangle: {}. Both draws saw the block pushed \
             before the first of them, so the second push_constants either never reached the \
             pipeline or was written into a buffer the first draw had already been given a pointer \
             to. That is the failure two draws exist to catch — one draw cannot tell a block that \
             was copied for it from one that is shared with the draw beside it.",
            read.diagnosis()
        )
    } else if first_clear && second_drew {
        panic!(
            "the first draw drew nothing and the second drew its own rectangle: {}. Both draws saw \
             the block pushed before the SECOND of them, so the write reached the whole pass \
             instead of only the draws recorded after it — a block applied eagerly at submission \
             rather than in the order the encoder recorded.",
            read.diagnosis()
        )
    } else {
        panic!(
            "the pass left colours this exercise never pushed: {}. The vertex stage takes its \
             rectangle and the fragment stage its colour from the same block and the pipeline \
             reads nothing else, so a band drawn in a colour that is neither of the two pushed is \
             a block that arrived corrupted or at the wrong offset — black bands are the shape a \
             block delivered to the vertex stage alone takes.",
            read.diagnosis()
        )
    }
}
