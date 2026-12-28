//! Which device issued a handle, and the lookups that check it.

use crcbl_core::{
    Handle,
    Pool,
};
use crcbl_hal::{
    HalError,
    QueueHandle,
    QueueKind,
};

use crate::device::DeviceInner;

#[cfg(doc)]
use crcbl_hal::Device;

/// Anything the object tables hold, so one lookup helper serves them all.
pub(crate) trait Owned {
    /// Id of the device that created it, per `crcbl-hal`'s obligation 3.
    fn owner(&self) -> u64;
}

// --- handle tagging --------------------------------------------------------
//
// **Every object table in this backend is per-owner** — per device here, per
// instance for surfaces — and every insert stamps `owner: self.id`. That made
// `entry.owner() != owner` unreachable and `HalError::ForeignObject`
// unproducible: obligation 3 was met only by accident, because owner B's handle
// *usually* failed to resolve in owner A's pool. Usually is not a guarantee —
// two of them allocating in step reach the same slot index at the same
// generation almost immediately, and from that moment A silently accepts B's
// handle and writes, or destroys, its own unrelated object.
//
// So the handle carries the owner that issued it. The top byte of the index
// half is the owner's tag; the rest is the pool's own index, restored before any
// lookup. The generation half is left alone, so `Pool`'s generation-exhaustion
// rule is untouched.
//
// These primitives are `pub(crate)` because `surface.rs` applies the same
// scheme to `SurfaceHandle`, where two `VkInstance`s have exactly the colliding
// pools described above.

/// Bits of a handle's index half given over to the owning object's tag.
pub(crate) const OWNER_TAG_SHIFT: u32 = 24;
/// The part of a handle's index half that is the pool's own index.
pub(crate) const POOL_INDEX_MASK: u32 = (1 << OWNER_TAG_SHIFT) - 1;
/// How many distinct owner tags exist. Tag `0` is reserved for "nobody", so a
/// hand-made or un-stamped handle is foreign to every owner.
///
/// `pub(crate)` for `surface.rs`'s
/// `a_surface_belongs_to_the_owner_that_filled_it_even_when_two_tags_collide`,
/// which has to name the distance between two ids that stamp the same tag
/// rather than write the number down beside it.
pub(crate) const OWNER_TAG_COUNT: u64 = (u32::MAX >> OWNER_TAG_SHIFT) as u64;

/// The tag an owner with this id stamps into its handles. Never zero.
pub(crate) fn owner_tag(id: u64) -> u32 {
    #[allow(clippy::cast_possible_truncation)]
    {
        1 + (id % OWNER_TAG_COUNT) as u32
    }
}

/// The owner tag a handle carries, or `0` if it carries none.
pub(crate) const fn handle_tag<M>(handle: Handle<M>) -> u32 {
    handle.index() >> OWNER_TAG_SHIFT
}

/// Strips the owner tag, recovering the pool's own handle.
pub(crate) fn untag<A, B>(handle: Handle<A>) -> Handle<B> {
    Handle::from_bits(
        (u64::from(handle.generation()) << 32) | u64::from(handle.index() & POOL_INDEX_MASK),
    )
    .unwrap_or_else(|| unreachable!("a handle's generation is never zero"))
}

/// Stamps `tag` into a handle a pool just issued.
///
/// A pool index too large to carry the tag gets tag `0` instead, which resolves
/// nowhere — the object leaks until teardown, which is far better than a handle
/// that might resolve to another owner's object. Reaching it takes
/// [`POOL_INDEX_MASK`] live objects of one kind on one owner.
pub(crate) fn stamp<A, B>(tag: u32, handle: Handle<A>, what: &str) -> Handle<B> {
    let index = handle.index();
    let tag = if index > POOL_INDEX_MASK {
        crcbl_core::log::error!(
            "crcbl-vk: {what} pool index {index} is too large to carry an owner tag; issuing a \
             handle that resolves nowhere rather than one that might resolve to another owner's \
             object"
        );
        0
    } else {
        tag
    };
    Handle::from_bits(
        (u64::from(handle.generation()) << 32)
            | u64::from((index & POOL_INDEX_MASK) | (tag << OWNER_TAG_SHIFT)),
    )
    .unwrap_or_else(|| unreachable!("a pool handle's generation is never zero"))
}

/// Deterministic queue handles.
///
/// Queues are not pooled: they live for the device's lifetime and carry no
/// state a caller can hold, so [`Device::queue`] stays a pure function. The
/// device's tag rides in the same place it does on a pooled handle, because
/// obligation 3 covers queues too — a `QueueHandle` synthesised from the kind
/// index alone carried no device identity at all, so every device accepted
/// every other device's.
pub(crate) fn queue_handle(tag: u32, kind: QueueKind) -> QueueHandle {
    Handle::from_bits((1u64 << 32) | u64::from((tag << OWNER_TAG_SHIFT) | queue_index(kind)))
        .unwrap_or_else(|| unreachable!("generation 1 is non-zero"))
}

pub(crate) const fn queue_index(kind: QueueKind) -> u32 {
    match kind {
        QueueKind::Graphics => 0,
        QueueKind::Compute => 1,
        QueueKind::Transfer => 2,
    }
}

/// Decodes a handle for `inner`'s pools, or says why it is not one.
pub(crate) fn local_handle<E, M>(
    kind: &'static str,
    handle: Handle<M>,
    inner: &DeviceInner,
) -> Result<Handle<E>, HalError> {
    let tag = handle_tag(handle);
    if tag == inner.tag {
        return Ok(untag(handle));
    }
    // Tag zero was never issued by any device — a hand-made handle, or one
    // whose pool index overflowed the tagged range. Anything else is a real
    // handle belonging to a real, different device, which is the case
    // obligation 3 exists for and which this backend could not previously
    // report at all.
    Err(if tag == 0 {
        HalError::invalid_handle(kind, handle)
    } else {
        HalError::ForeignObject {
            kind,
            bits: handle.to_bits(),
        }
    })
}

/// Resolves a handle against a pool and its owning device.
pub(crate) fn lookup<'p, E: Owned, M>(
    pool: &'p Pool<E>,
    kind: &'static str,
    handle: Handle<M>,
    inner: &DeviceInner,
) -> Result<&'p E, HalError> {
    let local = local_handle(kind, handle, inner)?;
    match pool.get(local) {
        Some(entry) if entry.owner() == inner.id => Ok(entry),
        Some(_) => Err(HalError::ForeignObject {
            kind,
            bits: handle.to_bits(),
        }),
        None => Err(HalError::invalid_handle(kind, handle)),
    }
}

pub(crate) fn lookup_mut<'p, E: Owned, M>(
    pool: &'p mut Pool<E>,
    kind: &'static str,
    handle: Handle<M>,
    inner: &DeviceInner,
) -> Result<&'p mut E, HalError> {
    let local = local_handle(kind, handle, inner)?;
    match pool.get(local).map(Owned::owner) {
        Some(entry_owner) if entry_owner == inner.id => Ok(pool
            .get_mut(local)
            .unwrap_or_else(|| unreachable!("resolved immediately above"))),
        Some(_) => Err(HalError::ForeignObject {
            kind,
            bits: handle.to_bits(),
        }),
        None => Err(HalError::invalid_handle(kind, handle)),
    }
}

/// Removes a handle from `pool`, but **only** if this device owns it.
///
/// The order is the whole point. Every `destroy_*` used to `remove` first and
/// check `owner` afterwards, by which time the row was gone and the entry
/// dropped: the driver object leaked, and a foreign handle that happened to
/// resolve killed this device's own unrelated object outright.
/// `Instance::destroy_surface` always had this right; this is that shape, once,
/// for the eleven bodies that did not.
pub(crate) fn take_owned<E: Owned, M>(
    pool: &mut Pool<E>,
    handle: Handle<M>,
    inner: &DeviceInner,
) -> Option<E> {
    let local: Handle<E> = local_handle("object", handle, inner).ok()?;
    if !pool
        .get(local)
        .is_some_and(|entry| entry.owner() == inner.id)
    {
        return None;
    }
    pool.remove(local)
}
