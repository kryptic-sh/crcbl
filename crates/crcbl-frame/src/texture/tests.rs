use super::*;
use crcbl_hal::null::{Command, Event, NullInstance, Recorder};
use crcbl_hal::{
    BufferImageCopy, CommandEncoderDesc, DeviceDesc, Features, Instance, QueueKind, ResourceState,
    SubmitInfo,
};

/// Tier B, because its `optimal_buffer_copy_offset_alignment` is 256 —
/// WebGPU's — and Tier A's is 4, which an `Rgba8Unorm` row satisfies for
/// free. Padding is only exercised on the tier that asks for it.
fn open_tier_b(recorder: &Recorder) -> (Box<dyn Device>, QueueHandle) {
    let instance = NullInstance::portable().with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    let device = instance
        .create_device(&DeviceDesc {
            label: None,
            adapter: adapter.id,
            required_features: Features::COMPUTE,
            optional_features: Features::empty(),
            compatible_surface: None,
        })
        .expect("the tier B null adapter opens");
    let queue = device.queue(QueueKind::Graphics).expect("always present");
    (device, queue)
}

fn open_tier_a(recorder: &Recorder) -> (Box<dyn Device>, QueueHandle) {
    let instance = NullInstance::gpu_driven().with_recorder(recorder.clone());
    let adapter = instance.adapters().remove(0);
    let device = instance
        .create_device(&DeviceDesc {
            label: None,
            adapter: adapter.id,
            required_features: Features::GPU_DRIVEN,
            optional_features: Features::empty(),
            compatible_surface: None,
        })
        .expect("the null backend always opens");
    let queue = device.queue(QueueKind::Graphics).expect("always present");
    (device, queue)
}

fn the_copies(recorder: &Recorder) -> Vec<BufferImageCopy> {
    recorder
        .commands()
        .into_iter()
        .filter_map(|command| match command {
            Command::CopyBufferToImage(copy) => Some(copy),
            _ => None,
        })
        .collect()
}

fn the_copy(recorder: &Recorder) -> BufferImageCopy {
    let copies = the_copies(recorder);
    assert_eq!(
        copies.len(),
        1,
        "a single-layer upload records exactly one buffer-to-image copy"
    );
    copies[0]
}

fn bytes_written(recorder: &Recorder) -> usize {
    recorder
        .events()
        .into_iter()
        .find_map(|event| match event {
            Event::BufferWritten { len, .. } => Some(len),
            _ => None,
        })
        .expect("an upload writes its staging buffer once")
}

/// A 100-texel RGBA row: 400 bytes, which Tier B's 256-byte alignment pads
/// to 512. Every number here is different from the one the old
/// texels-as-bytes arithmetic would produce — that pitched 100 up to 256 —
/// so this is what fails if a pitch is ever computed from `width` rather
/// than `width * texel_size` again.
const WIDTH: u32 = 100;
const HEIGHT: u32 = 3;
const ROW_BYTES: usize = 400;
const PITCH: usize = 512;

fn ramp(len: usize) -> Vec<u8> {
    // Coprime with 256, so no two bytes 256 apart are equal and a row
    // written at the wrong offset cannot compare equal by accident.
    (0..len).map(|index| (index % 251) as u8).collect()
}

/// The row pitch is in **bytes**, and each source row lands at its padded
/// byte offset with zeroes after it.
#[test]
fn each_source_row_lands_at_its_padded_byte_offset() {
    let texel = Format::Rgba8Unorm
        .texel_size(ImageAspect::COLOR)
        .expect("rgba8 is a colour format");
    assert_eq!(texel, 4);

    let row_bytes = u64::from(WIDTH) * u64::from(texel);
    assert_eq!(row_bytes as usize, ROW_BYTES);
    let pitch = padded_row_pitch(row_bytes, texel, 256);
    assert_eq!(
        pitch as usize, PITCH,
        "400 bytes padded up to the 256-byte alignment is 512, not 256"
    );

    let pixels = ramp(ROW_BYTES * HEIGHT as usize);
    let padded = stage_rows(row_bytes, HEIGHT, pitch, &pixels).expect("fits");
    assert_eq!(padded.len(), PITCH * HEIGHT as usize);
    for row in 0..HEIGHT as usize {
        let start = row * PITCH;
        assert_eq!(
            &padded[start..start + ROW_BYTES],
            &pixels[row * ROW_BYTES..(row + 1) * ROW_BYTES],
            "row {row} must sit at byte {start}"
        );
        assert!(
            padded[start + ROW_BYTES..start + PITCH]
                .iter()
                .all(|&byte| byte == 0),
            "row {row}'s padding must be zero, not the next row"
        );
    }
}

/// And the copy is told that pitch in *texels*, which is the unit
/// [`BufferImageCopy::buffer_row_length`] documents.
#[test]
fn an_rgba_upload_records_its_pitch_in_texels() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_b(&recorder);
    assert_eq!(
        device.caps().limits.optimal_buffer_copy_offset_alignment,
        256,
        "the padding this test exercises only exists on the tier that asks for it"
    );
    let pixels = ramp(ROW_BYTES * HEIGHT as usize);

    let texture = upload_texture(
        device.as_ref(),
        queue,
        "sprite atlas",
        Format::Rgba8Unorm,
        WIDTH,
        HEIGHT,
        &pixels,
    )
    .expect("the null backend accepts this");

    assert_eq!(
        bytes_written(&recorder),
        PITCH * HEIGHT as usize,
        "the staging write is the padded image, not the packed one"
    );
    let copy = the_copy(&recorder);
    assert_eq!(
        copy.buffer_row_length, 128,
        "512 bytes of pitch is 128 rgba texels, not 512"
    );
    assert_eq!(copy.buffer_image_height, HEIGHT);
    assert_eq!(copy.image_extent, Extent3d::d2(WIDTH, HEIGHT));
    assert_eq!(copy.image_offset, Offset3d { x: 0, y: 0, z: 0 });

    texture.destroy(device.as_ref());
    recorder.assert_valid();
}

/// A device whose alignment an `Rgba8Unorm` row already satisfies pads
/// nothing, and the copy's pitch is then simply the width.
#[test]
fn an_aligned_row_is_not_padded() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    assert_eq!(device.caps().limits.optimal_buffer_copy_offset_alignment, 4);
    let pixels = vec![0u8; 5 * 3 * 4];
    let texture = upload_texture(
        device.as_ref(),
        queue,
        "tight",
        Format::Rgba8Unorm,
        5,
        3,
        &pixels,
    )
    .expect("accepted");
    assert_eq!(bytes_written(&recorder), 5 * 3 * 4);
    assert_eq!(the_copy(&recorder).buffer_row_length, 5);
    texture.destroy(device.as_ref());
    recorder.assert_valid();
}

/// The pitch satisfies the alignment *and* stays a whole number of texels,
/// including when the two do not divide each other — a byte pitch the copy
/// cannot express in texels is not a pitch.
#[test]
fn a_row_pitch_is_aligned_and_a_whole_number_of_texels() {
    // The ordinary cases: alignment already a multiple of the texel.
    assert_eq!(padded_row_pitch(20, 4, 256), 256);
    assert_eq!(padded_row_pitch(20, 4, 4), 20);
    assert_eq!(padded_row_pitch(5, 1, 4), 8);
    assert_eq!(padded_row_pitch(1024, 4, 256), 1024);
    // The awkward one: 6-byte alignment, 4-byte texel. 4 is not enough (it
    // is not a multiple of 6) and 6 is not enough (it is not a whole texel);
    // 12 is the first that is both.
    let pitch = padded_row_pitch(4, 4, 6);
    assert_eq!(pitch, 12);
    assert_eq!(pitch % 6, 0, "must satisfy the alignment");
    assert_eq!(pitch % 4, 0, "must be a whole number of texels");
}

/// **A page is one image whose layers each get their own copy**, and each
/// copy reads the layer's own slice of the staging buffer.
///
/// The offsets are what this is for. Every layer's rows are padded, so a
/// second layer read at `width * height * texel` — the *unpadded* size —
/// would take the tail of the first layer plus part of the second and put
/// a plausible smear in the page. Tier B is used because its 256-byte
/// alignment is what makes the padded and unpadded strides differ.
#[test]
fn a_page_copies_each_layer_from_its_own_padded_offset() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_b(&recorder);
    let layers: Vec<Vec<u8>> = (0..3).map(|_| ramp(ROW_BYTES * HEIGHT as usize)).collect();
    let refs: Vec<&[u8]> = layers.iter().map(Vec::as_slice).collect();

    let page = upload_texture_layers(
        device.as_ref(),
        queue,
        "material page",
        Format::Rgba8Unorm,
        WIDTH,
        HEIGHT,
        &refs,
    )
    .expect("the null backend accepts this");

    let layer_bytes = PITCH * HEIGHT as usize;
    assert_eq!(
        bytes_written(&recorder),
        layer_bytes * layers.len(),
        "the staging write is every layer, padded"
    );
    let copies = the_copies(&recorder);
    assert_eq!(
        copies.len(),
        layers.len(),
        "one copy per layer, because a region's extent is 2D on every backend"
    );
    for (layer, copy) in copies.iter().enumerate() {
        assert_eq!(
            copy.buffer_offset,
            (layer * layer_bytes) as u64,
            "layer {layer} must read from its own slice of the staging buffer"
        );
        assert_eq!(
            copy.image_subresource.base_layer, layer as u32,
            "layer {layer} must be written to layer {layer} of the image"
        );
        assert_eq!(copy.image_subresource.layer_count, 1);
        assert_eq!(copy.buffer_row_length, 128);
        assert_eq!(
            copy.image_extent,
            Extent3d::d2(WIDTH, HEIGHT),
            "a copy region's extent stays 2D"
        );
    }

    page.destroy(device.as_ref());
    recorder.assert_valid();
}

/// A page with no layers is refused here, by name.
///
/// Without the guard it reaches the device as an image whose
/// `depth_or_layers` is zero, whose complaint is about an *extent* — a
/// different object and a message that does not say what the caller did.
#[test]
fn a_page_with_no_layers_is_rejected() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let error = upload_texture_layers(
        device.as_ref(),
        queue,
        "empty page",
        Format::Rgba8Unorm,
        4,
        4,
        &[],
    )
    .expect_err("a page needs a layer");
    assert!(
        error.to_string().contains("at least one layer"),
        "got: {error}"
    );
    assert_eq!(recorder.total_live_objects(), 0);
}

/// A short or long slice is an error naming both numbers, not a
/// `copy_from_slice` panic naming neither — and nothing is created before
/// it is noticed.
#[test]
fn a_wrong_sized_pixel_slice_is_rejected() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let before = recorder.total_live_objects();

    let short = vec![0u8; 5 * 3 * 4 - 1];
    let error = upload_texture(
        device.as_ref(),
        queue,
        "short",
        Format::Rgba8Unorm,
        5,
        3,
        &short,
    )
    .expect_err("a 59-byte slice is not a 5x3 rgba image");
    let message = error.to_string();
    assert!(
        message.contains("60") && message.contains("59"),
        "the error must name both sizes, got: {message}"
    );

    let long = vec![0u8; 5 * 3 * 4 + 1];
    upload_texture(
        device.as_ref(),
        queue,
        "long",
        Format::Rgba8Unorm,
        5,
        3,
        &long,
    )
    .expect_err("a 61-byte slice is not one either");

    assert_eq!(
        recorder.total_live_objects(),
        before,
        "a rejected upload creates nothing"
    );
}

/// A zero extent is refused here rather than reaching the device as a
/// zero-sized staging buffer, which is a different error about a different
/// object.
#[test]
fn a_zero_extent_is_rejected() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    for (width, height) in [(0u32, 4u32), (4, 0)] {
        let error = upload_texture(
            device.as_ref(),
            queue,
            "empty",
            Format::Rgba8Unorm,
            width,
            height,
            &[],
        )
        .expect_err("a zero extent is not a texture");
        // "texture extent", not merely "non-zero": without the guard above
        // this reaches the device as a zero-sized *buffer*, whose own error
        // also says "non-zero" and would have made this test pass while
        // naming the wrong object.
        assert!(
            error.to_string().contains("texture extent"),
            "got: {error}, which is not the extent complaint"
        );
    }
    assert_eq!(recorder.total_live_objects(), 0);
}

/// A combined depth/stencil format has two planes and no colour aspect, so
/// there is no single `texel_size` to pitch against. Refused by name rather
/// than silently pitched against `block_size`, which would be 8.
#[test]
fn a_depth_stencil_format_is_rejected() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let error = upload_texture(
        device.as_ref(),
        queue,
        "depth",
        Format::D32FloatS8Uint,
        4,
        4,
        &[0u8; 128],
    )
    .expect_err("a depth/stencil upload needs one copy per plane");
    assert!(error.to_string().contains("colour plane"), "got: {error}");
    assert_eq!(recorder.total_live_objects(), 0);
}

/// A compressed format's `block_size` covers a 4×4 block, not one texel, so
/// the per-texel sizing here would be wrong by a factor of four — and there
/// is no caller that needs one. Refused by name rather than silently
/// pitched against the block size, before any device call.
#[test]
fn a_compressed_format_is_rejected() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    // 8x8 BC1 is 2x2 blocks of 8 bytes: the *correct* compressed size, so a
    // regression that accepted compressed uploads would pass the size check
    // and fail only here.
    let error = upload_texture(
        device.as_ref(),
        queue,
        "compressed",
        Format::Bc1RgbaUnorm,
        8,
        8,
        &[0u8; 2 * 2 * 8],
    )
    .expect_err("a BC1 upload is sized per block, not per texel");
    assert!(
        error.to_string().contains("block-compressed"),
        "got: {error}"
    );
    assert_eq!(recorder.total_live_objects(), 0);
}

/// A failure after the staging buffer exists releases it. `create_image`
/// is what fails: Tier A's `max_image_2d` is 16384, and a 16385x1 R8 image
/// is one byte per texel, so the staging allocation this must clean up is
/// 16 KiB rather than something that would fail for its own reasons first.
#[test]
fn a_failed_upload_leaks_nothing() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let limit = device.caps().limits.max_image_2d;
    assert_eq!(limit, 16384);
    let before = recorder.total_live_objects();

    let width = limit + 1;
    let pixels = vec![0u8; width as usize];
    let error = upload_texture(
        device.as_ref(),
        queue,
        "too wide",
        Format::R8Unorm,
        width,
        1,
        &pixels,
    )
    .expect_err("the device refuses an image past max_image_2d");
    assert!(
        error.to_string().contains("max_image_2d"),
        "the failure must be the image, not something earlier: {error}"
    );

    assert_eq!(
        recorder.total_live_objects(),
        before,
        "the staging buffer created before the failure must be destroyed"
    );
    assert!(
        recorder
            .events()
            .iter()
            .any(|event| matches!(event, Event::BufferWritten { .. })),
        "the test is only meaningful if the staging buffer really was created \
         and written before the failure"
    );
}

/// **A chain is one copy per level of every layer**, each into its own mip
/// and each from its own padded offset — level-minor, so a layer's whole
/// chain sits together in the staging buffer.
///
/// Tier B again, for the padded-versus-unpadded reason above, and a width
/// that halves onto rows of three different pitches: 100 texels pad to 512
/// bytes, 50 to 256, 25 to 256. A level offset computed from level 0's
/// pitch would land the second level's rows inside the first's tail.
#[test]
fn a_chain_copies_each_level_into_its_own_mip_from_its_own_offset() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_b(&recorder);
    // Three of the seven levels a 100-wide image has: a partial chain is
    // legal, and each level is its own extent's worth of texels.
    let level_extents = [(WIDTH, HEIGHT), (50, 1), (25, 1)];
    let chains: Vec<Vec<Vec<u8>>> = (0..2)
        .map(|_| {
            level_extents
                .iter()
                .map(|&(width, height)| ramp((width * height * 4) as usize))
                .collect()
        })
        .collect();
    let levels: Vec<Vec<&[u8]>> = chains
        .iter()
        .map(|chain| chain.iter().map(Vec::as_slice).collect())
        .collect();
    let layers: Vec<&[&[u8]]> = levels.iter().map(Vec::as_slice).collect();

    let page = upload_texture_mip_layers(
        device.as_ref(),
        queue,
        "mipped page",
        Format::Rgba8Unorm,
        WIDTH,
        HEIGHT,
        &layers,
    )
    .expect("the null backend accepts a partial chain");

    let level_bytes = [PITCH * HEIGHT as usize, 256, 256];
    let layer_bytes: usize = level_bytes.iter().sum();
    assert_eq!(
        bytes_written(&recorder),
        layer_bytes * chains.len(),
        "the staging write is every level of every layer, each padded to its own pitch"
    );
    let copies = the_copies(&recorder);
    assert_eq!(copies.len(), chains.len() * level_extents.len());
    let mut expected_offset = 0u64;
    for (index, copy) in copies.iter().enumerate() {
        let layer = index / level_extents.len();
        let level = index % level_extents.len();
        let (width, height) = level_extents[level];
        assert_eq!(
            (
                copy.image_subresource.base_layer,
                copy.image_subresource.mip
            ),
            (layer as u32, level as u32),
            "copy {index} is layer {layer}'s level {level}"
        );
        assert_eq!(copy.image_subresource.layer_count, 1);
        assert_eq!(
            copy.buffer_offset, expected_offset,
            "layer {layer} level {level} reads from its own slice of the staging buffer"
        );
        assert_eq!(
            copy.image_extent,
            Extent3d::d2(width, height),
            "level {level} is copied at its own extent"
        );
        assert_eq!(copy.buffer_image_height, height);
        assert_eq!(
            copy.buffer_row_length as usize * 4,
            level_bytes[level] / height as usize,
            "level {level}'s pitch is its own row padded, in texels"
        );
        expected_offset += level_bytes[level] as u64;
    }

    page.destroy(device.as_ref());
    recorder.assert_valid();
}

/// The single-level form is the chain form with one level, so the image it
/// creates has one mip and the copies name it — a `mip_levels` that
/// followed the chain length would otherwise be off by one somewhere.
#[test]
fn a_single_level_page_is_a_chain_of_one() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let pixels = vec![0u8; 4 * 4 * 4];
    let page = upload_texture_layers(
        device.as_ref(),
        queue,
        "flat page",
        Format::Rgba8Unorm,
        4,
        4,
        &[&pixels],
    )
    .expect("accepted");
    let copy = the_copy(&recorder);
    assert_eq!(copy.image_subresource.mip, 0);
    page.destroy(device.as_ref());
    recorder.assert_valid();
}

/// A chain that is ragged, too long, empty, or has a level of the wrong
/// size is refused by name before anything is created.
#[test]
fn a_malformed_chain_is_rejected_naming_the_layer_and_the_level() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let before = recorder.total_live_objects();
    let level0 = vec![0u8; 4 * 4 * 4];
    let level1 = vec![0u8; 2 * 2 * 4];
    let level2 = vec![0u8; 4];
    let upload = |layers: &[&[&[u8]]]| {
        upload_texture_mip_layers(
            device.as_ref(),
            queue,
            "chain",
            Format::Rgba8Unorm,
            4,
            4,
            layers,
        )
        .expect_err("a malformed chain is not a page")
        .to_string()
    };

    let ragged = upload(&[&[&level0, &level1], &[&level0]]);
    assert!(
        ragged.contains("layer 1 carries 1 mip levels and layer 0 carries 2"),
        "got: {ragged}"
    );
    let long = upload(&[&[&level0, &level1, &level2, &level2]]);
    assert!(
        long.contains("4 mip levels") && long.contains("full chain is 3"),
        "got: {long}"
    );
    let empty = upload(&[&[]]);
    assert!(empty.contains("no mip levels"), "got: {empty}");
    let wrong = upload(&[&[&level0, &level0]]);
    assert!(
        wrong.contains("layer 0 level 1") && wrong.contains("is 2x2, 16 bytes"),
        "got: {wrong}"
    );

    assert_eq!(
        recorder.total_live_objects(),
        before,
        "a rejected chain creates nothing"
    );
}

/// **A cleared page is zeroed on the GPU and copied into every layer, and
/// only its patches cross from the host** — each into its own layer at its
/// own corner, after the zeroes it overwrites.
///
/// Tier B, so the page and the patch pitch to different strides: a 100-texel
/// RGBA row pads to 512 bytes, the 5-texel patch row to 256.
#[test]
fn a_cleared_page_zeroes_every_layer_and_stages_only_its_patches() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_b(&recorder);
    let before = recorder.total_live_objects();
    let pixels = ramp(5 * 2 * 4);

    let page = upload_cleared_texture(
        device.as_ref(),
        queue,
        &ClearedTextureDesc {
            label: "cleared page",
            format: Format::Rgba8Unorm,
            width: WIDTH,
            height: HEIGHT,
            layers: 3,
            view_type: ImageViewType::D2Array,
            patches: &[TexturePatch {
                layer: 2,
                x: 7,
                y: 1,
                width: 5,
                height: 2,
                pixels: &pixels,
            }],
        },
    )
    .expect("the null backend accepts this");

    let commands = recorder.commands();
    let clears: Vec<(crcbl_hal::BufferHandle, u64, u64)> = commands
        .iter()
        .filter_map(|command| match command {
            Command::ClearBuffer {
                buffer,
                offset,
                size,
            } => Some((*buffer, *offset, *size)),
            _ => None,
        })
        .collect();
    let [(zero, 0, size)] = clears[..] else {
        panic!("expected one clear from the start of one buffer, got {clears:?}");
    };
    assert_eq!(size as usize, PITCH * HEIGHT as usize, "one padded layer");
    let first_copy = commands
        .iter()
        .position(|command| matches!(command, Command::CopyBufferToImage(_)));
    let clear_at = commands
        .iter()
        .position(|command| matches!(command, Command::ClearBuffer { .. }));
    assert!(
        clear_at < first_copy,
        "the clear must be recorded before the copies that read it"
    );

    let copies = the_copies(&recorder);
    // **Every texel of every layer is written exactly once**: by a zero
    // copy, or by the patch — never both, which sync validation reports.
    let mut writes = vec![0u8; 3 * (WIDTH * HEIGHT) as usize];
    for copy in &copies {
        let Offset3d { x, y, .. } = copy.image_offset;
        let layer = copy.image_subresource.base_layer;
        for row in 0..copy.image_extent.height {
            for column in 0..copy.image_extent.width {
                let texel = (layer * WIDTH * HEIGHT
                    + (y as u32 + row) * WIDTH
                    + (x as u32 + column)) as usize;
                writes[texel] += 1;
            }
        }
        if copy.buffer == zero {
            assert_eq!(copy.buffer_offset, 0);
            assert_eq!(copy.buffer_row_length, 128);
        }
    }
    assert!(
        writes.iter().all(|&count| count == 1),
        "a texel was written {} times, or not at all: {copies:?}",
        writes
            .iter()
            .copied()
            .find(|&count| count != 1)
            .unwrap_or(1)
    );
    let zeroes: Vec<_> = copies.iter().filter(|copy| copy.buffer == zero).collect();
    assert_eq!(
        zeroes.len(),
        2 + 3,
        "one copy for each unpatched layer, and the patched layer as the row \
         above its patch and the two spans beside it: {copies:?}"
    );
    let [patch] = copies
        .iter()
        .filter(|copy| copy.buffer != zero)
        .collect::<Vec<_>>()[..]
    else {
        panic!("expected one staged patch copy: {copies:?}");
    };
    let patch = *patch;
    assert_ne!(patch.buffer, zero, "a patch is staged, not cleared");
    assert_eq!(patch.buffer_offset, 0);
    assert_eq!(
        patch.buffer_row_length, 64,
        "256 bytes of pitch is 64 texels"
    );
    assert_eq!(patch.image_subresource.base_layer, 2);
    assert_eq!(patch.image_extent, Extent3d::d2(5, 2));
    assert_eq!(patch.image_offset, Offset3d { x: 7, y: 1, z: 0 });

    let writes: Vec<(crcbl_hal::BufferHandle, usize)> = recorder
        .events()
        .into_iter()
        .filter_map(|event| match event {
            Event::BufferWritten { buffer, len, .. } => Some((buffer, len)),
            _ => None,
        })
        .collect();
    assert_eq!(
        writes,
        [(patch.buffer, 256 * 2)],
        "the host writes the padded patch and nothing of the page"
    );

    page.destroy(device.as_ref());
    assert_eq!(
        recorder.total_live_objects(),
        before,
        "both buffers are released once the copies are submitted"
    );
    recorder.assert_valid();
}

/// A page with nothing patched creates no staging buffer and writes nothing.
#[test]
fn a_cleared_page_with_no_patches_writes_nothing() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let page = upload_cleared_texture(
        device.as_ref(),
        queue,
        &ClearedTextureDesc {
            label: "empty page",
            format: Format::R8Unorm,
            width: 16,
            height: 16,
            layers: 2,
            view_type: ImageViewType::D2Array,
            patches: &[],
        },
    )
    .expect("accepted");
    assert!(
        !recorder
            .events()
            .iter()
            .any(|event| matches!(event, Event::BufferWritten { .. })),
        "an unpatched page is all zeroes, and zeroes are the GPU's to write"
    );
    assert_eq!(the_copies(&recorder).len(), 2, "one copy a layer");
    page.destroy(device.as_ref());
    recorder.assert_valid();
}

/// A patch off its layer, outside the extent, empty, or not its own size is
/// refused naming the patch — and so is a page with no layers — before
/// anything is created.
#[test]
fn a_malformed_cleared_page_is_rejected_naming_the_patch() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let before = recorder.total_live_objects();
    let four = [0u8; 4];
    let upload = |layers: u32, patch: TexturePatch<'_>| {
        upload_cleared_texture(
            device.as_ref(),
            queue,
            &ClearedTextureDesc {
                label: "atlas",
                format: Format::Rgba8Unorm,
                width: 8,
                height: 8,
                layers,
                view_type: ImageViewType::D2,
                patches: &[patch],
            },
        )
        .expect_err("a malformed page is not a texture")
        .to_string()
    };
    let texel = TexturePatch {
        layer: 0,
        x: 0,
        y: 0,
        width: 1,
        height: 1,
        pixels: &four,
    };

    let no_layers = upload(0, texel);
    assert!(no_layers.contains("at least one layer"), "got: {no_layers}");
    for (patch, why) in [
        (TexturePatch { layer: 1, ..texel }, "off the only layer"),
        (TexturePatch { x: 8, ..texel }, "right of the extent"),
        (
            TexturePatch {
                y: u32::MAX,
                ..texel
            },
            "overflowing the extent",
        ),
        (TexturePatch { width: 0, ..texel }, "empty"),
    ] {
        let message = upload(1, patch);
        assert!(
            message.contains("patch 0") && message.contains("inside a 8x8 image"),
            "a patch {why} got: {message}"
        );
    }
    let overlapping = upload_cleared_texture(
        device.as_ref(),
        queue,
        &ClearedTextureDesc {
            label: "atlas",
            format: Format::Rgba8Unorm,
            width: 8,
            height: 8,
            layers: 1,
            view_type: ImageViewType::D2,
            patches: &[texel, texel],
        },
    )
    .expect_err("two patches on one texel are refused")
    .to_string();
    assert!(
        overlapping.contains("patch 1 overlaps patch 0"),
        "got: {overlapping}"
    );
    let short = upload(1, TexturePatch { width: 2, ..texel });
    assert!(
        short.contains("patch 0") && short.contains("8 bytes, got 4"),
        "got: {short}"
    );

    assert_eq!(
        recorder.total_live_objects(),
        before,
        "a rejected page creates nothing"
    );
}

/// A failure after both buffers exist releases both: the image is what
/// fails, one texel past Tier A's `max_image_2d`.
#[test]
fn a_failed_cleared_page_leaks_nothing() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let limit = device.caps().limits.max_image_2d;
    let before = recorder.total_live_objects();
    let four = [0u8; 4];

    let error = upload_cleared_texture(
        device.as_ref(),
        queue,
        &ClearedTextureDesc {
            label: "too wide",
            format: Format::R8Unorm,
            width: limit + 1,
            height: 1,
            layers: 1,
            view_type: ImageViewType::D2,
            patches: &[TexturePatch {
                layer: 0,
                x: 0,
                y: 0,
                width: 4,
                height: 1,
                pixels: &four,
            }],
        },
    )
    .expect_err("the device refuses an image past max_image_2d");
    assert!(
        error.to_string().contains("max_image_2d"),
        "the failure must be the image, not something earlier: {error}"
    );
    assert!(
        recorder
            .events()
            .iter()
            .any(|event| matches!(event, Event::BufferWritten { .. })),
        "only meaningful if the staging buffer really was created and written"
    );
    assert_eq!(
        recorder.total_live_objects(),
        before,
        "the zeroed and the staging buffer must both be destroyed"
    );
}

/// A device-local buffer of `size` bytes a fill can copy into.
fn fill_target(device: &dyn Device, size: u64) -> crcbl_hal::BufferHandle {
    device
        .create_buffer(&BufferDesc {
            label: Some("fill target"),
            size,
            usage: BufferUsage::STORAGE | BufferUsage::TRANSFER_DST,
            memory: MemoryLocation::DeviceLocal,
        })
        .expect("the null backend allocates")
}

/// **A fill is a copy between two barriers on the buffer, and nothing
/// else**: in from `Undefined`, out to the state the caller named. Neither
/// the null backend nor the Vulkan validation layer tracks a buffer's state
/// across submissions, so a fill that left its buffer in `TransferDst`
/// draws correctly behind the batch's `wait_idle` and only this sees it.
#[test]
fn a_fill_copies_its_bytes_between_its_two_barriers() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let contents = ramp(12);
    let buffer = fill_target(device.as_ref(), contents.len() as u64);
    let before = recorder.total_live_objects();

    let mut batch = UploadBatch::new(device.as_ref(), queue, "fill");
    batch
        .fill("state", buffer, &contents, ResourceState::ShaderReadWrite)
        .expect("the null backend accepts this");
    // Read before the submit, which releases it: the bytes the copy will
    // read are the caller's, exactly.
    let [staging] = batch.buffers[..] else {
        panic!("one fill stages one buffer, got {:?}", batch.buffers);
    };
    assert_eq!(
        recorder.buffer_bytes(staging).as_deref(),
        Some(&contents[..])
    );
    batch.submit().expect("the null backend submits");

    let commands = recorder.commands();
    let [
        Command::Barrier {
            buffers: into,
            images: into_images,
            ..
        },
        Command::CopyBufferToBuffer(copy),
        Command::Barrier {
            buffers: out,
            images: out_images,
            ..
        },
    ] = &commands[..]
    else {
        panic!("expected a barrier, a copy and a barrier, got {commands:?}");
    };
    assert!(into_images.is_empty() && out_images.is_empty());
    assert_eq!(
        into[..],
        [crcbl_hal::BufferBarrier::new(
            buffer,
            ResourceState::Undefined,
            ResourceState::TransferDst
        )]
    );
    assert_eq!(
        out[..],
        [crcbl_hal::BufferBarrier::new(
            buffer,
            ResourceState::TransferDst,
            ResourceState::ShaderReadWrite
        )]
    );
    assert_eq!((copy.src, copy.src_offset), (staging, 0));
    assert_eq!((copy.dst, copy.dst_offset), (buffer, 0));
    assert_eq!(copy.size, contents.len() as u64);
    assert_eq!(
        recorder.buffer_bytes(copy.src).as_deref(),
        None,
        "the staging buffer is released once the batch has waited"
    );
    assert_eq!(
        recorder.total_live_objects(),
        before,
        "the staging buffer, the encoder and the command buffer are all released"
    );
    recorder.assert_valid();
    device.destroy_buffer(buffer);
}

/// **Several uploads, one submission and one wait** — the batch's point.
#[test]
fn a_batch_submits_every_upload_once() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let buffer = fill_target(device.as_ref(), 4);

    let mut batch = UploadBatch::new(device.as_ref(), queue, "several");
    let first = batch
        .texture(
            "one",
            Format::R8Unorm,
            (1, 1),
            &[&[&[1]]],
            ImageViewType::D2,
        )
        .expect("recorded");
    let second = batch
        .texture(
            "two",
            Format::R8Unorm,
            (1, 1),
            &[&[&[2]]],
            ImageViewType::D2,
        )
        .expect("recorded");
    batch
        .fill("state", buffer, &[0; 4], ResourceState::ShaderRead)
        .expect("recorded");
    batch.submit().expect("submitted");

    let events = recorder.events();
    let submits = events
        .iter()
        .filter(|event| matches!(event, Event::Submitted { .. }))
        .count();
    let waits = events
        .iter()
        .filter(|event| matches!(event, Event::WaitedIdle))
        .count();
    assert_eq!((submits, waits), (1, 1));
    recorder.assert_valid();
    first.destroy(device.as_ref());
    second.destroy(device.as_ref());
    device.destroy_buffer(buffer);
}

/// A one-texture batch on `device`, submitted with
/// [`UploadBatch::submit_deferred`], and its staging buffer.
fn deferred_one(
    recorder: &Recorder,
    device: &dyn Device,
    queue: QueueHandle,
) -> (UploadedTexture, PendingUpload, crcbl_hal::BufferHandle) {
    let mut batch = UploadBatch::new(device, queue, "deferred");
    let texture = batch
        .texture(
            "one",
            Format::R8Unorm,
            (1, 1),
            &[&[&[1]]],
            ImageViewType::D2,
        )
        .expect("recorded");
    let pending = batch.submit_deferred().expect("submitted");
    let staging = the_copies(recorder)
        .first()
        .expect("the texture's copy")
        .buffer;
    (texture, pending, staging)
}

/// **A deferred submit waits for nothing and frees nothing** until it is
/// polled past its semaphore's value — and then frees the staging, the
/// command buffer and the semaphore, once.
#[test]
fn a_deferred_submit_keeps_its_staging_until_polled() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let before = recorder.total_live_objects();
    let (texture, mut pending, staging) = deferred_one(&recorder, device.as_ref(), queue);

    let events = recorder.events();
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::WaitedIdle))
    );
    let signals: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Submitted { signals, .. } => Some(signals.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(signals.len(), 1, "one submission");
    assert_eq!(signals[0].len(), 1, "signalling one semaphore");
    assert_eq!(signals[0][0].value, PendingUpload::LANDED);
    assert!(
        recorder.buffer_size(staging).is_some(),
        "alive until polled"
    );
    assert!(!pending.is_retired());

    assert!(pending.poll(device.as_ref()).expect("polled"));
    assert_eq!(recorder.buffer_size(staging), None, "freed by the poll");
    assert!(pending.poll(device.as_ref()).expect("polled again"));
    texture.destroy(device.as_ref());
    assert_eq!(recorder.total_live_objects(), before);
    recorder.assert_valid();
}

/// [`PendingUpload::wait`] frees what [`PendingUpload::poll`] would.
#[test]
fn waiting_for_a_deferred_submit_frees_it() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let before = recorder.total_live_objects();
    let (texture, mut pending, staging) = deferred_one(&recorder, device.as_ref(), queue);
    pending.wait(device.as_ref()).expect("waited");
    assert!(pending.is_retired());
    assert_eq!(recorder.buffer_size(staging), None);
    pending
        .wait(device.as_ref())
        .expect("a second wait is a no-op");
    texture.destroy(device.as_ref());
    assert_eq!(recorder.total_live_objects(), before);
    recorder.assert_valid();
}

/// **Without timeline semaphores a deferred submit is the waiting one**,
/// chosen by the capability, not by an error.
#[test]
fn a_deferred_submit_without_a_timeline_waits() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_b(&recorder);
    assert!(!device.caps().supports(Features::TIMELINE_SEMAPHORE));
    let (texture, pending, staging) = deferred_one(&recorder, device.as_ref(), queue);
    let waits = recorder
        .events()
        .iter()
        .filter(|event| matches!(event, Event::WaitedIdle))
        .count();
    assert_eq!(waits, 1);
    assert!(pending.is_retired());
    assert_eq!(recorder.buffer_size(staging), None);
    texture.destroy(device.as_ref());
    recorder.assert_valid();
}

/// An abandoned batch refuses a deferred submit as it does a waiting one,
/// before creating a semaphore it would have to give back.
#[test]
fn an_abandoned_batch_refuses_a_deferred_submit() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let before = recorder.total_live_objects();
    let mut batch = UploadBatch::new(device.as_ref(), queue, "abandoned");
    let texture = batch
        .texture(
            "one",
            Format::R8Unorm,
            (1, 1),
            &[&[&[1]]],
            ImageViewType::D2,
        )
        .expect("recorded");
    texture.destroy(device.as_ref());
    batch.abandon();
    assert!(matches!(
        batch.submit_deferred(),
        Err(HalError::InvalidDescriptor(_))
    ));
    assert_eq!(recorder.total_live_objects(), before);
    assert!(
        !recorder
            .events()
            .iter()
            .any(|event| matches!(event, Event::Submitted { .. }))
    );
    recorder.assert_valid();
}

/// **A batch holds no encoder open while its caller records others.** A
/// build keeps one batch across steps that create, finish and submit
/// encoders of their own, and `crcbl-webgpu` records every command into
/// the encoder created last — so a batch that opened its encoder in `new`
/// had its copies land after that encoder was finished, and the browser
/// refused them. Every one of the batch's commands must be in one command
/// buffer, from an encoder created after the other was finished.
#[test]
fn a_batch_records_nothing_until_its_submit() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let buffer = fill_target(device.as_ref(), 4);

    let mut batch = UploadBatch::new(device.as_ref(), queue, "interleaved");
    let first = batch
        .texture(
            "before",
            Format::R8Unorm,
            (1, 1),
            &[&[&[1]]],
            ImageViewType::D2,
        )
        .expect("recorded");
    // Another build step's own encoder, start to finish, while the batch
    // is open.
    let mut other = device.create_command_encoder(&CommandEncoderDesc {
        label: Some("other step"),
        queue,
    });
    other.insert_debug_marker("other step");
    let other = other.finish().expect("finished");
    device
        .submit(queue, &SubmitInfo::new(&[other]))
        .expect("submitted");
    device.destroy_command_buffer(other);
    let second = batch
        .texture(
            "after",
            Format::R8Unorm,
            (1, 1),
            &[&[&[2]]],
            ImageViewType::D2,
        )
        .expect("recorded");
    batch
        .fill("state", buffer, &[0; 4], ResourceState::ShaderRead)
        .expect("recorded");
    batch.submit().expect("submitted");

    recorder.assert_valid();
    let events = recorder.events();
    let finished: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Finished {
                label,
                command_buffer,
            } => Some((label.clone(), *command_buffer)),
            _ => None,
        })
        .collect();
    let [(other_label, other_buffer), (batch_label, batch_buffer)] = &finished[..] else {
        panic!("expected the other step's buffer and then the batch's, got {finished:?}");
    };
    assert_eq!(other_label.as_deref(), Some("other step"));
    assert_eq!(batch_label.as_deref(), Some("interleaved upload"));
    let in_batch = |buffer| {
        events
            .iter()
            .filter(|event| {
                matches!(event, Event::Command { command_buffer, .. } if *command_buffer == buffer)
            })
            .count()
    };
    assert_eq!(in_batch(*other_buffer), 1, "the other step's marker alone");
    assert_eq!(
        in_batch(*batch_buffer),
        recorder.commands().len() - 1,
        "every batch command is in the batch's one command buffer"
    );
    assert_eq!(
        recorder
            .commands()
            .iter()
            .filter(|command| matches!(command, Command::CopyBufferToImage(_)))
            .count(),
        2
    );
    first.destroy(device.as_ref());
    second.destroy(device.as_ref());
    device.destroy_buffer(buffer);
}

/// **An abandoned batch refuses everything and submits nothing**, so a
/// caller that rolled back an image it had added cannot then submit a copy
/// into it.
#[test]
fn an_abandoned_batch_refuses_to_record_or_submit() {
    let recorder = Recorder::new();
    let (device, queue) = open_tier_a(&recorder);
    let before = recorder.total_live_objects();
    let buffer = fill_target(device.as_ref(), 4);

    let mut batch = UploadBatch::new(device.as_ref(), queue, "rolled back");
    let texture = batch
        .texture(
            "gone",
            Format::R8Unorm,
            (1, 1),
            &[&[&[1]]],
            ImageViewType::D2,
        )
        .expect("recorded");
    batch.abandon();
    texture.destroy(device.as_ref());

    let refused = batch
        .texture(
            "late",
            Format::R8Unorm,
            (1, 1),
            &[&[&[1]]],
            ImageViewType::D2,
        )
        .expect_err("an abandoned batch records nothing");
    assert!(refused.to_string().contains("abandoned"), "{refused}");
    batch
        .fill("late", buffer, &[0; 4], ResourceState::ShaderRead)
        .expect_err("nor a fill");
    let refused = batch.submit().expect_err("and submits nothing");
    assert!(
        refused.to_string().contains("rolled back upload"),
        "names the batch: {refused}"
    );
    assert!(
        !recorder
            .events()
            .iter()
            .any(|event| matches!(event, Event::Submitted { .. })),
        "nothing reached the queue"
    );
    device.destroy_buffer(buffer);
    assert_eq!(
        recorder.total_live_objects(),
        before,
        "the staging buffer goes with the batch"
    );
}
