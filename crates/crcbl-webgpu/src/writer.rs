//! The encoder: HAL calls in, one wasm-owned byte buffer out.

mod fields;
mod passes;
mod resources;
mod session;
mod transfer;

use crate::bytes::ByteWriter;
use crate::tag;

/// Appends commands into the byte buffer wasm owns and JS reads in place.
///
/// One writer per frame's worth of recording: encode during the frame, hand
/// [`bytes`](Self::bytes) to JS at the `requestAnimationFrame` boundary, then
/// [`clear`](Self::clear) for the next frame.
///
/// # Sequence numbers
///
/// Every command has a monotonically increasing sequence number, which is what
/// carries error attribution across the boundary: a WebGPU validation error
/// names the replayer, so without it the Rust that encoded the command cannot be
/// found again. Each encode method returns the number it assigned, for the side
/// map from sequence to opcode and label that renders the pair
/// [`Device::take_error`](crcbl_hal::Device::take_error) hands back.
///
/// **The number is not written per command.** Commands are decoded in order from
/// a buffer that starts at a known point, so the *n*th command's sequence is
/// [`base_sequence`](Self::base_sequence)` + n` — exact, and the only figure on
/// the wire is the base, in the header. A per-command field would cost four
/// bytes times every command in every frame to restate something already
/// implied, and would introduce a second source of truth that can disagree with
/// the first. The counter is 64-bit for the same reason a wire field could not
/// be: at a few thousand commands a frame, 32 bits wraps within hours of play.
///
/// # Panics
///
/// Every method here panics on a field longer than [`tag::MAX_FIELD_BYTES`] or
/// an array longer than [`tag::MAX_ELEMENT_COUNT`]. Those are the caps the
/// reader enforces, so encoding past one would produce a buffer this crate
/// refuses to decode, and a silent truncation would bury the bug rather than
/// report it.
///
/// **This is the layer that asserts, not the layer a caller's data reaches.** On
/// wasm a `panic!` is `unreachable`: the module dies mid-frame and the page is
/// left with a trap where a diagnosis should be. So the HAL seam measures every
/// caller-supplied field whose length is *data* before a byte of the command is
/// written — the `hal::bounds` module — and answers a
/// [`HalError`](crcbl_hal::HalError) the caller can report. The one upload with
/// no bound at all is [`write_buffer`](Self::write_buffer)'s, which splits
/// itself across as many commands as the field cap needs rather than refusing.
/// What is left asserting here is the fields whose length the program that
/// wrote them fixes: a debug label, an entry point name, an attachment list the
/// device's own limits bound.
#[derive(Debug)]
pub struct StreamWriter {
    pub(super) bytes: ByteWriter,
    /// Sequence of the first command in `buf`. Written into the header, so the
    /// reader can name every command without a per-command field.
    base_sequence: u64,
    /// Sequence the next command will be assigned.
    next_sequence: u64,
}

impl Default for StreamWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamWriter {
    /// A fresh writer holding nothing but a header.
    #[must_use]
    pub fn new() -> Self {
        let mut writer = Self {
            bytes: ByteWriter::with_capacity(tag::HEADER_BYTES),
            base_sequence: 0,
            next_sequence: 0,
        };
        writer.write_header();
        writer
    }

    /// The encoded stream, header included.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.bytes.bytes()
    }

    /// The sequence number of the first command in the current buffer.
    ///
    /// The reader recovers it from the header; a caller needs it to turn the
    /// replayer's "the command at position *n* failed" back into the sequence
    /// its side map is keyed on.
    #[must_use]
    pub const fn base_sequence(&self) -> u64 {
        self.base_sequence
    }

    /// Drops the encoded commands, keeping the sequence counter where it is.
    ///
    /// Sequence numbers are monotonic across frames, not within one: an error
    /// raised by a replayed command surfaces through `take_error` a frame or
    /// more after the frame that encoded it, so a counter that restarted every
    /// frame would name several different commands with the same number.
    pub fn clear(&mut self) {
        self.bytes.clear();
        self.base_sequence = self.next_sequence;
        self.write_header();
    }

    // ── Header and tags ──────────────────────────────────────────────────────

    fn write_header(&mut self) {
        self.bytes
            .put_format_header(tag::STREAM_MAGIC, tag::STREAM_VERSION);
        self.bytes.put_u64(self.base_sequence);
    }

    /// Opens a command and assigns it its sequence number.
    ///
    /// **The number does not go on the wire** — see the type docs. It is
    /// assigned here so that the one place a command begins is the one place a
    /// sequence is spent, whatever the body turns out to be.
    pub(super) fn push_tag(&mut self, opcode: u8) -> u64 {
        self.bytes.put_u8(opcode);
        let sequence = self.next_sequence;
        self.next_sequence += 1;
        sequence
    }
}
