//! Screenshot capture: the armed request, its readback and its PNG.

use super::*;

#[cfg(not(target_arch = "wasm32"))]
use crcbl_app::readback::{
    ReadbackError,
    wait_for_readback,
};

/// A frame the run has been asked to write out as a PNG — `--screenshot`'s
/// half inside the GPU.
///
/// Armed with [`GpuContext::set_screenshot`] and spent exactly once: the frame
/// whose present is the [`frame`](Self::frame)-th is copied out of the
/// swapchain image it was just drawn into, and the request is cleared.
///
/// **Native only, because it writes a file.** A browser build has no argv to
/// carry the flag and no path to write to, and `crcbl-golden` — the PNG encoder
/// behind it — is not linked there at all.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenshotRequest {
    /// Where the PNG goes. Its directory has to exist; nothing here creates one.
    pub path: std::path::PathBuf,
    /// Which presented frame to write, counted from 1.
    ///
    /// The *last* frame of a bounded run is what
    /// [`Common::screenshot_request`](crate::args::Common::screenshot_request)
    /// asks for, which is why this is a frame number rather than a "capture the
    /// next one" flag: a run has to reach the state the picture is of before
    /// the picture means anything.
    pub frame: u64,
}

/// One `--screenshot` copy recorded and submitted, waiting for its bytes.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
pub(super) struct PendingScreenshot {
    pub(super) commands: CommandBufferHandle,
    staging: crcbl_hal::BufferHandle,
    layout: crate::screenshot::ReadbackLayout,
    extent: (u32, u32),
}

#[cfg(not(target_arch = "wasm32"))]
impl PendingScreenshot {
    /// Releases a copy that will not be read, once the device has finished
    /// with it. A device that cannot reach idle keeps both until it goes.
    pub(super) fn discard(self, device: &dyn Device) {
        if device.wait_idle().is_ok() {
            device.destroy_command_buffer(self.commands);
            device.destroy_buffer(self.staging);
        }
    }
}

impl GpuContext {
    /// Asks for the `request.frame`-th presented frame to be written to
    /// `request.path` as a PNG.
    ///
    /// **The frame is read back off the image it was presented from**, which is
    /// why this is a method on the context rather than a second render of the
    /// scene: a screenshot of a game is the frame the game drew, including
    /// whatever menu, HUD and overlay were on it, and re-rendering it from the
    /// outside would be a different picture that happens to look similar.
    ///
    /// # It only works with no window, and the flag is what enforces that
    ///
    /// Reading a *presented* swapchain image back is not something a window
    /// system owes anybody: a compositor may have taken the image, the surface
    /// may not have been created with the transfer usage, and the format is
    /// whatever the display asked for. An offscreen ring has none of those
    /// problems — a present there simply returns the image — so
    /// `--screenshot` turns `--headless` on rather than trusting the caller to
    /// pass it, and that is the whole of the enforcement. Nothing here branches
    /// on which backend is behind the seam; the copy goes through
    /// `crate::screenshot`'s image readback, which is written once against
    /// `crcbl_hal` and which every backend therefore implements.
    ///
    /// Arming twice replaces the first request: there is one file and one
    /// frame, and a second arm is the caller changing its mind rather than
    /// asking for two pictures.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_screenshot(&mut self, request: ScreenshotRequest) {
        log::info!(
            "screenshot: frame {} will be written to {}",
            request.frame,
            request.path.display()
        );
        self.screenshot = Some(request);
    }

    /// Records the copy for a `--screenshot` frame, if this is the one.
    ///
    /// Returns the recorded command buffer and its staging buffer for
    /// `submit_and_present` to put in the frame's own batch — one submission,
    /// so the copy's `Present → TransferSrc` barrier is ordered after the
    /// passes that drew the image.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn begin_screenshot(
        &mut self,
        acquired: &AcquiredFrame,
    ) -> Result<Option<PendingScreenshot>, GpuError> {
        let Some(request) = &self.screenshot else {
            return Ok(None);
        };
        if self.presented + 1 != request.frame {
            return Ok(None);
        }

        let extent = acquired.extent;
        let layout = crate::screenshot::ReadbackLayout::for_extent(extent).ok_or_else(|| {
            GpuError::Screenshot(format!(
                "a {}x{} frame does not fit in host memory",
                extent.0, extent.1
            ))
        })?;

        let device = self.presenter.device();
        let mut encoder = device.create_command_encoder(&crcbl_hal::CommandEncoderDesc {
            label: Some("crcbl screenshot"),
            queue: self.presenter.queue(),
        });
        let staging = crate::screenshot::record_image_readback(
            device,
            encoder.as_mut(),
            acquired.image,
            self.presenter.format(),
            extent,
            &layout,
            "crcbl screenshot readback",
        )?;
        let commands = match encoder.finish() {
            Ok(commands) => commands,
            Err(error) => {
                device.destroy_buffer(staging);
                return Err(error.into());
            }
        };

        Ok(Some(PendingScreenshot {
            commands,
            staging,
            layout,
            extent,
        }))
    }
}

/// Waits for a submitted `--screenshot` copy to land and writes the PNG.
///
/// [`GpuContext::submit_and_present`] runs it after the present, on the device
/// the presenter hands back; `request` is the context's armed request, which
/// this spends.
///
/// Blocking, and deliberately: this happens once in a run, on a headless
/// run with no display to keep up with, and the alternative is a state
/// machine spread across the caller's frames for a file nobody reads until
/// the process has exited.
///
/// # Errors
///
/// [`GpuError::Screenshot`] if the copy never landed, if the pixels do not
/// describe the frame's extent, or if the file could not be written;
/// [`GpuError::Hal`] if the readback itself failed.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn finish_screenshot(
    device: &dyn Device,
    format: Format,
    request: &mut Option<ScreenshotRequest>,
    capture: PendingScreenshot,
) -> Result<(), GpuError> {
    let request = request
        .take()
        .ok_or_else(|| GpuError::Screenshot("the request went away mid-frame".into()))?;

    // It requests, waits, compacts the rows and releases the read-back.
    let pixels = match wait_for_readback(
        device,
        capture.staging,
        &capture.layout,
        "crcbl screenshot readback",
    ) {
        Ok(pixels) => pixels,
        // The copy may still be running, and idling a hung device may never
        // return, so its buffers go with the device.
        Err(error @ ReadbackError::Timeout(_)) => {
            return Err(GpuError::Screenshot(error.to_string()));
        }
        Err(error) => {
            capture.discard(device);
            return Err(match error {
                ReadbackError::Hal(error) => error.into(),
                other => GpuError::Screenshot(other.to_string()),
            });
        }
    };

    device.destroy_command_buffer(capture.commands);
    device.destroy_buffer(capture.staging);

    let (width, height) = capture.extent;
    // `from_readback`, never `from_rgba8`: an ordinary desktop surface is
    // BGRA and the swizzle is what stops a red/blue-swapped PNG that no
    // structural comparison would notice.
    let image = crcbl_golden::Image::from_readback(
        width,
        height,
        &pixels,
        crate::screenshot::channel_order(format),
    )
    .map_err(|error| GpuError::Screenshot(format!("{width}x{height}: {error}")))?;
    image.save_png(&request.path).map_err(|error| {
        GpuError::Screenshot(format!(
            "could not write {}: {error}",
            request.path.display()
        ))
    })?;

    log::info!(
        "screenshot: wrote {} ({width}x{height}) from frame {}",
        request.path.display(),
        request.frame
    );
    Ok(())
}
