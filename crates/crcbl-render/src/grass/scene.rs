//! Scene-owned grass resources: the resident field buffers, wind layers and
//! retirement list.

use crcbl_hal::{
    BufferDesc, BufferHandle, BufferUsage, Device, Format, HalError, ImageViewType, MemoryLocation,
};
use crcbl_shaders::grass::{FIELD_BLOCK_BYTES, GenParams, SLOT_ARGS_BYTES, TILE_BYTES, Tile};

use crate::texture::{
    PendingUpload, UploadBatch, UploadedTexture, upload_texture, upload_texture_mip_layers,
};

use super::{
    CALM_DIRECTION, CALM_INTENSITY, GrassBuffers, GrassField, GrassFrame, SetError, TILE_STRIDE,
    WindLayer, WindLayerError, WindLayers, card, gen_params_of, shell,
};

/// The field a renderer draws, its device resources, and the ones a replaced
/// field left behind.
#[derive(Debug)]
pub struct GrassScene {
    field: Option<GrassField>,
    live: Option<Resident>,
    pub(super) wind: Wind,
    /// What a replaced field or layer left, and the frame count it was replaced
    /// at.
    ///
    /// **Not destroyed where it was replaced**: a frame already submitted is
    /// still reading those handles, and a caller replacing a field mid-flight is
    /// the ordinary case rather than a mistake. [`GrassScene::begin_frame`]
    /// releases what is older than the ring.
    pub(super) retired: Vec<(u64, Retired)>,
    /// Frames begun, which is what a retirement is aged against.
    frames: u64,
    /// How many frames a retirement waits, which is the ring's depth.
    depth: u64,
}
/// A field's device resources.
#[derive(Debug)]
pub(super) struct Resident {
    instances: BufferHandle,
    cells: BufferHandle,
    args: BufferHandle,
    blades: BufferHandle,
    tiles: BufferHandle,
    field_block: BufferHandle,
    ground: UploadedTexture,
    cover: UploadedTexture,
    card: UploadedTexture,
    slots: u32,
    shells: bool,
    fins: bool,
    mesh_blades: bool,
    generation: GenParams,
}
/// The field's three textures, uploaded together so a failure can release the
/// ones already made.
#[derive(Clone, Copy, Debug)]
struct FieldImages {
    ground: UploadedTexture,
    cover: UploadedTexture,
    card: UploadedTexture,
}
/// The two wind layers, and whether a caller set them.
#[derive(Debug)]
pub(super) struct Wind {
    direction: UploadedTexture,
    pub(super) intensity: UploadedTexture,
}
/// Anything waiting for the ring to come round before it is released.
#[derive(Debug)]
pub(super) enum Retired {
    Field(Box<Resident>),
    Wind(Box<Wind>),
}
impl GrassScene {
    /// No field, and the calm placeholder layers, recorded into `uploads` —
    /// so no frame may sample them until that batch has been submitted.
    ///
    /// # Errors
    ///
    /// [`HalError`] from recording the calm layers.
    pub fn new(
        device: &dyn Device,
        uploads: &mut UploadBatch<'_>,
        frames: usize,
    ) -> Result<Self, HalError> {
        Ok(Self {
            field: None,
            live: None,
            wind: Wind::calm(device, uploads)?,
            retired: Vec::new(),
            frames: 0,
            depth: frames as u64,
        })
    }

    /// The field as it was last set.
    pub fn field(&self) -> Option<&GrassField> {
        self.field.as_ref()
    }

    /// Replaces the field, uploading everything a dispatch and a draw read.
    ///
    /// **All or nothing**: the new resources are built before the old ones are
    /// let go, so a field that fails leaves the previous one drawing.
    ///
    /// # Errors
    ///
    /// [`SetError::Field`] for a description the field itself refuses, and
    /// [`SetError::Hal`] for a seam call that failed.
    pub fn set(
        &mut self,
        device: &dyn Device,
        queue: crcbl_hal::QueueHandle,
        field: Option<&GrassField>,
    ) -> Result<(), SetError> {
        let resident = match field {
            Some(field) => Some(Resident::upload(device, queue, field)?),
            None => None,
        };
        if let Some(old) = self.live.take() {
            self.retired
                .push((self.frames, Retired::Field(Box::new(old))));
        }
        self.live = resident;
        self.field = field.cloned();
        Ok(())
    }

    /// Replaces the two wind layers; [`None`] restores the calm placeholder.
    ///
    /// Both layers go up in one batch submitted to `queue` **without a wait**,
    /// and the returned [`PendingUpload`] is the caller's to retire: the next
    /// frame samples them later on the same queue, which is all the ordering
    /// they need, so `queue` must be the one frames are submitted to.
    ///
    /// # Errors
    ///
    /// [`WindLayerError`] for a layer that is not four bytes a texel, or a seam
    /// call that failed. Nothing is pending and nothing is replaced then.
    pub fn set_wind_layers(
        &mut self,
        device: &dyn Device,
        queue: crcbl_hal::QueueHandle,
        layers: Option<&WindLayers>,
    ) -> Result<PendingUpload, WindLayerError> {
        let mut uploads = UploadBatch::new(device, queue, "wind");
        let wind = match layers {
            Some(layers) => Wind::upload(device, &mut uploads, layers)?,
            None => Wind::calm(device, &mut uploads)?,
        };
        let pending = match uploads.submit_deferred() {
            Ok(pending) => pending,
            Err(error) => {
                wind.destroy(device);
                return Err(error.into());
            }
        };
        let old = core::mem::replace(&mut self.wind, wind);
        self.retired
            .push((self.frames, Retired::Wind(Box::new(old))));
        Ok(pending)
    }

    /// Ages the retirement list and releases whatever the ring has passed.
    pub fn begin_frame(&mut self, device: &dyn Device) {
        self.frames += 1;
        let depth = self.depth;
        let now = self.frames;
        let mut kept = Vec::new();
        for (at, retired) in self.retired.drain(..) {
            if now.saturating_sub(at) > depth {
                match retired {
                    Retired::Field(resident) => resident.destroy(device),
                    Retired::Wind(wind) => wind.destroy(device),
                }
            } else {
                kept.push((at, retired));
            }
        }
        self.retired = kept;
    }

    /// The two buffers a dispatch writes, or [`None`] for a renderer with no
    /// field.
    pub fn buffers(&self) -> Option<GrassBuffers> {
        let live = self.live.as_ref()?;
        Some(GrassBuffers {
            instances: live.instances,
            cells: live.cells,
            args: live.args,
            slots: live.slots,
        })
    }

    /// What a frame draws, or [`None`] for a renderer with no field.
    pub fn frame(&self) -> Option<GrassFrame> {
        let live = self.live.as_ref()?;
        Some(GrassFrame {
            instances: live.instances,
            cells: live.cells,
            args: live.args,
            blades: live.blades,
            tiles: live.tiles,
            field_block: live.field_block,
            ground: live.ground.view,
            cover: live.cover.view,
            card: live.card.view,
            wind_direction: self.wind.direction.view,
            wind_intensity: self.wind.intensity.view,
            slots: live.slots,
            shells: live.shells,
            fins: live.fins,
            mesh_blades: live.mesh_blades,
            generation: live.generation,
        })
    }

    /// Releases everything, retirements included. The device must be idle.
    pub fn destroy(self, device: &dyn Device) {
        for (_, retired) in self.retired {
            match retired {
                Retired::Field(resident) => resident.destroy(device),
                Retired::Wind(wind) => wind.destroy(device),
            }
        }
        if let Some(live) = self.live {
            live.destroy(device);
        }
        self.wind.destroy(device);
    }
}
impl FieldImages {
    /// Uploads the field's three textures, releasing the ones already made if a
    /// later upload fails.
    fn upload(
        device: &dyn Device,
        queue: crcbl_hal::QueueHandle,
        field: &GrassField,
    ) -> Result<Self, SetError> {
        let ground = field.ground();
        let cover = field.cover();
        let ground_image = upload_texture(
            device,
            queue,
            "grass ground",
            Format::R32Float,
            ground.texels[0],
            ground.texels[1],
            &ground.to_bytes(),
        )?;
        let cover_image = match upload_texture(
            device,
            queue,
            "grass cover",
            Format::Rgba8Unorm,
            cover.texels[0],
            cover.texels[1],
            &cover.to_bytes(),
        ) {
            Ok(image) => image,
            Err(error) => {
                ground_image.destroy(device);
                return Err(error.into());
            }
        };
        let chain = card::coverage_chain(&card::blade_mask(card::CARD_EXTENT), card::CARD_EXTENT);
        let levels: Vec<&[u8]> = chain.iter().map(Vec::as_slice).collect();
        let card_image = match upload_texture_mip_layers(
            device,
            queue,
            "grass card",
            Format::R8Unorm,
            card::CARD_EXTENT,
            card::CARD_EXTENT,
            &[&levels],
        ) {
            Ok(image) => image,
            Err(error) => {
                cover_image.destroy(device);
                ground_image.destroy(device);
                return Err(error.into());
            }
        };
        Ok(Self {
            ground: ground_image,
            cover: cover_image,
            card: card_image,
        })
    }

    fn destroy(&self, device: &dyn Device) {
        self.card.destroy(device);
        self.cover.destroy(device);
        self.ground.destroy(device);
    }
}
impl Resident {
    /// Uploads everything `field` needs, releasing anything already created if a
    /// later step fails.
    fn upload(
        device: &dyn Device,
        queue: crcbl_hal::QueueHandle,
        field: &GrassField,
    ) -> Result<Self, SetError> {
        let images = FieldImages::upload(device, queue, field)?;

        let slots = field.slots();
        let descs = [
            (
                "grass instances",
                field.instance_bytes(),
                BufferUsage::STORAGE | BufferUsage::TRANSFER_SRC,
                MemoryLocation::DeviceLocal,
            ),
            (
                "grass draw args",
                u64::from(slots) * SLOT_ARGS_BYTES as u64,
                BufferUsage::STORAGE | BufferUsage::INDIRECT | BufferUsage::TRANSFER_SRC,
                MemoryLocation::DeviceLocal,
            ),
            (
                "grass blades",
                field.blade_bytes(),
                BufferUsage::STORAGE,
                MemoryLocation::HostUpload,
            ),
            (
                "grass tiles",
                u64::from(slots) * u64::from(TILE_STRIDE),
                BufferUsage::UNIFORM,
                MemoryLocation::HostUpload,
            ),
            // **One row per cell, whatever the looks**: a cell is written here
            // for a card row as for a shell or a blade row — see this module's
            // header for what that buys.
            (
                "grass cells",
                field.cell_bytes(),
                BufferUsage::STORAGE | BufferUsage::TRANSFER_SRC,
                MemoryLocation::DeviceLocal,
            ),
            (
                "grass field",
                FIELD_BLOCK_BYTES as u64,
                BufferUsage::UNIFORM,
                MemoryLocation::HostUpload,
            ),
        ];
        let mut created: Vec<BufferHandle> = Vec::with_capacity(descs.len());
        for (label, size, usage, memory) in descs {
            match device.create_buffer(&BufferDesc {
                label: Some(label),
                size,
                usage,
                memory,
            }) {
                Ok(buffer) => created.push(buffer),
                Err(error) => {
                    for buffer in created {
                        device.destroy_buffer(buffer);
                    }
                    images.destroy(device);
                    return Err(error.into());
                }
            }
        }
        let resident = Self {
            instances: created[0],
            args: created[1],
            blades: created[2],
            tiles: created[3],
            cells: created[4],
            field_block: created[5],
            ground: images.ground,
            cover: images.cover,
            card: images.card,
            slots,
            shells: field.draws_shells(),
            fins: field.shells().fins,
            mesh_blades: field.draws_blades(),
            generation: gen_params_of(field),
        };
        if let Err(error) = resident.write_static(device, field) {
            resident.destroy(device);
            return Err(error.into());
        }
        Ok(resident)
    }

    /// The three blocks a field fixes for its whole life: the blade table, one
    /// row per tile and the field block.
    ///
    /// **Written once here rather than per frame**, and that is what makes a
    /// field replacement safe without a ring: nothing rewrites a buffer a
    /// submitted frame is reading, because a new field is new buffers and the
    /// old ones are retired whole.
    fn write_static(&self, device: &dyn Device, field: &GrassField) -> Result<(), HalError> {
        let blades: Vec<u8> = field
            .blades()
            .iter()
            .flat_map(|blade| blade.row().to_bytes())
            .collect();
        device.write_buffer(self.blades, 0, &blades)?;

        let mut tiles = vec![0u8; self.slots as usize * TILE_STRIDE as usize];
        for slot in 0..self.slots {
            let [x, z] = field.tile_origin(slot);
            let block = Tile {
                tile: [x, z, field.tile_size(), 0.0],
                slot: [slot, slot % field.tiles()[0], slot / field.tiles()[0], 0],
            };
            let at = slot as usize * TILE_STRIDE as usize;
            tiles[at..at + TILE_BYTES].copy_from_slice(&block.to_bytes());
        }
        device.write_buffer(self.tiles, 0, &tiles)?;
        device.write_buffer(
            self.field_block,
            0,
            &shell::field_block_of(field).to_bytes(),
        )
    }

    fn destroy(&self, device: &dyn Device) {
        for buffer in [
            self.instances,
            self.cells,
            self.args,
            self.blades,
            self.tiles,
            self.field_block,
        ] {
            device.destroy_buffer(buffer);
        }
        self.card.destroy(device);
        self.cover.destroy(device);
        self.ground.destroy(device);
    }
}
impl Wind {
    /// The one-texel calm layers, recorded into `uploads`. A failure destroys
    /// the layer already added and so abandons the batch.
    fn calm(device: &dyn Device, uploads: &mut UploadBatch<'_>) -> Result<Self, HalError> {
        let mut one = |label, texel: [u8; 4]| {
            uploads.texture(
                label,
                Format::Rgba8Unorm,
                (1, 1),
                &[&[&texel]],
                ImageViewType::D2,
            )
        };
        let direction = one("wind direction", CALM_DIRECTION)?;
        match one("wind intensity", CALM_INTENSITY) {
            Ok(intensity) => Ok(Self {
                direction,
                intensity,
            }),
            Err(error) => {
                uploads.abandon();
                direction.destroy(device);
                Err(error)
            }
        }
    }

    /// The authored layers, recorded into `uploads` after both are checked.
    /// A failure destroys the layer already added and so abandons the batch,
    /// on [`Wind::calm`]'s terms.
    fn upload(
        device: &dyn Device,
        uploads: &mut UploadBatch<'_>,
        layers: &WindLayers,
    ) -> Result<Self, WindLayerError> {
        layers.direction.check()?;
        layers.intensity.check()?;
        let mut one = |label, layer: &WindLayer| {
            uploads.texture(
                label,
                Format::Rgba8Unorm,
                (layer.texels[0], layer.texels[1]),
                &[&[&layer.rgba8]],
                ImageViewType::D2,
            )
        };
        let direction = one("wind direction", &layers.direction)?;
        match one("wind intensity", &layers.intensity) {
            Ok(intensity) => Ok(Self {
                direction,
                intensity,
            }),
            Err(error) => {
                uploads.abandon();
                direction.destroy(device);
                Err(error.into())
            }
        }
    }

    fn destroy(&self, device: &dyn Device) {
        self.intensity.destroy(device);
        self.direction.destroy(device);
    }
}
