//! `impl PendingDevice` — the polled half of opening a WebGPU device.

use std::sync::Arc;

use crcbl_hal::{BackendKind, DeviceRequestState, HalError, PendingDevice};

use crate::device::DeviceRequest;

use super::channel::{HandlePool, SharedChannel, refused_replies};
use super::device::WebGpuDevice;
use super::instance::SurfaceTable;

// ── WebGpuPendingDevice ────────────────────────────────────────────────────

/// A device request in flight: the [`DeviceRequest`] plus what building the
/// [`WebGpuDevice`] needs once it settles.
///
/// The polled half the seam was shaped for — `requestDevice` resolves on a later
/// turn of the browser's event loop and the main thread cannot block on it, so
/// [`poll`](PendingDevice::poll) drains the channel, absorbs into the probe, and
/// hands over the device the frame the answer lands.
#[derive(Debug)]
pub struct WebGpuPendingDevice {
    channel: SharedChannel,
    pool: HandlePool,
    probe: DeviceRequest,
    /// The instance's surfaces, handed to the device it opens.
    surfaces: Arc<SurfaceTable>,
    /// `true` once the device has been handed over, so a second poll is the
    /// caller bug it is rather than a second device.
    done: bool,
}

impl WebGpuPendingDevice {
    pub(crate) fn new(
        channel: SharedChannel,
        probe: DeviceRequest,
        pool: HandlePool,
        surfaces: Arc<SurfaceTable>,
    ) -> Self {
        Self {
            channel,
            pool,
            probe,
            surfaces,
            done: false,
        }
    }

    /// The sequence the request is waiting on, or `None` once it has settled —
    /// what a test feeds the [`Reply::Device`](crate::reply::Reply::Device) against.
    #[must_use]
    pub fn sequence(&self) -> Option<u64> {
        self.probe.sequence()
    }
}

impl PendingDevice for WebGpuPendingDevice {
    fn backend(&self) -> BackendKind {
        BackendKind::WebGpu
    }

    fn poll(&mut self) -> Result<DeviceRequestState, HalError> {
        if self.done {
            return Err(HalError::InvalidDescriptor(
                "this WebGPU device request already produced its device".to_string(),
            ));
        }
        // A refused buffer is the open future's arm: the device's answer may
        // have been in it, and a request left `Pending` would wait for ever.
        match self.channel.with(crate::web::StreamChannel::drain_replies) {
            Some(Ok(replies)) => {
                self.probe.absorb(&replies);
            }
            Some(Err(error)) => return Err(HalError::Backend(refused_replies(&error))),
            None => {}
        }
        match &self.probe {
            DeviceRequest::Opened { caps } => {
                let device = WebGpuDevice::new(
                    self.channel.clone(),
                    *caps,
                    self.pool.clone(),
                    self.surfaces.clone(),
                );
                self.done = true;
                Ok(DeviceRequestState::Ready(Box::new(device)))
            }
            DeviceRequest::Failed {
                reason,
                unsupported,
            } => {
                if unsupported.is_empty() {
                    Err(HalError::DeviceLost(format!(
                        "WebGPU device request failed: {reason}"
                    )))
                } else {
                    Err(HalError::UnsupportedFeatures {
                        missing: *unsupported,
                    })
                }
            }
            DeviceRequest::Unasked => Err(HalError::DeviceLost(
                "the WebGPU device request was never encoded".to_string(),
            )),
            DeviceRequest::Waiting { .. } => Ok(DeviceRequestState::Pending),
        }
    }
}
