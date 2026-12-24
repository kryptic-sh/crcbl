//! The reply stream: the answers JS hands back, JS → wasm.
//!
//! Some HAL calls need an answer the caller cannot be handed synchronously —
//! adapter enumeration, the device-request poll,
//! [`poll_readback`](crcbl_hal::Device::poll_readback),
//! [`query_results`](crcbl_hal::Device::query_results). The command stream
//! cannot carry one: it is written during a frame and replayed when the frame
//! ends, and by then the call has long since returned.
//!
//! **The transport is what defers them, not always the browser.**
//! [`Instance::surface_caps`](crcbl_hal::Instance::surface_caps) is the reply
//! this distinction arrived with: WebGPU has no asynchronous capability query
//! and the replayer answers it inside the call it was replayed by — and it is
//! still a reply, because the frame boundary sits between the two halves of
//! every call on this seam whatever the browser can do.
//!
//! **This is the channel that carries the answer back**, and it is the same
//! format read the other way:
//! a magic and version header, a tag byte per reply, `u32` length prefixes, the
//! same caps, and the same bounds-checked reader, shared with the command
//! stream rather than written twice.
//!
//! # Every reply names the command it answers
//!
//! By the sequence number [`StreamWriter`](crate::StreamWriter) assigned that
//! command, as a `u64` field after the tag. This is the one place the reply
//! stream deliberately departs from the command stream, which keeps its sequence
//! numbers *off* the wire because they are positional. A reply's position says
//! nothing: JS answers what it can, when it can, so replies need not arrive in
//! order, in one buffer, or at all.
//!
//! A reply for a sequence nothing is waiting on is
//! [`DecodeError::UnexpectedSequence`](crate::DecodeError::UnexpectedSequence),
//! reported rather than dropped — see
//! [`StreamChannel::drain_replies`](crate::web::StreamChannel::drain_replies).
//! That check lives with the waiting set in [`web`](crate::web), because it is
//! about *state*; everything in this module is a pure decode.
//!
//! # This is not the production encoder
//!
//! JS is. Replies are written by `web/engine/gpu-reply.js` in a browser, and
//! [`ReplyWriter`] exists for the reason [`reader`](crate::reader) exists in the
//! other direction: so the encoding is testable without a browser, and so the
//! committed fixture the JS writer is held to can be produced by `cargo test`.
//! The two halves are pinned to each other through
//! `crates/crcbl-webgpu/tests/fixtures/canonical-replies.bin`.
//!
//! # What is encoded, and what is not
//!
//! **A partial set**, one reply per *encoding shape* rather than one per HAL
//! method that needs an answer:
//!
//! | Shape | Reply |
//! | --- | --- |
//! | a handle and nothing else | [`Reply::ReadbackPending`] |
//! | a handle and an unbounded byte payload | [`Reply::ReadbackReady`] |
//! | a handle and a browser's own message | [`Reply::ReadbackFailed`] |
//! | a flat record of scalars, strings, an enum code and a bitflags word | [`Reply::Adapter`] |
//! | a string alone | [`Reply::NoAdapter`] |
//! | a counted array of fixed-size elements | [`Reply::QueryResults`] |
//! | counted arrays of enum codes, plus an optional non-handle field | [`Reply::SurfaceCaps`] |
//! | a counted array of *variable-length* elements | [`Reply::DeviceErrors`] |
//!
//! [`Reply::NoAdapter`] was the first addition this set took, and it is not a
//! new shape but a new *fact*: an enumeration is answered exactly once, so "the
//! browser granted nothing" has nowhere to live inside [`Reply::Adapter`]. Its
//! own docs carry the argument. [`Reply::Device`] and [`Reply::DeviceFailed`]
//! are the second, and the same two shapes again — the capability half of an
//! adapter record, and a reason with the machine-readable half of it beside the
//! string.
//!
//! [`Reply::SurfaceCaps`] is the third addition, and the first that brought a
//! shape rather than only a fact: a counted array whose elements are *enum
//! codes* rather than fixed-width scalars, and the seam's first optional field
//! that is neither a handle nor a string. Both are settled in this module's own
//! `put_surface_caps` and in [`tag`]'s three new code tables.
//!
//! [`Reply::DeviceErrors`] is the fifth, and brought the second new *shape*: a
//! counted array whose elements are themselves length-prefixed, which is one
//! more indirection than the three counted arrays above it, whose elements are
//! all one byte wide. It is also the only reply here that carries no answer to a
//! question about a *thing* — no adapter, no device, no surface, no readback —
//! but the device's out-of-band complaints, which is why its command asks rather
//! than names. Its caps are [`tag::MAX_DEVICE_ERRORS`] and
//! [`tag::MAX_DEVICE_ERROR_BYTES`], and both are enforced by writer and reader
//! alike.
//!
//! [`Reply::ReadbackFailed`] is the sixth, and brought no shape either — a
//! handle and a string. What it brought is the third *outcome* of a poll, and
//! the reply set's whole reason for existing turned around: without it a
//! readback whose `mapAsync` rejected is answered
//! [`Reply::ReadbackPending`] for ever, so the caller spins for the rest of the
//! process on an answer that is never coming. Its reason shares
//! [`Reply::DeviceErrors`]'s cap and truncation — see [`tag::MAX_DEVICE_ERROR_BYTES`]
//! — because both fields carry the same thing: text another vendor's runtime
//! wrote.
//!
//! [`Reply::SurfaceCapsFailed`] is the fourth, and brought no shape at all — a
//! string and an enum code is [`Reply::DeviceFailed`] again. What it brought is
//! the observation that a *refusal* can be the ordinary answer:
//! [`Instance::surface_caps`](crcbl_hal::Instance::surface_caps) is the only
//! call that says whether an adapter can present to a window, so its docs
//! oblige a caller doing selection to treat an `Err` as "try the next adapter",
//! and a channel with nowhere to put one would have to throw the frame away
//! over it. Its `cause` is where the two replies differ, and
//! [`SurfaceCapsFailure`] says which [`HalError`](crcbl_hal::HalError) it
//! becomes.
//!
//! # There is no "still pending" reply, and there must not be
//!
//! [`DeviceRequestState::Pending`](crcbl_hal::DeviceRequestState::Pending) is
//! the *absence* of a reply, not a reply. `requestDevice` settles once, so a
//! per-frame "not yet" would be one reply per frame naming a sequence that is
//! answered exactly once — which the channel refuses, whole buffer at a time,
//! as [`DecodeError::UnexpectedSequence`](crate::DecodeError::UnexpectedSequence). The waiting frames are the ones with
//! nothing in the buffer for that sequence, and [`crate::device`] is what turns
//! that silence into `Pending`.
//!
//! # What an adapter reply carries, and what the browser cannot tell it
//!
//! [`Reply::Adapter`] is the whole of [`AdapterInfo`] bar two fields, in
//! declaration order, followed by the adapter's [`DeviceCaps`] expanded in
//! place: `id`, `name`, `vendor_id`, `device_id`, `device_type`, `driver`, then
//! [`DeviceCaps::features`](crcbl_hal::DeviceCaps::features) as a `u64` of
//! [`Features::bits`](crcbl_hal::Features::bits) and every field of
//! [`Limits`](crcbl_hal::Limits), also in declaration order. Stating the *rule*
//! rather than a list is deliberate: two hand-written codecs agreeing on
//! "declaration order, `backend` and `luid` omitted" is one fact to check,
//! where a copied list is nineteen. A browser exposes no adapter LUID, so the
//! decoder writes `None` for it.
//!
//! **[`backend`](crcbl_hal::AdapterInfo::backend) is the field that is not on
//! the wire.** It is not a fact about the adapter — it says which crate
//! enumerated it — so it is answered by the half that knows, which is this one:
//! the decoder writes [`BackendKind::WebGpu`](crcbl_hal::BackendKind::WebGpu)
//! because this crate is what decoded. Carrying it would let a replayer claim to
//! be Vulkan and be believed.
//!
//! **The fields a browser cannot fill, and what the replayer puts there.**
//! WebGPU's `GPUAdapterInfo` is four strings and nothing else; it has no numeric
//! ids and does not say what class of device it found. So
//! `web/engine/gpu-replay.js` writes the values that *mean absent* rather than
//! values that look real:
//!
//! | Field | Value | Why there is nothing better |
//! | --- | --- | --- |
//! | `vendor_id` | `0`, which [`AdapterInfo`] documents as "unknown" | `GPUAdapterInfo.vendor` is a *string* like `"apple"`; deriving a PCI id from it would be an invention indistinguishable downstream from a real one |
//! | `device_id` | `0`, likewise | there is no numeric device id anywhere in WebGPU |
//! | `device_type` | [`DeviceType::Other`](crcbl_hal::DeviceType::Other) — "the backend declined to say" | WebGPU deliberately does not report discrete-versus-integrated. `GPUAdapter.isFallbackAdapter` is the nearest thing and is not the same claim: it grades *performance*, not device class, so mapping it to `Cpu` would be a guess |
//! | `driver` | the empty string | `GPUAdapterInfo` has no driver name or version. Empty is the absence, not a driver called `""` |
//!
//! The decode side does not know any of that and must not: it decodes whatever
//! the wire says, so the same reply written by something that *can* fill those
//! fields decodes as filled.

mod reader;
mod writer;

use crcbl_hal::{AdapterInfo, DeviceCaps, Features, QuerySetHandle, ReadbackHandle, SurfaceCaps};

use crate::tag;

pub use reader::{ReplyReader, decode_replies};
pub use writer::ReplyWriter;

// ── SurfaceCapsFailure ────────────────────────────────────────────────────────

/// Why a surface-capability query answered nothing, as
/// [`Reply::SurfaceCapsFailed`] carries it.
///
/// **The machine-readable half of that reply**, and the field an
/// `impl Instance` turns into a [`HalError`](crcbl_hal::HalError) — the same job
/// [`Reply::DeviceFailed::unsupported`](Reply::DeviceFailed) does for a device
/// request.
///
/// **One variant, because the query has one way to fail.**
/// [`Command::SurfaceCaps`](crate::Command::SurfaceCaps) carries no arguments,
/// so nothing it names can be refused: a stale surface handle and an adapter
/// index nothing enumerated are both validated by an `impl Instance` against its
/// own tables, without asking anyone, and never reach the wire. What is left is
/// the query itself failing, which is [`Backend`](Self::Backend). "The adapter
/// cannot present to this surface" — the answer that makes `surface_caps` how
/// adapter selection is done on a desktop backend — is not among them either,
/// and not merely because a browser grants one adapter: this command names no
/// adapter and no surface, so it is not an answer the question has.
///
/// An enum rather than the tag alone, because the tag says a query failed and
/// this says which [`HalError`](crcbl_hal::HalError) to build from it — and
/// because a second cause is what a later slice adds here rather than a second
/// reply shape.
///
/// **Not a [`HalError`](crcbl_hal::HalError) on the wire**: a `HalError` carries
/// data — an adapter index, a handle's bits — and an argument-less query has
/// none to carry back. [`tag`] holds the code.
///
/// **The reason string is never a substitute for this.** It comes from another
/// vendor's runtime by way of a replayer, and is for a log or a banner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfaceCapsFailure {
    /// The query itself failed — [`HalError::Backend`](crcbl_hal::HalError::Backend),
    /// the arm `surface_caps`'s own docs end with.
    ///
    /// **The arm that promises nothing**: it says only that the answer is not
    /// available. It is what a replayer answers when something it did not
    /// anticipate went wrong — the browser reporting a canvas format this seam
    /// has no [`Format`](crcbl_hal::Format) for, say — because the one thing it
    /// may never do is leave the command unanswered.
    Backend,
}

// ── Messages the browser wrote ────────────────────────────────────────────────

/// What replaces the tail of a message that did not fit
/// [`tag::MAX_DEVICE_ERROR_BYTES`].
///
/// **So that a shortened message reads as shortened.** A validation error that
/// simply stopped mid-sentence would be read as the whole of what the browser
/// said, and the reader would go looking for a cause in the part that was cut.
///
/// It is the same text on both sides of the seam — `web/engine/gpu-reply.js`
/// writes it too — because either half may be the one that truncates: the
/// browser's encoder is the one that matters in production, and this one is what
/// the fixture pins it to.
pub const TRUNCATION_MARKER: &str = "… [truncated]";

/// One message the browser wrote, cut to [`tag::MAX_DEVICE_ERROR_BYTES`] if it
/// is past it.
///
/// Shared by [`Reply::DeviceErrors`] and [`Reply::ReadbackFailed`], which is one
/// rule and not two: both fields carry another runtime's prose, so the cap, the
/// marker and the boundary walk are a single decision — see
/// [`tag::MAX_DEVICE_ERROR_BYTES`].
///
/// **Cut at a `char` boundary**, not at the byte: the field is decoded with
/// [`String::from_utf8`] and a slice through the middle of a multi-byte
/// character is [`DecodeError::NotUtf8`](crate::DecodeError::NotUtf8) — which would refuse the whole reply
/// buffer over the shape of one browser's prose. A WebGPU message names
/// resources by their labels, and a label is whatever a caller wrote, so
/// multi-byte characters are ordinary here rather than exotic.
///
/// Borrowed unless it was cut, so the common case allocates nothing.
fn message_field(message: &str) -> std::borrow::Cow<'_, str> {
    if message.len() <= tag::MAX_DEVICE_ERROR_BYTES {
        return std::borrow::Cow::Borrowed(message);
    }
    let budget = tag::MAX_DEVICE_ERROR_BYTES - TRUNCATION_MARKER.len();
    let end = (0..=budget)
        .rev()
        .find(|at| message.is_char_boundary(*at))
        .expect("zero is a char boundary of every string");
    std::borrow::Cow::Owned(format!("{}{TRUNCATION_MARKER}", &message[..end]))
}

// ── Reply ─────────────────────────────────────────────────────────────────────

/// One decoded reply, with every borrowed field owned.
///
/// The counterpart of [`Command`](crate::Command), and owned for the same
/// reason: the answer outlives the buffer it arrived in — which here is not a
/// figure of speech but the detached-view rule, since that buffer is wasm memory
/// JS wrote into and the next allocation may move it.
/// **Not [`Eq`]**, and it stopped being so when [`Reply::Adapter`] grew its
/// [`Limits`](crcbl_hal::Limits), two of whose fields are `f32`. Nothing in this crate needs total
/// equality, and deriving it would have meant either an ordering on floats that
/// does not exist or a hand-written `Eq` asserting one.
#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    /// One entry of an adapter enumeration: the whole of
    /// [`AdapterInfo`], and the adapter's [`DeviceCaps`].
    ///
    /// Everything a caller needs to pick an adapter without paying for a device
    /// — the id it passes back in a [`DeviceDesc`](crcbl_hal::DeviceDesc), the
    /// name a log or a selection screen shows, and the
    /// [`DeviceCaps`] every renderer path is selected
    /// from.
    ///
    /// **[`backend`](crcbl_hal::AdapterInfo::backend) did not cross the wire**
    /// and is always [`BackendKind::WebGpu`](crcbl_hal::BackendKind::WebGpu)
    /// here; the fields WebGPU cannot supply arrive as the values that mean
    /// absent. The [module docs](self) carry both lists.
    Adapter {
        /// What the browser said about the adapter it granted.
        info: AdapterInfo,
        /// What that adapter can do. Carried here because a browser's
        /// enumeration already answered it, so
        /// [`Instance::adapter_caps`](crcbl_hal::Instance::adapter_caps) costs
        /// nothing.
        caps: DeviceCaps,
    },
    /// The enumeration found nothing, with the reason the browser gave.
    ///
    /// **The terminator [`Reply::Adapter`] cannot be**, and the one place this
    /// slice extended the reply set rather than reusing it. One command is
    /// answered exactly once — a second reply naming a sequence already answered
    /// is [`DecodeError::UnexpectedSequence`](crate::DecodeError::UnexpectedSequence), the same as a reply for a
    /// sequence nobody asked — so an enumeration is *one* reply, and there is no
    /// value of `id` or `name` that means "no adapters": an empty name is a
    /// browser that declined to name a real adapter, which the canonical corpus
    /// carries.
    ///
    /// Reachable on a machine that has WebGPU and no GPU to run it on, which is
    /// not a corner: `navigator.gpu.requestAdapter()` resolves `null` for a
    /// blocklisted driver or a session with no GPU, and the demo shim already
    /// has a sentence for it.
    NoAdapter {
        /// What the browser said, for a log or a banner. Never a code to branch
        /// on: it is a message from another vendor's runtime.
        reason: String,
    },
    /// The browser opened a device, with what *that device* can do.
    ///
    /// **Not the adapter's capabilities**, and the distinction is the whole
    /// point of a separate reply rather than an "ok" flag on
    /// [`Reply::Adapter`]. WebGPU grants a device the features that were asked
    /// for and no others, and its limits are the ones that were requested —
    /// the specification's defaults for every member the request did not name —
    /// so an adapter reporting `timestamp-query` yields a device without it
    /// unless the request said so. A backend that reported the adapter's
    /// [`DeviceCaps`] for its device would select render paths against
    /// capabilities the device does not have.
    ///
    /// The limits half of that gap is closed rather than merely described:
    /// `web/engine/gpu-replay.js` asks for every member the adapter reports,
    /// because WebGPU's default of eight storage buffers per shader stage is
    /// below what `crcbl-render`'s draw-argument pass binds and
    /// [`Limits`](crcbl_hal::Limits) has no per-stage field for a caller to have
    /// asked with. So this reply's limits equal that adapter's, and its features
    /// still do not — which is why it is still the *device* that is read.
    ///
    /// There is no handle: the [`Device`](crcbl_hal::Device) lives on the far
    /// side for its whole life, and this crate's command set already names one
    /// device implicitly — [`Command::CreateBuffer`](crate::Command::CreateBuffer)
    /// carries no device id either. The side table that stamps object ownership
    /// arrives with the second device, as
    /// `docs/browser.md` says it must.
    Device {
        /// What the device the browser opened can do.
        caps: DeviceCaps,
    },
    /// The device request failed, with the reason and the gap that caused it.
    ///
    /// **This is the request failing, not a device being lost.** The two are
    /// different events with different lifetimes: this one answers a
    /// [`Command::RequestDevice`](crate::Command::RequestDevice) that never
    /// produced a device, and it is what
    /// [`PendingDevice::poll`](crcbl_hal::PendingDevice::poll) would report as
    /// an `Err`. A device *lost* later — WebGPU's `GPUDevice.lost`, or an
    /// `uncapturederror` on a device that is open and working — belongs to
    /// [`Device::take_error`](crcbl_hal::Device::take_error) and to
    /// [`Reply::DeviceErrors`], which answers a command that *asks* rather than a
    /// command that failed.
    DeviceFailed {
        /// What the browser said, or what the replayer refused to ask for. For
        /// a log or a banner; never a code to branch on.
        reason: String,
        /// Which of the requested features could not be satisfied, or empty
        /// when the failure was not about features.
        ///
        /// The machine-readable half of `reason`, and the field an
        /// `impl Instance` would turn into
        /// [`HalError::UnsupportedFeatures`](crcbl_hal::HalError::UnsupportedFeatures).
        /// It is a [`Features`] word rather than a phrase inside the string
        /// because the names belong to this side: `crcbl-hal` spells them, the
        /// replayer only knows bits and `GPUFeatureName`s.
        unsupported: Features,
    },
    /// [`poll_readback`](crcbl_hal::Device::poll_readback) answering
    /// [`ReadbackState::Pending`](crcbl_hal::ReadbackState::Pending): the bytes
    /// are not there yet, and the caller's `out` is left untouched.
    ReadbackPending {
        /// Which readback.
        readback: ReadbackHandle,
    },
    /// [`poll_readback`](crcbl_hal::Device::poll_readback) answering
    /// [`ReadbackState::Ready`](crcbl_hal::ReadbackState::Ready), with the bytes.
    ///
    /// The length is **the payload's own**, not a promise about the descriptor:
    /// `poll_readback`'s contract is exactly
    /// [`ReadbackDesc::size`](crcbl_hal::ReadbackDesc::size) bytes and a wrong
    /// length is [`HalError::InvalidDescriptor`](crcbl_hal::HalError), so the
    /// implementation over this channel checks the length it got against the
    /// descriptor it kept. Decoding cannot: nothing in the buffer says what the
    /// descriptor asked for.
    ReadbackReady {
        /// Which readback.
        readback: ReadbackHandle,
        /// The bytes read back.
        data: Vec<u8>,
    },
    /// [`poll_readback`](crcbl_hal::Device::poll_readback) answering neither
    /// state: this readback will never produce bytes, and here is why.
    ///
    /// **The reply that stops a poll loop.** [`ReadbackState`](crcbl_hal::ReadbackState)
    /// has two variants and its docs say why — a `Failed` state would throw away
    /// the reason, so failure is an `Err(HalError)` out of `poll_readback`
    /// instead. But an `Err` needs something to build it from, and without this
    /// reply a readback whose map rejected is answered [`Reply::ReadbackPending`]
    /// every frame for ever: the caller polls, is told "not yet", and spins for
    /// the rest of the process. [`WebGpuDevice`](crate::hal::WebGpuDevice) turns
    /// this into [`HalError::DeviceLost`](crcbl_hal::HalError::DeviceLost), which
    /// is the arm `poll_readback`'s own `# Errors` section names for work that
    /// failed.
    ///
    /// **What reaches it**, on `web/engine/gpu-replay.js`: a rejected
    /// `mapAsync` — a device lost mid-map, a buffer destroyed before the map
    /// resolved, a range the browser refuses — a `getMappedRange` that throws
    /// once it has resolved, and the three requests the replayer refuses before
    /// it ever asks the browser (no device open, an `after` semaphore WebGPU
    /// cannot wait on, a buffer handle naming nothing live). Every one of them
    /// used to leave the request filed as still mapping.
    ///
    /// **The reason is still only text.** It comes from another vendor's
    /// runtime by way of a replayer, so it is for a log or a banner and never a
    /// code to branch on — and it may have been cut at
    /// [`tag::MAX_DEVICE_ERROR_BYTES`] with [`TRUNCATION_MARKER`] in place of
    /// the tail, exactly as a [`Reply::DeviceErrors`] message may.
    ReadbackFailed {
        /// Which readback.
        readback: ReadbackHandle,
        /// What went wrong, as the browser or the replayer put it.
        reason: String,
    },
    /// [`Instance::surface_caps`](crcbl_hal::Instance::surface_caps): what a
    /// canvas surface on this instance will accept.
    ///
    /// **The whole of [`SurfaceCaps`]**, in declaration order — three counted
    /// lists of enum codes, two counts, and an optional extent. Nothing is
    /// dropped on the grounds that a browser cannot fill it, for
    /// [`Reply::Adapter`]'s reason: the decoder decodes what the wire says, so
    /// the same reply written by something that *can* fill a field decodes as
    /// filled.
    ///
    /// The three lists keep the order they were written in.
    /// [`formats`](SurfaceCaps::formats) is documented as best first and
    /// [`preferred_format`](SurfaceCaps::preferred_format) reads it that way, so
    /// the order is a value rather than a presentation detail.
    ///
    /// The query's other outcome is [`Reply::SurfaceCapsFailed`], and it is not
    /// an exceptional one: `surface_caps` is how adapter selection is done on
    /// the backends that have more than one adapter, so a refusal is a step of
    /// it rather than a fault.
    SurfaceCaps {
        /// What the surface will accept.
        caps: SurfaceCaps,
    },
    /// [`Instance::surface_caps`](crcbl_hal::Instance::surface_caps) answering
    /// nothing, with the reason and the kind of failure behind it.
    ///
    /// **A refusal here is a step of adapter selection, not a catastrophe.**
    /// `surface_caps` is the only call that says whether an adapter can present
    /// to a window, so its docs oblige a caller doing selection to treat an
    /// `Err` as "try the next adapter" — which is why this is a reply rather
    /// than something a replayer throws over. A replayer that threw would kill
    /// the frame over the answer the seam asked for.
    ///
    /// [`Reply::DeviceFailed`]'s shape, and the same division of labour: a
    /// string for a person, and beside it the one field a caller may branch on.
    /// The difference is what that field is — a device request carries the
    /// feature gap that refused it, while a capability query carries which
    /// [`HalError`](crcbl_hal::HalError) to build. See [`SurfaceCapsFailure`]
    /// for why that is one value today.
    SurfaceCapsFailed {
        /// What the browser said, or what the replayer refused to ask. For a log
        /// or a banner; never a code to branch on.
        reason: String,
        /// Which failure, and therefore which
        /// [`HalError`](crcbl_hal::HalError) an `impl Instance` builds.
        cause: SurfaceCapsFailure,
    },
    /// [`take_error`](crcbl_hal::Device::take_error): what the browser reported
    /// out of band since the last time it was asked.
    ///
    /// **The answer to [`Command::TakeError`](crate::Command::TakeError), and it
    /// is an answer even when it is empty.** A page that is working produces
    /// this reply with no messages every time the engine asks, which is the
    /// ordinary case; an empty list is "nothing since you last asked", never
    /// "still looking". There is no pending half here for
    /// [`Reply::Device`]'s reason turned around: the replayer holds the queue and
    /// can always say what is in it, so a deferred answer would be a sequence
    /// nothing ever settles.
    ///
    /// **Many messages, because `take_error` is called until it answers
    /// `None`.** [`Device::take_error`](crcbl_hal::Device::take_error) hands back
    /// one message per call and the caller loops, so a reply carrying a single
    /// message would let a frame learn one thing about a device that is failing
    /// in a hundred ways. The whole queue crosses at once and
    /// [`WebGpuDevice`](crate::hal::WebGpuDevice) hands it out one call at a
    /// time. At most [`tag::MAX_DEVICE_ERRORS`] of them: what does not fit stays
    /// queued on the JS side for the next ask, so the cap delays a message and
    /// never drops one.
    ///
    /// **Each message may have been truncated**, at
    /// [`tag::MAX_DEVICE_ERROR_BYTES`] and with [`TRUNCATION_MARKER`] in place of
    /// what was cut — see that constant for why truncating beats splitting and
    /// beats refusing. Nothing downstream may treat these as anything but text
    /// for a log or a banner: they come from another vendor's runtime, and the
    /// [`HalError`](crcbl_hal::HalError) an engine builds from one says only that
    /// the device complained.
    DeviceErrors {
        /// What the device reported, oldest first — the order they happened in,
        /// which is the order that says which failure caused the others.
        messages: Vec<String>,
    },
    /// [`query_results`](crcbl_hal::Device::query_results).
    QueryResults {
        /// Which query set.
        set: QuerySetHandle,
        /// The first query the values start at.
        first_query: u32,
        /// Raw values, one per query, in query order.
        values: Vec<u64>,
    },
}

impl Reply {
    /// A stable variant name.
    ///
    /// What a dump prints, and what lets a test assert the *shape* of a buffer
    /// without spelling out every handle. Same role as
    /// [`Command::name`](crate::Command::name).
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Adapter { .. } => "Adapter",
            Self::NoAdapter { .. } => "NoAdapter",
            Self::Device { .. } => "Device",
            Self::DeviceFailed { .. } => "DeviceFailed",
            Self::SurfaceCaps { .. } => "SurfaceCaps",
            Self::SurfaceCapsFailed { .. } => "SurfaceCapsFailed",
            Self::DeviceErrors { .. } => "DeviceErrors",
            Self::ReadbackPending { .. } => "ReadbackPending",
            Self::ReadbackReady { .. } => "ReadbackReady",
            Self::ReadbackFailed { .. } => "ReadbackFailed",
            Self::QueryResults { .. } => "QueryResults",
        }
    }
}
