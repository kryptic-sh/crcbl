//! Reference encoder for the reply stream: [`ByteWriter`] field writers and
//! [`ReplyWriter`].

use crcbl_hal::{
    AdapterInfo, DeviceCaps, Features, Limits, QuerySetHandle, ReadbackHandle, SurfaceCaps,
};

use super::{SurfaceCapsFailure, message_field};
use crate::bytes::ByteWriter;
use crate::tag;

// ── The reply stream's own field writers ──────────────────────────────────────
//
// [`ByteWriter`] and its primitives live in [`crate::bytes`], shared with the
// command direction; these are shaped by `crcbl-hal`'s capability types and
// belong to the reply stream alone — the same split [`crate::writer`] makes for
// the descriptors. Each is the exact counterpart of a `read_*` in `super::reader`.

impl ByteWriter {
    /// [`Limits`], field by field in declaration order.
    ///
    /// Every field, not a subset the engine happens to read today: the fields
    /// are read from all over — `crcbl-render` reads
    /// `optimal_buffer_copy_offset_alignment`, `max_image_2d` and
    /// `min_uniform_buffer_offset_alignment`, while
    /// `crcbl-hal`'s own descriptor validation reads `max_sample_count`,
    /// `max_compute_workgroup_size`, `max_bindless_descriptors`,
    /// `max_image_array_layers`, `max_color_attachments`, `max_bind_groups`,
    /// `max_push_constant_size`, `max_sampler_anisotropy` and
    /// `max_compute_invocations_per_workgroup` — and a field left off the wire
    /// is one the decoder would have to invent a ceiling for.
    fn put_limits(&mut self, limits: &Limits) {
        self.put_u32(limits.max_image_2d);
        self.put_u32(limits.max_image_3d);
        self.put_u32(limits.max_image_array_layers);
        self.put_u64(limits.max_storage_buffer_range);
        self.put_u64(limits.max_uniform_buffer_range);
        self.put_u32(limits.max_bind_groups);
        self.put_u32(limits.max_bindless_descriptors);
        self.put_u32(limits.max_push_constant_size);
        self.put_u32(limits.max_color_attachments);
        self.put_u32(limits.max_sample_count);
        self.put_u32(limits.max_draw_indirect_count);
        for axis in limits.max_compute_workgroup_size {
            self.put_u32(axis);
        }
        self.put_u32(limits.max_compute_invocations_per_workgroup);
        self.put_u32(limits.max_compute_workgroups_per_dimension);
        self.put_u64(limits.min_uniform_buffer_offset_alignment);
        self.put_u64(limits.min_storage_buffer_offset_alignment);
        self.put_u64(limits.optimal_buffer_copy_offset_alignment);
        self.put_f32(limits.max_sampler_anisotropy);
    }

    /// [`DeviceCaps`]: the feature bits, then the limits.
    ///
    /// [`Features`] goes over as `bits()` and comes back through `from_bits`,
    /// which is the house rule for bitflags and the reason they are exempt from
    /// the "tags are ours, not the compiler's" rule: each flag is an explicit
    /// `1 << n`, so the value is already chosen rather than positional.
    /// Truncating would silently drop a bit the other half meant.
    fn put_device_caps(&mut self, caps: &DeviceCaps) {
        self.put_features(caps.features);
        self.put_limits(&caps.limits);
    }

    /// [`AdapterInfo`] in declaration order, `backend` and `luid` omitted,
    /// then `caps` expanded — see the [module docs](super).
    fn put_adapter_info(&mut self, info: &AdapterInfo, caps: &DeviceCaps) {
        self.put_u32(info.id.0);
        self.put_bytes(info.name.as_bytes());
        self.put_u32(info.vendor_id);
        self.put_u32(info.device_id);
        self.put_u8(tag::device_type_code(info.device_type));
        self.put_bytes(info.driver.as_bytes());
        self.put_device_caps(caps);
    }

    /// A counted list of enum codes: the count, then one byte per element.
    ///
    /// One helper for the three lists [`SurfaceCaps`] carries rather than three
    /// loops, because they are the same knowledge and not merely the same shape
    /// — the count's cap, the element width and the ordering rule are one
    /// decision, and a fix to any of them has to land in all three.
    fn put_enum_list<T: Copy>(&mut self, items: &[T], code: fn(T) -> u8) {
        self.put_count(items.len());
        for item in items {
            self.put_u8(code(*item));
        }
    }

    /// [`SurfaceCaps`], field by field in declaration order.
    ///
    /// Every field crosses. **The three lists keep their order**, which is not
    /// decoration: [`formats`](SurfaceCaps::formats) is documented as best
    /// first and [`preferred_format`](SurfaceCaps::preferred_format) reads it
    /// that way, so a decoder that rebuilt the list in any other order would
    /// change which format a swapchain is created with.
    ///
    /// **[`current_extent`](SurfaceCaps::current_extent) gets a presence byte**,
    /// which is the house rule for every optional field that is not a handle.
    /// The zero-generation niche that spares `Option<Handle>` one does not apply
    /// here — a pair of `u32`s has no niche — and no sentinel could stand in for
    /// it either: `(0, 0)` is a size a window system can report for an
    /// unconfigured or minimised window, and `(0xFFFF_FFFF, 0xFFFF_FFFF)` is
    /// the Vulkan spelling of "no opinion" that
    /// [`SurfaceCaps::current_extent`]'s own docs say a backend must map to
    /// `None` rather than let escape into the seam. So absent is one byte with
    /// nothing behind it and present is one byte with eight, and the reader
    /// refuses any third value of that byte rather than reading it as truthy —
    /// which is what makes the two impossible to confuse in either direction.
    fn put_surface_caps(&mut self, caps: &SurfaceCaps) {
        self.put_enum_list(&caps.formats, tag::format_code);
        self.put_enum_list(&caps.present_modes, tag::present_mode_code);
        self.put_enum_list(&caps.composite_alpha, tag::composite_alpha_code);
        self.put_u32(caps.min_image_count);
        self.put_u32(caps.max_image_count);
        match caps.current_extent {
            None => self.put_u8(tag::ABSENT),
            Some((width, height)) => {
                self.put_u8(tag::PRESENT);
                self.put_u32(width);
                self.put_u32(height);
            }
        }
    }
}

// ── ReplyWriter ───────────────────────────────────────────────────────────────

/// Encodes replies into a buffer. **The reference encoder, not the production
/// one** — see the [module docs](super).
///
/// Every method takes the sequence number of the command it answers, because
/// nothing about a reply's position in the buffer says which command that is.
///
/// # Panics
///
/// Past [`tag::MAX_FIELD_BYTES`] or [`tag::MAX_ELEMENT_COUNT`], which are the
/// caps the reader enforces, so nothing this crate encodes is something it
/// would refuse to decode.
#[derive(Debug)]
pub struct ReplyWriter {
    bytes: ByteWriter,
}

impl Default for ReplyWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplyWriter {
    /// A fresh writer holding nothing but a header.
    #[must_use]
    pub fn new() -> Self {
        let mut writer = Self {
            bytes: ByteWriter::with_capacity(tag::REPLY_HEADER_BYTES),
        };
        writer
            .bytes
            .put_format_header(tag::REPLY_MAGIC, tag::REPLY_VERSION);
        writer
    }

    /// The encoded replies, header included.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.bytes.bytes()
    }

    /// Drops the encoded replies, keeping the allocation.
    pub fn clear(&mut self) {
        self.bytes.clear();
        self.bytes
            .put_format_header(tag::REPLY_MAGIC, tag::REPLY_VERSION);
    }

    /// [`Reply::Adapter`](super::Reply::Adapter).
    ///
    /// **[`info.backend`](crcbl_hal::AdapterInfo::backend) is not written**, and
    /// the argument is taken whole rather than field by field because eight
    /// positional parameters is how a caller swaps two of them. A reply decoded
    /// from these bytes always names
    /// [`BackendKind::WebGpu`](crcbl_hal::BackendKind::WebGpu), whatever was
    /// passed here — see the [module docs](super) for why that field belongs to
    /// the decoder.
    pub fn adapter(&mut self, sequence: u64, info: &AdapterInfo, caps: &DeviceCaps) {
        self.open(tag::ADAPTER_REPLY_TAG, sequence);
        self.bytes.put_adapter_info(info, caps);
    }

    /// [`Reply::NoAdapter`](super::Reply::NoAdapter).
    pub fn no_adapter(&mut self, sequence: u64, reason: &str) {
        self.open(tag::NO_ADAPTER_REPLY_TAG, sequence);
        self.bytes.put_bytes(reason.as_bytes());
    }

    /// [`Reply::Device`](super::Reply::Device).
    ///
    /// `caps` are the *device's*, which are not the adapter's — see
    /// [`Reply::Device`](super::Reply::Device).
    pub fn device(&mut self, sequence: u64, caps: &DeviceCaps) {
        self.open(tag::DEVICE_REPLY_TAG, sequence);
        self.bytes.put_device_caps(caps);
    }

    /// [`Reply::DeviceFailed`](super::Reply::DeviceFailed).
    pub fn device_failed(&mut self, sequence: u64, reason: &str, unsupported: Features) {
        self.open(tag::DEVICE_FAILED_REPLY_TAG, sequence);
        self.bytes.put_bytes(reason.as_bytes());
        self.bytes.put_u64(unsupported.bits());
    }

    /// [`Reply::SurfaceCaps`](super::Reply::SurfaceCaps).
    ///
    /// Taken whole rather than field by field, for
    /// [`adapter`](Self::adapter)'s reason: six positional parameters, three of
    /// them lists, is how a caller swaps two of them.
    pub fn surface_caps(&mut self, sequence: u64, caps: &SurfaceCaps) {
        self.open(tag::SURFACE_CAPS_REPLY_TAG, sequence);
        self.bytes.put_surface_caps(caps);
    }

    /// [`Reply::SurfaceCapsFailed`](super::Reply::SurfaceCapsFailed).
    ///
    /// The reason first and the cause after it, which is
    /// [`device_failed`](Self::device_failed)'s order rather than a fresh
    /// decision: the two replies are the same shape and a reader who has seen
    /// one should not have to check the other.
    pub fn surface_caps_failed(&mut self, sequence: u64, reason: &str, cause: SurfaceCapsFailure) {
        self.open(tag::SURFACE_CAPS_FAILED_REPLY_TAG, sequence);
        self.bytes.put_bytes(reason.as_bytes());
        self.bytes.put_u8(tag::surface_caps_failure_code(cause));
    }

    /// [`Reply::DeviceErrors`](super::Reply::DeviceErrors), returning how many messages it carried.
    ///
    /// **Cannot panic on an over-large argument**, which it shares only with
    /// [`readback_failed`](Self::readback_failed) — the type's own `# Panics`
    /// note is about a caller that hands the writer something the reader would
    /// refuse, and neither half of this reply's payload is such a thing. A
    /// message past
    /// [`tag::MAX_DEVICE_ERROR_BYTES`] is truncated (see [`TRUNCATION_MARKER`](super::TRUNCATION_MARKER)),
    /// and past [`tag::MAX_DEVICE_ERRORS`] messages only the first
    /// `MAX_DEVICE_ERRORS` are written. Both are the point of the reply rather
    /// than caller mistakes: the argument is a queue a *failing device* filled,
    /// so its size is not something the caller chose, and an error report is the
    /// last thing that should take a process down — on wasm a panic is
    /// `unreachable`, which would turn the one channel that says why a page is
    /// blank into the reason it stopped.
    ///
    /// **The return value is what keeps the cap from being a drop.** A caller
    /// with more than fits keeps the rest and offers them to the next
    /// [`Command::TakeError`](crate::Command::TakeError); `web/engine/gpu-replay.js`
    /// is the caller that matters and does exactly that.
    pub fn device_errors(&mut self, sequence: u64, messages: &[String]) -> usize {
        let written = messages.len().min(tag::MAX_DEVICE_ERRORS);
        self.open(tag::DEVICE_ERRORS_REPLY_TAG, sequence);
        self.bytes.put_count(written);
        for message in &messages[..written] {
            self.bytes.put_bytes(message_field(message).as_bytes());
        }
        written
    }

    /// [`Reply::ReadbackPending`](super::Reply::ReadbackPending).
    pub fn readback_pending(&mut self, sequence: u64, readback: ReadbackHandle) {
        self.open(tag::READBACK_PENDING_REPLY_TAG, sequence);
        self.bytes.put_handle(readback);
    }

    /// [`Reply::ReadbackReady`](super::Reply::ReadbackReady).
    pub fn readback_ready(&mut self, sequence: u64, readback: ReadbackHandle, data: &[u8]) {
        self.open(tag::READBACK_READY_REPLY_TAG, sequence);
        self.bytes.put_handle(readback);
        self.bytes.put_bytes(data);
    }

    /// [`Reply::ReadbackFailed`](super::Reply::ReadbackFailed).
    ///
    /// **Cannot panic on an over-long reason**, which is
    /// [`device_errors`](Self::device_errors)'s exemption from the type's
    /// `# Panics` note and for the same argument: the text is a browser's, so
    /// its length is nobody's choice here, and the reply that says why a
    /// readback will never complete is the last thing that may take the module
    /// down — on wasm a panic is `unreachable`, which would turn the fix for a
    /// hang into a crash. A reason past [`tag::MAX_DEVICE_ERROR_BYTES`] is cut
    /// with [`TRUNCATION_MARKER`](super::TRUNCATION_MARKER) in place of the tail.
    pub fn readback_failed(&mut self, sequence: u64, readback: ReadbackHandle, reason: &str) {
        self.open(tag::READBACK_FAILED_REPLY_TAG, sequence);
        self.bytes.put_handle(readback);
        self.bytes.put_bytes(message_field(reason).as_bytes());
    }

    /// [`Reply::QueryResults`](super::Reply::QueryResults).
    pub fn query_results(
        &mut self,
        sequence: u64,
        set: QuerySetHandle,
        first_query: u32,
        values: &[u64],
    ) {
        self.open(tag::QUERY_RESULTS_REPLY_TAG, sequence);
        self.bytes.put_handle(set);
        self.bytes.put_u32(first_query);
        self.bytes.put_count(values.len());
        for value in values {
            self.bytes.put_u64(*value);
        }
    }

    /// Opens a reply: its tag, then the sequence it answers.
    fn open(&mut self, tag: u8, sequence: u64) {
        self.bytes.put_u8(tag);
        self.bytes.put_u64(sequence);
    }
}
