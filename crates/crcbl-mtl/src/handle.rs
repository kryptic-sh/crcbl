//! Which device issued a handle, and how a handle says so.
//!
//! **Every object table here is per-device**, and every insert stamps
//! `owner: self.id` — which on its own makes `HalError::ForeignObject`
//! unproducible rather than satisfied. Two devices allocating in step reach the
//! same slot index at the same generation immediately, so device A's first
//! buffer handle resolves inside device B's pool to *B's* first buffer, whose
//! owner is B: the check passes and B writes into the wrong object. That is
//! obligation 3 met by accident and only while the two pools happen to differ.
//!
//! So the handle carries the issuing device. The top byte of the index half is
//! the device's tag; the rest is the pool's own index, restored before any
//! lookup. The generation half is untouched, so `Pool`'s generation-exhaustion
//! rule is unaffected. `crcbl-vk` uses the same scheme, arrived at from the same
//! bug.
//!
//! The residual hole is stated rather than hidden: tags repeat every
//! `DEVICE_TAG_COUNT` devices, so the 256th device in a process shares a tag
//! with the first and falls back to the owner check, which cannot separate them.
//! A process that opens hundreds of Metal devices has a different problem.

use crcbl_core::{
    Handle,
    Pool,
};
use crcbl_hal::{
    HalError,
    QueueHandle,
    QueueKind,
};

#[cfg(doc)]
use crcbl_hal::Device;

use crate::device::{
    Owned,
    Owner,
};

/// Bits of a handle's index half given over to the owning device's tag.
const DEVICE_TAG_SHIFT: u32 = 24;
/// The part of a handle's index half that is the pool's own index.
pub(crate) const POOL_INDEX_MASK: u32 = (1 << DEVICE_TAG_SHIFT) - 1;
/// How many distinct device tags exist. Tag `0` is reserved for "nobody", so a
/// hand-made or un-stamped handle is foreign to every device.
const DEVICE_TAG_COUNT: u64 = (u32::MAX >> DEVICE_TAG_SHIFT) as u64;

/// The tag an owner with this id stamps into its handles. Never zero.
///
/// Instances take one from the same counter as devices, and the two ranges
/// deliberately overlap: a surface handle is only ever looked up in an
/// instance's surface pool and an image handle only ever in a device's image
/// pool, so a shared tag value cannot make one resolve in the other.
pub(crate) fn device_tag(id: u64) -> u32 {
    1 + (id % DEVICE_TAG_COUNT) as u32
}

/// The device tag a handle carries, or `0` if it carries none.
pub(crate) const fn handle_tag<M>(handle: Handle<M>) -> u32 {
    handle.index() >> DEVICE_TAG_SHIFT
}

/// Strips the device tag, recovering the pool's own handle.
fn untag<A, B>(handle: Handle<A>) -> Handle<B> {
    Handle::from_bits(
        (u64::from(handle.generation()) << 32) | u64::from(handle.index() & POOL_INDEX_MASK),
    )
    .unwrap_or_else(|| unreachable!("a handle's generation is never zero"))
}

/// Deterministic queue handles.
///
/// Queues are not pooled: there is exactly one for the device's lifetime and it
/// carries no state a caller can hold, so [`Device::queue`] stays a pure
/// function. The device's tag rides in the same place it does on a pooled
/// handle, because obligation 3 covers queues too — a `QueueHandle` synthesised
/// from the kind alone would carry no device identity at all, and every device
/// would accept every other device's.
pub(crate) fn queue_handle(tag: u32, kind: QueueKind) -> QueueHandle {
    Handle::from_bits((1u64 << 32) | u64::from((tag << DEVICE_TAG_SHIFT) | queue_index(kind)))
        .unwrap_or_else(|| unreachable!("generation 1 is non-zero"))
}

const fn queue_index(kind: QueueKind) -> u32 {
    match kind {
        QueueKind::Graphics => 0,
        QueueKind::Compute => 1,
        QueueKind::Transfer => 2,
    }
}

/// Stamps `owner`'s tag into a handle its pool just issued.
///
/// Every handle that crosses the seam goes through here; every handle that
/// comes back goes through [`local_handle`]. A pool index too large to carry
/// the tag gets tag `0`, which resolves nowhere — the object leaks until the
/// owner is dropped, which is far better than a handle that might resolve to
/// another owner's object. It takes more live objects of one kind than
/// [`POOL_INDEX_MASK`] admits to reach.
pub(crate) fn stamp<A, B>(owner: &impl Owner, handle: Handle<A>) -> Handle<B> {
    let index = handle.index();
    let tag = if index > POOL_INDEX_MASK {
        crcbl_core::log::error!(
            "crcbl-mtl: pool index {index} is too large to carry an owner tag; issuing a handle \
             that resolves nowhere rather than one that might resolve to another device's object"
        );
        0
    } else {
        owner.tag()
    };
    Handle::from_bits(
        (u64::from(handle.generation()) << 32) | u64::from((tag << DEVICE_TAG_SHIFT) | index),
    )
    .unwrap_or_else(|| unreachable!("a handle's generation is never zero"))
}

/// Decodes a handle for `owner`'s pools, or says why it is not one.
pub(crate) fn local_handle<E, M>(
    kind: &'static str,
    handle: Handle<M>,
    owner: &impl Owner,
) -> Result<Handle<E>, HalError> {
    let tag = handle_tag(handle);
    if tag == owner.tag() {
        return Ok(untag(handle));
    }
    // Tag zero was never issued by any device — a hand-made handle, or one
    // whose pool index overflowed the tagged range. Anything else is a real
    // handle belonging to a real, different device, which is the case
    // obligation 3 exists for.
    Err(if tag == 0 {
        HalError::invalid_handle(kind, handle)
    } else {
        HalError::ForeignObject {
            kind,
            bits: handle.to_bits(),
        }
    })
}

/// Resolves a handle against a pool and its owner.
pub(crate) fn lookup<'p, E: Owned, M>(
    pool: &'p Pool<E>,
    kind: &'static str,
    handle: Handle<M>,
    owner: &impl Owner,
) -> Result<&'p E, HalError> {
    let local = local_handle(kind, handle, owner)?;
    match pool.get(local) {
        Some(entry) if entry.owner() == owner.owner_id() => Ok(entry),
        Some(_) => Err(HalError::ForeignObject {
            kind,
            bits: handle.to_bits(),
        }),
        None => Err(HalError::invalid_handle(kind, handle)),
    }
}

/// [`lookup`], for the tables an operation has to modify — which means
/// swapchains, whose acquire cursor and outstanding drawable both move.
pub(crate) fn lookup_mut<'p, E: Owned, M>(
    pool: &'p mut Pool<E>,
    kind: &'static str,
    handle: Handle<M>,
    owner: &impl Owner,
) -> Result<&'p mut E, HalError> {
    let local = local_handle(kind, handle, owner)?;
    let owner_id = owner.owner_id();
    match pool.get(local) {
        Some(entry) if entry.owner() == owner_id => {}
        Some(_) => {
            return Err(HalError::ForeignObject {
                kind,
                bits: handle.to_bits(),
            });
        }
        None => return Err(HalError::invalid_handle(kind, handle)),
    }
    pool.get_mut(local)
        .ok_or_else(|| HalError::invalid_handle(kind, handle))
}

/// Removes a handle from `pool` and hands the entry back, but **only** if
/// `owner` owns it.
///
/// The order is the point: removing first and checking the owner afterwards
/// would already have dropped the entry, so a foreign handle that happened to
/// resolve would destroy this owner's own unrelated object.
pub(crate) fn remove_owned<E: Owned, M>(
    pool: &mut Pool<E>,
    handle: Handle<M>,
    owner: &impl Owner,
) -> Option<E> {
    let local = local_handle::<E, M>("object", handle, owner).ok()?;
    if !pool
        .get(local)
        .is_some_and(|entry| entry.owner() == owner.owner_id())
    {
        return None;
    }
    pool.remove(local)
}

/// [`remove_owned`] for the callers that only need to know whether it happened.
pub(crate) fn take_owned<E: Owned, M>(
    pool: &mut Pool<E>,
    handle: Handle<M>,
    owner: &impl Owner,
) -> bool {
    remove_owned(pool, handle, owner).is_some()
}
