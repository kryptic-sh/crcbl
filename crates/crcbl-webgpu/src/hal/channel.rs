//! The two things every HAL object in this crate shares: the one stream
//! [`StreamChannel`] they encode through, and the id source their handles come
//! from.

use crcbl_core::Handle;

use crate::DecodeError;
use crate::web::StreamChannel;

// ── SharedChannel ──────────────────────────────────────────────────────────

/// The representation the shared channel wraps.
///
/// **The split wgpu's own web types already make.** On the web the backend runs
/// on one thread and a `GPUDevice` is `!Send`, so the channel is a plain
/// [`Rc`](std::rc::Rc) — which is also what [`install`](crate::web::install)
/// keeps a [`Weak`](std::rc::Weak) of, so the JS shim can find the buffer. Off
/// the web the HAL seam demands `Send + Sync` (the P8 job system moves a
/// [`Device`](crcbl_hal::Device) across threads), and a
/// [`RefCell`](core::cell::RefCell)-holding [`StreamChannel`] is not `Sync`, so
/// it goes behind an [`Arc`](std::sync::Arc)`<`[`Mutex`](std::sync::Mutex)`>`.
/// The wire and the encoding are identical either way; only the way the one
/// buffer is reached differs.
#[cfg(target_arch = "wasm32")]
type Repr = std::rc::Rc<StreamChannel>;

/// See the wasm [`Repr`].
#[cfg(not(target_arch = "wasm32"))]
type Repr = std::sync::Arc<std::sync::Mutex<StreamChannel>>;

/// A cloneable handle onto the one [`StreamChannel`] an
/// [`Instance`](crcbl_hal::Instance) and every object it makes encode through.
///
/// Cloning it is cloning the shared handle, not the buffer: an
/// [`Instance`](crate::hal::WebGpuInstance), the
/// [`Device`](crate::hal::WebGpuDevice) it opens and every
/// [`CommandEncoder`](crate::hal::WebGpuCommandEncoder) that device makes all
/// hold clones of the same channel, which is what puts their commands on one
/// ordered stream with one sequence counter.
///
/// **Whichever of them drops last parks the channel** ([`retain_for_drain`]),
/// so what they encoded on their way out still reaches the page.
///
/// [`retain_for_drain`]: Self::retain_for_drain
#[derive(Clone, Debug)]
pub struct SharedChannel(Repr);

impl Default for SharedChannel {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for SharedChannel {
    /// Keeps the command stream alive until the shim has read it.
    ///
    /// **The last commands are destroys, and this is the drop that would lose
    /// them.** A run's teardown destroys the swapchain, the surface and
    /// everything the game built, and a device request the browser refused, or
    /// an open dropped before its device arrived, destroys the surface. All of
    /// it is encoded into the channel and then the instance or the device goes,
    /// with the last handle on it. The buffer went with it one call before the
    /// page's next drain, so the replayer never heard that any of it went away
    /// and went on holding it: measured in a browser as 60 objects still filed
    /// after breakout's own stop button, with the replayed-command count
    /// unmoved across the shutdown.
    ///
    /// Only the last handle parks, whoever holds it: an instance dropped while
    /// its device lives ends nothing.
    fn drop(&mut self) {
        #[cfg(target_arch = "wasm32")]
        let last = std::rc::Rc::strong_count(&self.0) == 1;
        #[cfg(not(target_arch = "wasm32"))]
        let last = std::sync::Arc::strong_count(&self.0) == 1;
        if last {
            self.retain_for_drain();
        }
    }
}

impl SharedChannel {
    /// The channel a new instance opens on, and whether the page will read it:
    /// one parked and not yet drained, or else a fresh one, installed. `false`
    /// means a live channel holds the page's one slot.
    ///
    /// A retry after a failed open can come before the page's next drain, and
    /// [`install`](Self::install) refuses while the parked channel is there.
    pub(super) fn for_open() -> (Self, bool) {
        #[cfg(target_arch = "wasm32")]
        let parked = crate::web::reclaim();
        #[cfg(all(test, not(target_arch = "wasm32")))]
        let parked = page::reclaim();
        #[cfg(all(not(test), not(target_arch = "wasm32")))]
        let parked: Option<Repr> = None;
        if let Some(parked) = parked {
            return (Self(parked), true);
        }
        let channel = Self::new();
        let installed = channel.install();
        (channel, installed)
    }

    /// A fresh channel holding one empty frame.
    #[must_use]
    pub fn new() -> Self {
        #[cfg(target_arch = "wasm32")]
        {
            Self(std::rc::Rc::new(StreamChannel::new()))
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self(std::sync::Arc::new(std::sync::Mutex::new(
                StreamChannel::new(),
            )))
        }
    }

    /// Run `f` against the underlying [`StreamChannel`] and return what it
    /// returned.
    ///
    /// The one door onto the buffer, so every encode, drain and probe request
    /// comes through here. Off the web it takes the channel's lock for the call
    /// — do not nest one `with` inside another on the same channel, which a
    /// non-reentrant [`Mutex`](std::sync::Mutex) would deadlock on; nothing in
    /// this crate does.
    pub fn with<R>(&self, f: impl FnOnce(&StreamChannel) -> R) -> R {
        #[cfg(target_arch = "wasm32")]
        {
            f(&self.0)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            f(&self
                .0
                .lock()
                .expect("the WebGPU stream channel mutex was poisoned"))
        }
    }

    /// Park a strong handle on this channel so the shim can drain what is on
    /// it after the last handle is gone.
    ///
    /// `web::park` is the whole of it, and the reason lives there. The [`Drop`]
    /// of the last handle calls this.
    /// `false` if this channel is not the installed one.
    ///
    /// Off the web there is no shim and no thread-local, so this touches the
    /// handle and answers `true` — the same shape [`install`](Self::install)
    /// has, and for the same reason.
    pub fn retain_for_drain(&self) -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            crate::web::park(&self.0)
        }
        #[cfg(all(test, not(target_arch = "wasm32")))]
        {
            page::park(&self.0)
        }
        #[cfg(all(not(test), not(target_arch = "wasm32")))]
        {
            let _ = &self.0;
            true
        }
    }

    /// Make this channel the one the JS shim's entry points reach.
    ///
    /// Only meaningful on the web, where the shim reads the command buffer and
    /// writes replies through the thread-local [`install`](crate::web::install)
    /// keeps. Off the web there is no shim, so this touches the handle and
    /// answers `true`: nothing to install, and not a failure to report.
    pub fn install(&self) -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            crate::web::install(&self.0)
        }
        #[cfg(all(test, not(target_arch = "wasm32")))]
        {
            page::install(&self.0)
        }
        #[cfg(all(not(test), not(target_arch = "wasm32")))]
        {
            // No shim off the web; nothing to install. Touch the handle so this
            // reads as deliberate rather than an unused receiver.
            let _ = &self.0;
            true
        }
    }
}

/// The page, as far as this crate's native tests need one: which channel is
/// installed and which is parked, as [`crate::web`] keeps them for `Rc`.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(super) mod page {
    use std::cell::RefCell;
    use std::sync::{
        Arc,
        Weak,
    };

    use super::Repr;

    thread_local! {
        static INSTALLED: RefCell<Weak<std::sync::Mutex<super::StreamChannel>>> =
            const { RefCell::new(Weak::new()) };
        static PARKED: RefCell<Option<Repr>> = const { RefCell::new(None) };
    }

    pub(super) fn install(channel: &Repr) -> bool {
        INSTALLED.with_borrow_mut(|installed| {
            let free = installed.strong_count() == 0;
            if free {
                *installed = Arc::downgrade(channel);
            }
            free
        })
    }

    pub(super) fn park(channel: &Repr) -> bool {
        let installed =
            INSTALLED.with_borrow(|installed| installed.ptr_eq(&Arc::downgrade(channel)));
        if installed {
            PARKED.set(Some(Arc::clone(channel)));
        }
        installed
    }

    pub(super) fn reclaim() -> Option<Repr> {
        PARKED.take()
    }

    /// One pump: the names of the commands on the installed channel, taken, and
    /// whether that pump let a parked channel go. `None` with no channel.
    pub(crate) fn drain() -> Option<(Vec<&'static str>, bool)> {
        let channel = INSTALLED.with_borrow(Weak::upgrade)?;
        let names = {
            let channel = channel.lock().expect("no test poisons the channel");
            channel
                .encode(|stream| {
                    let names = crate::decode_stream(stream.bytes())
                        .expect("the writer's own bytes decode")
                        .iter()
                        .map(crate::Command::name)
                        .collect();
                    stream.clear();
                    names
                })
                .expect("the channel is not borrowed")
        };
        Some((names, PARKED.take().is_some()))
    }
}

/// What a caller is told when
/// [`drain_replies`](StreamChannel::drain_replies) refused a reply buffer.
///
/// **Reported rather than dropped, because it is never transient.** The two
/// halves of the reply format are hand-written, so a buffer that will not decode
/// — or answers a sequence nobody asked — is a bug in one of them, and the
/// refusal takes the buffer's real answers with it: a probe waiting on one of
/// those would otherwise wait for ever with nothing said. Every drain in this
/// module words it through here so every one says the same thing.
pub(super) fn refused_replies(error: &DecodeError) -> String {
    format!("the WebGPU reply buffer was refused, and every answer in it with it: {error}")
}

// ── HandlePool ─────────────────────────────────────────────────────────────

/// The id source for the handles this crate's creation methods mint.
///
/// The stream cannot answer during a `create_*` call — the object is built when
/// the frame is replayed — so identity is positional: wasm allocates the id
/// here, writes it into the stream beside the descriptor, and returns it at
/// once. See [`StreamWriter::create_buffer`](crate::StreamWriter::create_buffer).
///
/// One monotonic counter serves every kind, which is stronger than the seam
/// requires: a [`Handle`] carries no kind and the opcode says which table an id
/// indexes, so two kinds sharing bits would be legal. Sharing one counter makes
/// them not share bits anyway, which keeps a dump unambiguous. The packed value
/// starts one generation in and only climbs, so its high half — the generation
/// [`Handle::from_bits`] requires to be non-zero — stays non-zero for the life
/// of the process, and the low half carries into it at 2³² without ever
/// repeating a value.
///
/// Cloneable and `Send + Sync`: an [`Instance`](crate::hal::WebGpuInstance)
/// shares its pool with the device it opens, so a surface and a buffer never
/// collide.
#[derive(Clone, Debug)]
pub struct HandlePool(std::sync::Arc<std::sync::atomic::AtomicU64>);

impl Default for HandlePool {
    fn default() -> Self {
        Self::new()
    }
}

impl HandlePool {
    /// A fresh pool, its first handle carrying generation 1 and index 0.
    #[must_use]
    pub fn new() -> Self {
        Self(std::sync::Arc::new(std::sync::atomic::AtomicU64::new(
            1 << 32,
        )))
    }

    /// Mint the next handle of any kind.
    ///
    /// Unique across every kind drawn from this pool, and never zero — see the
    /// type docs.
    pub fn alloc<T>(&self) -> Handle<T> {
        let bits = self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Handle::from_bits(bits).expect("the generation half is non-zero by construction")
    }
}
