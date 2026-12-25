//! Probe visibility capture and the irradiance clipmap scrolling after a point.

use super::*;

impl ForwardRenderer {
    /// Captures a visibility map for every probe, from the static geometry
    /// standing in the scene right now.
    ///
    /// The probe visibility rung: each probe records how far
    /// away the nearest surface is in every direction, and `mesh.slang`'s
    /// `probe_irradiance` then weighs each of a fragment's eight probes by
    /// whether it can *see* that fragment — so a probe on the far side of a wall
    /// contributes nothing and a room stops lighting the room next door.
    /// This crate's own `probe_capture` module is the pass, `probe_visibility`
    /// is the geometry it draws, and [`crcbl_shaders::probe_visibility`] is the
    /// format.
    ///
    /// # Call it once, after the scene's walls are placed
    ///
    /// **A description carries no instances** — [`SceneDesc`] is meshes,
    /// materials, a page and the probe rows, and the objects arrive afterwards
    /// through [`ForwardRenderer::add_instance`] — so there is nothing for a
    /// capture inside [`ForwardRenderer::with_scene`] to be about. This is the
    /// call that has the room in it, and an application makes it once its static
    /// geometry is placed.
    ///
    /// A caller that never makes it draws exactly the frame this renderer drew
    /// before the maps existed: every group names the one-texel placeholder,
    /// which no surface is further away than, and every probe keeps all of its
    /// weight.
    ///
    /// **It is a capture of geometry and not a bake of light.** Nothing about
    /// the lights is recorded, every one of them still moves, and the rows the
    /// probes carry are untouched.
    ///
    /// # What it sees, and what it does not
    ///
    /// Every instance live in the pool when it is called, at the transform it
    /// then has, rasterised from its mesh's level-0 triangles into six 90°
    /// faces per probe. Objects that move
    /// afterwards keep the occlusion they had here, which is the accepted limit
    /// this technique has everywhere it is used — a probe volume is about the
    /// walls. Recapturing after a wall moves is this call again.
    ///
    /// **The device must be idle.** The previous capture's image is released
    /// here, and a frame in flight may still be reading it.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the capture. The previous maps are kept on the failing
    /// path, so a renderer that has captured once and then failed goes on
    /// drawing with what it had.
    pub fn capture_probe_visibility(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
    ) -> Result<(), HalError> {
        let placed: Vec<crate::probe_visibility::Occluder> = self
            .instances
            .live()
            .into_iter()
            .map(|record| crate::probe_visibility::Occluder {
                mesh: record.mesh,
                transform: Mat4::from_cols_array(&record.transform),
            })
            .collect();
        let Some(uploaded) = crate::probe_capture::capture(
            device,
            queue,
            &self.probe_volume,
            &self.probe_occluders,
            &placed,
        )?
        else {
            // No probes, or nothing placed for a map to be about. Leaving the
            // placeholder bound is the honest answer, and it is what a scene
            // with no probes has always read.
            return Ok(());
        };
        // The cached groups name the view this replaces, so they go before it
        // does — a bind group outliving the image it names is a validation
        // error on every backend that checks, and a use-after-free on the ones
        // that do not.
        for slot in &mut self.primary.screen_channel_groups {
            if let Some((_, stale)) = slot.take() {
                device.destroy_bind_group(stale);
            }
        }
        if let Some(previous) = self.probe_visibility.replace(uploaded) {
            previous.destroy(device);
        }
        Ok(())
    }

    /// Re-centres the irradiance clipmap on `point` by whole probe steps, and
    /// captures the probes the step exposed.
    ///
    /// The irradiance probes' scrolling: each level moves a whole
    /// number of its own probe spacings towards `point`, so the probes that stay
    /// inside it stand exactly where they stood and go on being addressed at the
    /// rows they already had — and only the slabs the step brought in are
    /// captured. Answers how many rows that was, which is **zero for the
    /// ordinary frame**: the point has to travel half a probe spacing before the
    /// nearest whole step changes at all.
    ///
    /// [`ProbeVolume::follow`](crcbl_shaders::probe::ProbeVolume::follow) is the
    /// rule and `exposed` beside it is the invalidation; this is the two of them
    /// plus the device work they imply — the visibility maps of the exposed
    /// rows, and the position table the reflective-shadow-map gather reads.
    ///
    /// # A volume authored to cover its whole world does not move
    ///
    /// The steps are the ones that centre a level on `point`, and a caller whose
    /// volume is already the world it is in wants none of them — so a caller
    /// passes the point it wants the *centre* at rather than the camera outright
    /// when the two differ. `apps/lantern` and `apps/shard` are that case and
    /// their own modules say so.
    ///
    /// # A step stalls, and a frame that does not step costs a comparison
    ///
    /// The recapture is [`ForwardRenderer::capture_probe_visibility`]'s pass
    /// over fewer rows, and it waits on [`Device::wait_idle`] exactly as that
    /// one does — so a step drains the device before it rewrites anything and
    /// leaves it drained. That is a stall, and it is why the probe records price a step
    /// separately from a frame. A call that steps nothing returns before the
    /// wait, so the ordinary frame pays a rounding per level and per axis and
    /// nothing else.
    ///
    /// It may therefore be called from a frame loop, but **not after**
    /// [`ForwardRenderer::begin_frame`] has been called for the frame being
    /// recorded: the header it moves is the one that frame's uniform block has
    /// already been written from.
    ///
    /// A renderer that has never captured re-centres the header and captures
    /// nothing: there is no image to write slabs into, every group still names
    /// the placeholder, and the first
    /// [`ForwardRenderer::capture_probe_visibility`] covers the scrolled volume
    /// whole.
    ///
    /// # It moves the geometry and not the light
    ///
    /// What a step re-captures is the *visibility* of the probes it exposed,
    /// which is what the maps are about. The **rows** are not touched, so under
    /// [`ProbeUpdate::Authored`] a probe
    /// that a step brought in keeps the irradiance the probe that left had —
    /// authored for somewhere else. A volume that scrolls therefore wants
    /// [`ProbeUpdate::EveryFrame`], whose
    /// gather refills every row from the scene each frame and has no such gap;
    /// `docs/backlog/rendering-probe-scroll-and-capture.md` carries what an
    /// authored one would need instead.
    ///
    /// # Errors
    ///
    /// [`HalError`] from the recapture or from the position rewrite. The volume
    /// keeps the steps it had on either failing path, so a renderer that could
    /// not capture a slab does not go on drawing with rows about somewhere else.
    pub fn follow_probe_volume(
        &mut self,
        device: &dyn Device,
        queue: QueueHandle,
        point: [f32; 3],
    ) -> Result<u32, HalError> {
        let mut moved = self.probe_volume;
        let rows = moved.follow(point);
        if rows.is_empty() && moved.steps == self.probe_volume.steps {
            return Ok(0);
        }
        // **Before anything is written**, so a caller may make this call from
        // its frame loop: the layers the recapture rewrites and the position
        // table beside them are read by whatever frames are still in flight, and
        // neither is a ring. A frame that does not step never reaches this line,
        // which is what keeps the ordinary frame free of it.
        device.wait_idle()?;
        if let Some(captured) = &self.probe_visibility {
            let placed: Vec<crate::probe_visibility::Occluder> = self
                .instances
                .live()
                .into_iter()
                .map(|record| crate::probe_visibility::Occluder {
                    mesh: record.mesh,
                    transform: Mat4::from_cols_array(&record.transform),
                })
                .collect();
            crate::probe_capture::recapture(
                device,
                queue,
                &moved,
                &self.probe_occluders,
                &placed,
                &rows,
                captured.image,
            )?;
        }
        // After the capture, so a volume whose slabs could not be drawn keeps
        // the header its maps are about.
        if let Some(gather) = &self.probe_gather {
            gather.rewrite_positions(device, &moved)?;
        }
        self.probe_volume = moved;
        Ok(u32::try_from(rows.len()).unwrap_or(u32::MAX))
    }

    /// Where the irradiance clipmap stands right now — the header the frame
    /// block carries, [`ForwardRenderer::follow_probe_volume`]'s scroll
    /// included.
    #[must_use]
    pub const fn probe_volume(&self) -> crcbl_shaders::probe::ProbeVolume {
        self.probe_volume
    }
}
