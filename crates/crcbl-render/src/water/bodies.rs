//! Bodies of water the renderer draws, and the buffers each frame slot draws
//! them from.

use std::ops::Range;

use crcbl_hal::{BufferDesc, BufferHandle, BufferUsage, Device, HalError, MemoryLocation};
use crcbl_shaders::water::{MEDIUM_STRIDE, VERTEX_STRIDE, WaterMedium, WaterVertex};
use crcbl_water::{BodyError, WaterBody, surface_mesh};

/// The grid spacing every body's surface is meshed at, in metres.
///
/// One metre. At rung 1 the surface is flat and the grid's only job is to exist
/// for the rung whose waves displace it, so the spacing is what keeps a pool's
/// vertex count small; the rung that displaces vertices is the one that prices
/// a finer grid against its wavelengths.
pub const SURFACE_SPACING: f32 = 1.0;

/// The bodies a renderer draws, meshed, and the buffers each frame slot draws
/// them from.
///
/// # Uploaded per slot, when the slot comes round
///
/// [`WaterBodies::set`] meshes and stores; it does not touch the device. Each
/// frame slot's buffers are brought up to date by
/// [`WaterBodies::begin_frame`] for that slot, which runs when the frame that
/// last used the slot has finished — the ring's guarantee, and the reason every
/// per-frame block in this crate is a ring. Writing every slot at the moment a
/// caller replaced the bodies would rewrite, or destroy, buffers a submitted
/// frame is still reading.
#[derive(Debug)]
pub struct WaterBodies {
    /// The bodies as the caller set them.
    bodies: Vec<WaterBody>,
    /// Every body's grid, packed as `water.slang`'s `WaterVertex` rows.
    pub(super) vertices: Vec<u8>,
    /// Every body's triangles, as absolute indices into [`Self::vertices`].
    pub(super) indices: Vec<u32>,
    /// One `WaterMedium` row per body, in body order.
    pub(super) media: Vec<u8>,
    /// Each body's range of [`Self::indices`], in body order.
    pub(super) draws: Vec<Range<u32>>,
    /// Bumped by every [`WaterBodies::set`], so a slot knows it is stale.
    pub(super) revision: u64,
    /// `[frame]`: what each slot's buffers hold.
    slots: Vec<Slot>,
}

/// One frame slot's buffers, what they hold, and the revision it was written
/// at.
#[derive(Debug, Default)]
struct Slot {
    /// The revision the slot holds; zero before its first frame, which no
    /// [`WaterBodies::set`] leaves the revision at.
    revision: u64,
    buffers: Option<SlotBuffers>,
    /// Each body's range of the slot's index buffer, **as uploaded** — empty
    /// for a slot whose revision has no water. A frame draws these rather than
    /// the latest set's, so bodies replaced between a frame's start and its
    /// passes cannot draw ranges the slot's buffers do not hold.
    draws: Vec<Range<u32>>,
}

/// One frame slot's three buffers and the bytes each can hold.
#[derive(Clone, Copy, Debug)]
struct SlotBuffers {
    vertices: BufferHandle,
    indices: BufferHandle,
    media: BufferHandle,
    capacity: [u64; 3],
}

/// What one frame draws: the slot's buffers and each body's index range.
#[derive(Clone, Debug)]
pub struct WaterFrame {
    pub vertices: BufferHandle,
    pub indices: BufferHandle,
    pub media: BufferHandle,
    pub draws: Vec<Range<u32>>,
}

impl WaterBodies {
    /// No bodies, and `frames` slots with no buffers.
    pub fn new(frames: usize) -> Self {
        Self {
            bodies: Vec::new(),
            vertices: Vec::new(),
            indices: Vec::new(),
            media: Vec::new(),
            draws: Vec::new(),
            revision: 0,
            slots: (0..frames).map(|_| Slot::default()).collect(),
        }
    }

    /// Meshes `bodies` and replaces what this draws with them.
    ///
    /// **All or nothing**: every body is meshed before anything is replaced, so
    /// a body that fails leaves the previous set drawing.
    ///
    /// # Errors
    ///
    /// The first body's [`BodyError`] that [`surface_mesh`] refuses, or
    /// [`BodyError::TooManyVertices`] when the bodies together outgrow a `u32`
    /// index.
    pub fn set(&mut self, bodies: &[WaterBody]) -> Result<(), BodyError> {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        let mut media = Vec::with_capacity(bodies.len() * MEDIUM_STRIDE);
        let mut draws = Vec::with_capacity(bodies.len());
        for (body_index, body) in bodies.iter().enumerate() {
            let mesh = surface_mesh(body, SURFACE_SPACING)?;
            let base = index_of(vertices.len() / VERTEX_STRIDE)?;
            let body_row = index_of(body_index)?;
            for position in mesh.positions {
                vertices.extend_from_slice(
                    &WaterVertex {
                        position,
                        body: body_row,
                    }
                    .to_bytes(),
                );
            }
            let first = index_of(indices.len())?;
            for index in mesh.indices {
                indices.push(base.checked_add(index).ok_or(BodyError::TooManyVertices)?);
            }
            draws.push(first..index_of(indices.len())?);
            media.extend_from_slice(
                &WaterMedium {
                    absorption: body.medium.absorption,
                    scattering: body.medium.scattering,
                }
                .to_bytes(),
            );
        }
        self.bodies = bodies.to_vec();
        self.vertices = vertices;
        self.indices = indices;
        self.media = media;
        // A body whose mesh came out empty draws nothing, and a frame of only
        // those is a frame with no water.
        draws.retain(|range| !range.is_empty());
        self.draws = draws;
        self.revision += 1;
        Ok(())
    }

    /// The bodies as they were last set.
    pub fn bodies(&self) -> &[WaterBody] {
        &self.bodies
    }

    /// Brings `frame`'s buffers up to the bodies last set, if they are behind.
    ///
    /// A buffer that still fits is written in place; one that does not is
    /// replaced, creating the new one before destroying the old so a failure
    /// leaves no destroyed handle behind.
    ///
    /// # Errors
    ///
    /// [`HalError`] from a buffer creation or a mapped write.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    pub fn begin_frame(&mut self, device: &dyn Device, frame: usize) -> Result<(), HalError> {
        let slot = &mut self.slots[frame];
        if slot.revision == self.revision {
            return Ok(());
        }
        if self.draws.is_empty() {
            // No water at this revision: the slot draws nothing, and keeps its
            // buffers for the next set that has some.
            slot.draws.clear();
            slot.revision = self.revision;
            return Ok(());
        }
        let index_bytes: Vec<u8> = self
            .indices
            .iter()
            .flat_map(|index| index.to_le_bytes())
            .collect();
        let wanted = [
            self.vertices.len() as u64,
            index_bytes.len() as u64,
            self.media.len() as u64,
        ];
        let buffers = match slot.buffers {
            Some(buffers)
                if buffers
                    .capacity
                    .iter()
                    .zip(wanted)
                    .all(|(have, want)| *have >= want) =>
            {
                buffers
            }
            existing => {
                let created = SlotBuffers::create(device, wanted)?;
                if let Some(old) = existing {
                    old.destroy(device);
                }
                slot.buffers = Some(created);
                created
            }
        };
        device.write_buffer(buffers.vertices, 0, &self.vertices)?;
        device.write_buffer(buffers.indices, 0, &index_bytes)?;
        device.write_buffer(buffers.media, 0, &self.media)?;
        // Committed only after every write succeeded, on `crate::ui_pass`'s
        // terms: ranges ahead of their bytes are a draw reading past what was
        // written.
        slot.draws.clone_from(&self.draws);
        slot.revision = self.revision;
        Ok(())
    }

    /// Whether `frame` draws any water — [`WaterBodies::frame`]'s answer
    /// without copying its draws.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    pub fn has_water(&self, frame: usize) -> bool {
        let slot = &self.slots[frame];
        !slot.draws.is_empty() && slot.buffers.is_some()
    }

    /// What `frame` draws, or `None` for a frame with no water.
    ///
    /// # Panics
    ///
    /// If `frame` is not a slot this was built with.
    pub fn frame(&self, frame: usize) -> Option<WaterFrame> {
        let slot = &self.slots[frame];
        if slot.draws.is_empty() {
            return None;
        }
        let buffers = slot.buffers?;
        Some(WaterFrame {
            vertices: buffers.vertices,
            indices: buffers.indices,
            media: buffers.media,
            draws: slot.draws.clone(),
        })
    }

    /// Releases every slot's buffers. The device must be idle.
    pub fn destroy(self, device: &dyn Device) {
        for buffers in self.slots.into_iter().filter_map(|slot| slot.buffers) {
            buffers.destroy(device);
        }
    }
}

impl SlotBuffers {
    /// Three host-visible buffers of the `capacity` bytes each asks for.
    ///
    /// **Nothing is left behind on failure**: a buffer created before one that
    /// fails is destroyed here, so the caller's slot keeps what it had.
    fn create(device: &dyn Device, capacity: [u64; 3]) -> Result<Self, HalError> {
        let descs = [
            ("water vertices", BufferUsage::STORAGE),
            ("water indices", BufferUsage::INDEX),
            ("water media", BufferUsage::STORAGE),
        ];
        let mut created = Vec::with_capacity(descs.len());
        for ((label, usage), size) in descs.into_iter().zip(capacity) {
            match device.create_buffer(&BufferDesc {
                label: Some(label),
                size,
                usage,
                memory: MemoryLocation::HostUpload,
            }) {
                Ok(buffer) => created.push(buffer),
                Err(error) => {
                    for buffer in created {
                        device.destroy_buffer(buffer);
                    }
                    return Err(error);
                }
            }
        }
        Ok(Self {
            vertices: created[0],
            indices: created[1],
            media: created[2],
            capacity,
        })
    }

    fn destroy(self, device: &dyn Device) {
        device.destroy_buffer(self.vertices);
        device.destroy_buffer(self.indices);
        device.destroy_buffer(self.media);
    }
}

/// `value` as a `u32` index, or [`BodyError::TooManyVertices`] for a set of
/// bodies whose meshes together outgrow one.
fn index_of(value: usize) -> Result<u32, BodyError> {
    u32::try_from(value).map_err(|_| BodyError::TooManyVertices)
}
