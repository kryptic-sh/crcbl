//! The frame itself: acquiring an image, submitting and presenting it,
//! retiring submitted buffers, resizing and reconfiguring.

use super::*;

impl Presenter {
    /// Asks the shell for a [`FrameReady`](ShellEvent::FrameReady) for this
    /// presenter's window, to pace the frame about to be presented.
    ///
    /// Call it after [`acquire`](Self::acquire) hands over a frame and before
    /// [`submit_and_present`](Self::submit_and_present): on Wayland the
    /// request is surface state that rides the present's commit, and a
    /// request made after the present waits for a commit that may never come.
    /// Once that present has reached the swapchain, `acquire` hands over no
    /// frame until [`observe`](Self::observe) has seen the answer — see the
    /// [module docs](super) for the whole loop.
    ///
    /// A presenter whose caller never calls this paces exactly as before.
    /// One with no window behind it
    /// ([`request_open_offscreen`](Self::request_open_offscreen)) has nothing
    /// to ask for, and this does nothing; nor does one on the null backend
    /// presenting to a real window, whose presents commit nothing that could
    /// carry the request, so the answer would never come.
    ///
    /// # Errors
    ///
    /// [`ShellError::InvalidWindow`] if the window has gone away; the gate is
    /// left as it was, so a window that is gone never holds it shut.
    pub fn request_frame<S: Shell + ?Sized>(&mut self, shell: &mut S) -> Result<(), ShellError> {
        let Some(window) = self.window.filter(|_| self.answers_requests) else {
            return Ok(());
        };
        shell.request_frame(window)?;
        self.frame = self.frame.requested();
        Ok(())
    }

    /// Reads one shell event for what it says about this presenter's frame
    /// request: the [`FrameReady`](ShellEvent::FrameReady) that answers it,
    /// or the [`WindowDestroyed`](ShellEvent::WindowDestroyed) after which no
    /// answer will come. Either lets [`acquire`](Self::acquire) hand over
    /// frames again; every other event, and either one for another window,
    /// changes nothing.
    ///
    /// Hand it every event [`Shell::pump`] delivers. A caller that requests
    /// frames and does not feed this waits for an answer that never arrives,
    /// on every backend alike — see [`frame_due`](Self::frame_due).
    pub fn observe(&mut self, event: &ShellEvent) {
        if let ShellEvent::FrameReady { window } | ShellEvent::WindowDestroyed { window } = event
            && self.window == Some(*window)
        {
            self.frame = FrameGate::Open;
        }
    }

    /// Whether [`acquire`](Self::acquire) would hand over a frame, as far as
    /// frame pacing goes: `false` from a present that carried a
    /// [`request_frame`](Self::request_frame) until [`observe`](Self::observe)
    /// sees its answer.
    ///
    /// A loop with nothing else to do waits for the shell's next event while
    /// this is `false` — [`Shell::wait_events`] — rather than spinning; the
    /// answer is an event, so it wakes the wait.
    ///
    /// # The same gate on every backend
    ///
    /// Where [`ShellCaps::FRAME_CALLBACK`](crcbl_shell::ShellCaps::FRAME_CALLBACK)
    /// is set the compositor answers, and holds the answer back while nothing
    /// of the window is shown — an output it turned off, where a FIFO present
    /// could block forever. Elsewhere the answer comes at the next pump. The
    /// gate does not read the capability: a loop that pumps once a frame
    /// presents every frame where the cap is clear, as it did without the
    /// gate, and one code path means a caller that forgets
    /// [`observe`](Self::observe) stops at its second frame on every backend
    /// and in every headless test, not only on Wayland. What it changes there
    /// is that two presents need a pump between them.
    #[must_use]
    pub const fn frame_due(&self) -> bool {
        self.frame.is_due()
    }

    /// Acquires the next swapchain image, or says why not.
    ///
    /// `Ok(None)` means skip this frame and try the next one, for one of two
    /// reasons: the swapchain was out of date and has been reconfigured, or
    /// the last present carried a [`request_frame`](Self::request_frame) whose
    /// answer [`observe`](Self::observe) has not seen yet
    /// ([`frame_due`](Self::frame_due) is `false`). The second touches no
    /// device: an acquire is where a FIFO swapchain on an output that is off
    /// blocks.
    ///
    /// # Errors
    ///
    /// [`PresentError`] for anything except a swapchain that has merely gone
    /// out of date, which is handled here.
    pub fn acquire(&mut self) -> Result<Option<AcquiredFrame>, PresentError> {
        if !self.frame.is_due() {
            return Ok(None);
        }

        // Before anything else, because an error the device reported out of
        // band is a reason not to record another frame. On a backend that
        // reports every failure through its return values this is `None` every
        // time; on WebGPU it is the *only* way a failed pipeline is ever heard
        // from, and until this call existed the answer was a black canvas over
        // a game that reported itself as playing. Start of the frame rather
        // than end of the last one so that failures during start-up — where
        // every pipeline is built — are caught by the first frame.
        if let Some(message) = self.device.take_error() {
            return Err(PresentError::Hal(HalError::Backend(message)));
        }

        // The two blocking calls, and only those, under one span: this is where
        // a frame waits for the display rather than for the CPU, and
        // `crcbl::perf::frame_cpu_time` subtracts it. The reconfigure the match
        // below can run is deliberately outside — it is work, not waiting.
        let next = {
            let _waiting = crcbl_core::trace::span(PRESENT_WAIT_SPAN);

            // Closed-loop pacing, before an image is taken and before any work is
            // recorded: this is the point in a frame where the CPU can be held back
            // without holding anything else up. A device without present feedback
            // answers immediately, which is why there is no branch here on which
            // backend is underneath.
            if let Some(present_id) = Self::present_to_wait_for(
                self.submitted,
                self.effective_pacing,
                self.frames_in_flight,
            ) {
                match self.device.wait_until_presented(
                    self.swapchain,
                    present_id,
                    PRESENT_WAIT_TIMEOUT,
                ) {
                    Ok(()) => {}
                    // The display did not get to it in time. Render anyway: a
                    // frame skipped because the *last* one was slow is two frames
                    // lost instead of one, and the next wait catches up.
                    Err(SurfaceError::Timeout) => {
                        log::debug!(
                            "hal: present {present_id} was still not up after a whole timeout"
                        );
                    }
                    // Not reported here: the acquire below reports it too, through
                    // the arm that already reconfigures and skips the frame.
                    Err(SurfaceError::OutOfDate) => {}
                    Err(error) => return Err(error.into()),
                }
            }

            self.device.acquire_next_frame(self.swapchain)
        };

        let acquired = match next {
            Ok(frame) => frame,
            // Expected traffic after a resize, per the seam's docs: reconfigure
            // and let the next frame have the image.
            Err(SurfaceError::OutOfDate) => {
                self.reconfigure()?;
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };

        // Obligation 3: the answer, not the request.
        if acquired.extent != self.configured_extent {
            log::debug!(
                "hal: swapchain configured at {:?} (the shell asked for {:?})",
                acquired.extent,
                self.config.extent
            );
            self.configured_extent = acquired.extent;
            // Track the answer in `config` too. `resize` early-returns when the
            // requested extent already matches `config.extent`, so leaving
            // `config` holding the size the shell asked for made a resize back
            // to the compositor's chosen size look like a change and triggered
            // a reconfigure that changed nothing.
            self.config.extent = acquired.extent;
        }
        Ok(Some(acquired))
    }

    /// Submits `command_buffer` for `acquired`, presents it, and retires the
    /// oldest command buffer once its submission has completed.
    ///
    /// The window's [`Shell::present_hook`], if it has one, is told just
    /// before the present that a frame of [`AcquiredFrame::extent`] is
    /// coming, and after it whether the present went through. Present on the
    /// thread that runs the window's shell, as the hook requires: on Wayland a
    /// present from another thread loses the window its frame-matched sizes.
    ///
    /// `command_buffer` is the presenter's from this call on, whatever it
    /// returns: a failed submit destroys it.
    ///
    /// # Errors
    ///
    /// [`PresentError`] if the submit, the present or the retire failed. A
    /// present that reports the swapchain out of date is not an error: it
    /// reconfigures and reports [`FrameOutcome::Reconfigured`].
    pub fn submit_and_present(
        &mut self,
        acquired: &AcquiredFrame,
        command_buffer: CommandBufferHandle,
    ) -> Result<FrameOutcome, PresentError> {
        self.submit_and_present_with(acquired, command_buffer, &[], |_, _| Ok(()))
    }

    /// [`submit_and_present`](Self::submit_and_present), with `also` submitted
    /// in the same batch after `command_buffer`, and `after_present` run once
    /// the present has answered.
    ///
    /// What a caller that copies the presented image out uses — the engine's
    /// `--screenshot`: the copy has to ride in the *same* batch as the frame
    /// that drew it, because submission order is what puts the copy's barrier
    /// after the frame's last pass, and a second submit would be a second batch
    /// with nothing ordering it against the first. `also` is the caller's to
    /// destroy, after a failed submit too; `command_buffer` is the presenter's
    /// from this call on, and joins the ring of frames in flight or, where the
    /// submit fails, is destroyed.
    ///
    /// `after_present` is handed the device and what the present did:
    ///
    /// - [`FrameOutcome::Presented`] after the frame reached the swapchain and
    ///   the pacing settled against it, and before a suboptimal swapchain is
    ///   rebuilt — the image `also` read is still the one that was presented.
    /// - [`FrameOutcome::Reconfigured`] when the present reported the swapchain
    ///   out of date, before it is rebuilt.
    ///
    /// An error from `after_present` ends the call with it, and nothing after
    /// that point runs.
    ///
    /// # Errors
    ///
    /// [`PresentError`] on everything
    /// [`submit_and_present`](Self::submit_and_present) reports it for,
    /// converted into `E`, and whatever `after_present` returns.
    pub fn submit_and_present_with<E: From<PresentError>>(
        &mut self,
        acquired: &AcquiredFrame,
        command_buffer: CommandBufferHandle,
        also: &[CommandBufferHandle],
        after_present: impl FnOnce(&dyn Device, FrameOutcome) -> Result<(), E>,
    ) -> Result<FrameOutcome, E> {
        self.submitted += 1;
        let value = self.submitted;

        self.waits.clear();
        self.waits
            .extend(acquired.acquire_semaphore.map(|semaphore| SemaphoreWait {
                semaphore,
                value: 0,
            }));
        self.signals.clear();
        self.signals
            .extend(acquired.present_semaphore.map(|semaphore| SemaphoreSignal {
                semaphore,
                value: 0,
            }));
        // A timeline value is monotonic, so the frame number *is* the value and
        // no rotation is needed.
        self.signals.extend(
            self.timeline
                .map(|semaphore| SemaphoreSignal { semaphore, value }),
        );

        // The frame's own command buffer first and whatever rides with it
        // after, in one batch: submission order is what orders them.
        self.batch.clear();
        self.batch.push(command_buffer);
        self.batch.extend_from_slice(also);

        let submitted = self.device.submit(
            self.queue,
            &SubmitInfo {
                command_buffers: &self.batch,
                waits: &self.waits,
                signals: &self.signals,
            },
        );
        if let Err(error) = submitted {
            // Nothing else will ever name it, and `Device::submit` leaves a
            // refused batch free to destroy.
            self.device.destroy_command_buffer(command_buffer);
            return Err(PresentError::from(error).into());
        }
        self.in_flight.push_back((value, command_buffer));
        // One frame left executing, not the whole ring: the next frame records
        // into the per-frame ring slot this wait frees, and the ring is
        // `frames_in_flight` deep. Keeping the whole ring in flight let the
        // next frame write the slot the oldest was still reading — hidden by
        // the present wait in a window, and a live race offscreen and under
        // `Pacing::Off`, where nothing else holds the CPU back.
        self.retire_to(self.frames_in_flight - 1)?;

        // Immediately before the present: whatever the shell sends for this
        // frame has to be on the wire ahead of the commit the present makes.
        if let Some(hook) = &self.present_hook {
            hook.will_present(PhysicalSize::new(acquired.extent.0, acquired.extent.1));
        }
        match self.device.present(
            self.queue,
            &PresentInfo {
                swapchain: self.swapchain,
                waits: acquired.present_semaphore.as_slice(),
                // The submission counter, not a second one: it is monotonic
                // already, and a frame's present and its timeline value being
                // the same number is what lets `acquire` ask about a frame by
                // the only id it has.
                present_id: Some(value),
            },
        ) {
            Ok(()) => {}
            // **Present is the usual place a resize is noticed**, not acquire.
            Err(SurfaceError::OutOfDate) => {
                if let Some(hook) = &self.present_hook {
                    hook.present_failed();
                }
                after_present(self.device.as_ref(), FrameOutcome::Reconfigured)?;
                self.reconfigure()?;
                return Ok(FrameOutcome::Reconfigured);
            }
            Err(error) => {
                if let Some(hook) = &self.present_hook {
                    hook.present_failed();
                }
                return Err(PresentError::from(error).into());
            }
        }

        // The present committed, so a request made for this frame is now owed
        // an answer, and the next frame waits for it.
        self.frame = self.frame.presented();
        if let Some(hook) = &self.present_hook {
            hook.presented();
        }

        // After the present, never before it — and after *this* present rather
        // than at the top of the next frame, because the whole question is what
        // the display did with a frame it has been given.
        self.settle_pacing()?;

        after_present(self.device.as_ref(), FrameOutcome::Presented)?;

        if acquired.suboptimal {
            log::debug!("hal: swapchain suboptimal; reconfiguring after present");
            self.reconfigure()?;
        }
        Ok(FrameOutcome::Presented)
    }

    /// [`submit_and_present`](Self::submit_and_present), then the presented
    /// image's pixels, read back.
    ///
    /// The copy rides in the frame's own batch, so it reads exactly what the
    /// frame drew, and the call blocks until it lands (up to
    /// [`READBACK_DEADLINE`](crate::readback::READBACK_DEADLINE)). On an
    /// [offscreen](Self::open_offscreen) presenter this is an image test of a
    /// program's draw path: the same device, format and passes it would
    /// present to a window. [`Rgba8Frame`] says what the bytes are.
    ///
    /// Not on `wasm32`, whose readbacks are a promise.
    ///
    /// `command_buffer` is the presenter's from this call on, as for
    /// [`submit_and_present`](Self::submit_and_present): a call refused before
    /// its submit destroys it.
    ///
    /// # Errors
    ///
    /// [`ReadbackError::UnsupportedFormat`] for a swapchain format that is not
    /// four 8-bit channels, checked before anything is submitted;
    /// [`ReadbackError::NotPresented`] when the swapchain went out of date on
    /// this frame; and whatever the submit, the present or the read report.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn submit_present_and_read_back(
        &mut self,
        acquired: &AcquiredFrame,
        command_buffer: CommandBufferHandle,
    ) -> Result<Rgba8Frame, ReadbackError> {
        let format = self.format();
        let (layout, staging, copy) = match self.record_read_back(acquired) {
            Ok(recorded) => recorded,
            Err(error) => {
                // Never submitted, and handed over: nothing else will.
                self.device.destroy_command_buffer(command_buffer);
                return Err(error);
            }
        };
        let (width, height) = acquired.extent;

        let mut pixels = None;
        let submitted = self.submit_and_present_with(
            acquired,
            command_buffer,
            &[copy],
            |device, outcome| -> Result<(), ReadbackError> {
                if outcome == FrameOutcome::Presented {
                    pixels = Some(wait_for_readback(
                        device,
                        staging,
                        &layout,
                        "presenter read-back",
                    )?);
                }
                Ok(())
            },
        );
        // A timed-out copy may still be running, and idling a hung device may
        // never return, so its buffers go with the device.
        if let Err(error @ ReadbackError::Timeout(_)) = submitted {
            return Err(error);
        }
        // Not waited on: idle the device before the copy's buffers go.
        let idle = if pixels.is_none() {
            self.drain()
        } else {
            Ok(())
        };
        if idle.is_ok() {
            self.device.destroy_command_buffer(copy);
            self.device.destroy_buffer(staging);
        }
        let outcome = submitted?;
        idle?;
        let mut pixels = pixels.ok_or(ReadbackError::NotPresented(outcome))?;
        to_rgba8(format, &mut pixels)?;
        Ok(Rgba8Frame {
            width,
            height,
            format,
            pixels,
        })
    }

    /// The copy that reads `acquired`'s image back: its staging layout, the
    /// staging buffer and the command buffer that fills it.
    #[cfg(not(target_arch = "wasm32"))]
    fn record_read_back(
        &self,
        acquired: &AcquiredFrame,
    ) -> Result<(ReadbackLayout, BufferHandle, CommandBufferHandle), ReadbackError> {
        let format = self.format();
        to_rgba8(format, &mut [])?;
        let (width, height) = acquired.extent;
        let layout = ReadbackLayout::for_extent(acquired.extent)
            .ok_or(ReadbackError::TooLarge { width, height })?;
        let device = self.device.as_ref();
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("presenter read-back"),
            queue: self.queue,
        });
        let staging = record_image_readback(
            device,
            encoder.as_mut(),
            acquired.image,
            format,
            acquired.extent,
            &layout,
            "presenter read-back",
        )?;
        match encoder.finish() {
            Ok(copy) => Ok((layout, staging, copy)),
            Err(error) => {
                device.destroy_buffer(staging);
                Err(error.into())
            }
        }
    }

    /// Waits for and destroys command buffers until at most `keep` are in
    /// flight.
    ///
    /// # An unsatisfied wait stops the retirement
    ///
    /// [`Device::wait_semaphores`] returns `Ok(false)` for a wait that was not
    /// satisfied, and the seam is explicit that this is an outcome rather than
    /// an error. Destroying the command buffer anyway would free memory the
    /// device may still be reading — the exact use-after-free the wait exists
    /// to prevent — so an unsatisfied wait is reported and the buffer is put
    /// back at the front of the queue, unretired, for a later call to wait on
    /// again.
    ///
    /// `u64::MAX` does not make this unreachable. It means "no timeout" on the
    /// APIs that have one, but the seam takes `timeout_ns` as a number and
    /// `crcbl-hal`'s null device answers from the recorded timeline without
    /// consulting it at all — so a value nothing has signalled comes back
    /// `Ok(false)` there however long the caller asked to wait.
    /// `crcbl_render::MeshPool::flush` treats the same answer the same way.
    ///
    /// # Errors
    ///
    /// [`PresentError`] if waiting failed, and [`PresentError::Unusable`] if a
    /// wait completed without being satisfied.
    pub fn retire_to(&mut self, keep: usize) -> Result<(), PresentError> {
        while self.in_flight.len() > keep {
            let (value, command_buffer) = self
                .in_flight
                .pop_front()
                .unwrap_or_else(|| unreachable!("the queue is non-empty above"));
            match self.timeline {
                Some(semaphore) => {
                    let satisfied = {
                        let _waiting = crcbl_core::trace::span(PRESENT_WAIT_SPAN);
                        self.device
                            .wait_semaphores(&[SemaphoreWait { semaphore, value }], u64::MAX)?
                    };
                    if !satisfied {
                        // Back where it came from, still owned and still
                        // undestroyed: the caller may retry, and a buffer
                        // dropped here would leak instead of being freed once
                        // the timeline catches up.
                        self.in_flight.push_front((value, command_buffer));
                        return Err(PresentError::Unusable(
                            "a command buffer's timeline wait finished unsatisfied, so the \
                             device may still be reading it",
                        ));
                    }
                }
                // The Tier B fallback. Correct, and coarse enough that the log
                // line in `open` exists to explain the frame rate.
                None => {
                    let _waiting = crcbl_core::trace::span(PRESENT_WAIT_SPAN);
                    self.device.wait_idle()?;
                }
            }
            self.device.destroy_command_buffer(command_buffer);
        }
        Ok(())
    }

    /// Resizes the swapchain to `extent`.
    ///
    /// Waits for every frame in flight and retires it first, as
    /// [`drain`](Self::drain) does, so a caller resizing after presenting has
    /// nothing to drain itself.
    ///
    /// # Errors
    ///
    /// [`PresentError`] if the reconfigure failed. A zero extent is *not* an
    /// error — a minimized window reports one, and the swapchain is left alone.
    pub fn resize(&mut self, extent: (u32, u32)) -> Result<(), PresentError> {
        if extent == self.config.extent {
            return Ok(());
        }
        if extent.0 == 0 || extent.1 == 0 {
            log::debug!("hal: window has an empty extent {extent:?}; keeping the swapchain");
            return Ok(());
        }
        self.config.extent = extent;
        self.reconfigure()
    }

    pub(super) fn reconfigure(&mut self) -> Result<(), PresentError> {
        log::debug!(
            "hal: reconfiguring the swapchain to {}x{}",
            self.config.extent.0,
            self.config.extent.1
        );
        // **Nothing in flight may survive into the reconfigure.** A command
        // buffer that drew into a back buffer holds its own reference to it
        // until it is destroyed, and `ResizeBuffers` refuses while any
        // reference is left (`DXGI_ERROR_INVALID_CALL`): the backend can wait
        // for the queue, but it cannot destroy a command buffer this presenter
        // still owns. Every caller that resized after presenting hit that on
        // D3D12, so the presenter drains here rather than asking each one to.
        self.drain()?;
        // Reconfigure, never destroy-and-recreate: the handle stays valid
        // across a resize storm, which is what the seam promises callers.
        self.device
            .reconfigure_swapchain(self.swapchain, &self.config.desc(self.surface))?;
        // `observed_timing` is deliberately *not* cleared. A rebuilt swapchain
        // has had nothing presented to it and would answer `Unknown` again, so
        // clearing the latch would re-run the whole resolution on every resize
        // — and on a driver that never says anything but `Unknown`, that is the
        // per-frame query this design exists to avoid. Detection happens once
        // per presenter; a window dragged to a VRR monitor keeps the pacing it
        // started with until the caller asks for another with `set_pacing`.
        Ok(())
    }

    /// Waits for the device to go idle and retires everything still in flight.
    ///
    /// Call this before destroying anything the caller owns — renderers, pools,
    /// timers — and [`Presenter::destroy`] afterwards.
    ///
    /// # Errors
    ///
    /// [`PresentError`] if waiting failed.
    pub fn drain(&mut self) -> Result<(), PresentError> {
        self.device.wait_idle()?;
        self.retire_to(0)
    }
}
