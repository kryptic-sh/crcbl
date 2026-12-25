//! Instance discovery, device request, and presentation encoders on [`StreamWriter`].

use crcbl_hal::{
    DeviceDesc, ImageHandle, ImageViewHandle, PresentInfo, SwapchainDesc, SwapchainHandle,
};

use super::StreamWriter;
use crate::tag;

impl StreamWriter {
    // ── Instance ─────────────────────────────────────────────────────────────

    /// [`Instance::adapters`](crcbl_hal::Instance::adapters).
    ///
    /// **The one command here whose answer comes back**, and the reason the
    /// returned sequence matters rather than merely existing: something has to
    /// be waiting on it before the frame ends, or the reply naming it is refused
    /// as an answer to a command nobody asked — and refused for the whole
    /// buffer. Reach it through
    /// [`StreamChannel::encode_awaited`](crate::web::StreamChannel::encode_awaited),
    /// which encodes and registers in one step;
    /// [`AdapterRequest::request`](crate::instance::AdapterRequest::request) is that
    /// call written out.
    ///
    /// The body is empty: the HAL call takes nothing, and what comes back is a
    /// reply rather than a field.
    pub fn enumerate_adapters(&mut self) -> u64 {
        self.push_tag(tag::ENUMERATE_ADAPTERS_TAG)
    }

    /// [`Instance::request_device`](crcbl_hal::Instance::request_device).
    ///
    /// The second command whose answer comes back, and it goes through
    /// [`StreamChannel::encode_awaited`](crate::web::StreamChannel::encode_awaited)
    /// for [`enumerate_adapters`](Self::enumerate_adapters)'s reason;
    /// [`DeviceRequest::request`](crate::device::DeviceRequest::request) is that call
    /// written out.
    ///
    /// **Both feature words go over as [`Features::bits`](crcbl_hal::Features::bits),
    /// whole.** Nothing is filtered here: a bit WebGPU cannot satisfy is still
    /// what the caller asked for, and dropping it in the encoder would turn a
    /// required feature the browser does not have into a device that opened
    /// without it. The replayer holds the WebGPU vocabulary and is where the
    /// refusal happens — see [`crate::device`].
    pub fn request_device(&mut self, desc: &DeviceDesc<'_>) -> u64 {
        let sequence = self.push_tag(tag::REQUEST_DEVICE_TAG);
        self.bytes.put_u32(desc.adapter.0);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_u64(desc.required_features.bits());
        self.bytes.put_u64(desc.optional_features.bits());
        self.bytes.put_opt_handle(desc.compatible_surface);
        sequence
    }

    /// [`Instance::surface_caps`](crcbl_hal::Instance::surface_caps).
    ///
    /// The third command whose answer comes back, and it goes through
    /// [`StreamChannel::encode_awaited`](crate::web::StreamChannel::encode_awaited)
    /// for [`enumerate_adapters`](Self::enumerate_adapters)'s reason: something
    /// has to be waiting on the returned sequence before the frame ends, or the
    /// [`Reply::SurfaceCaps`](crate::Reply::SurfaceCaps) naming it is refused as
    /// an answer to a command nobody asked — and refused for the whole buffer.
    ///
    /// **The body is empty, though the HAL call takes a surface and an
    /// adapter**: the record depends on neither, so the caller's two ids are
    /// validated where the tables are and never travel. See
    /// [`Command::SurfaceCaps`](crate::Command::SurfaceCaps).
    pub fn surface_caps(&mut self) -> u64 {
        self.push_tag(tag::SURFACE_CAPS_TAG)
    }

    // ── Presentation ─────────────────────────────────────────────────────────

    /// [`Device::create_swapchain`](crcbl_hal::Device::create_swapchain), with the
    /// handle the caller allocated for it.
    ///
    /// Identity is positional here for [`create_buffer`](Self::create_buffer)'s
    /// reason, and the descriptor's fields follow its declaration order behind the
    /// handle — the surface, the format, the extent's two components, the image
    /// count, then the present-mode and composite-alpha enum codes.
    ///
    /// **`image_count` and `present_mode` cross whole and the replayer drops
    /// them**: a browser only offers `fifo` and manages its own buffering, so the
    /// canvas configure has no knob for either, but a faithful transposition
    /// carries what it was told rather than resolving it away. See
    /// [`Command::CreateSwapchain`](crate::Command::CreateSwapchain).
    pub fn create_swapchain(
        &mut self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> u64 {
        let sequence = self.push_tag(tag::CREATE_SWAPCHAIN_TAG);
        self.put_swapchain_desc(swapchain, desc);
        sequence
    }

    /// [`Device::reconfigure_swapchain`](crcbl_hal::Device::reconfigure_swapchain)
    /// — re-configures an already-configured swapchain in place.
    ///
    /// **The same wire as [`create_swapchain`](Self::create_swapchain)** — one
    /// [`SwapchainDesc`] behind the handle — differing only in the tag and the
    /// semantic: `swapchain` names an existing configured swapchain, which stays
    /// valid across the reconfigure. See
    /// [`Command::ReconfigureSwapchain`](crate::Command::ReconfigureSwapchain).
    pub fn reconfigure_swapchain(
        &mut self,
        swapchain: SwapchainHandle,
        desc: &SwapchainDesc<'_>,
    ) -> u64 {
        let sequence = self.push_tag(tag::RECONFIGURE_SWAPCHAIN_TAG);
        self.put_swapchain_desc(swapchain, desc);
        sequence
    }

    /// The body [`create_swapchain`](Self::create_swapchain) and
    /// [`reconfigure_swapchain`](Self::reconfigure_swapchain) share after their
    /// tag: the handle, then [`SwapchainDesc`]'s fields in declaration order — the
    /// label, the surface, the format, the extent's two components, the image
    /// count, then the present-mode and composite-alpha enum codes. One place so
    /// the two commands cannot drift on what a swapchain descriptor is.
    fn put_swapchain_desc(&mut self, swapchain: SwapchainHandle, desc: &SwapchainDesc<'_>) {
        self.bytes.put_handle(swapchain);
        self.bytes.put_opt_str(desc.label);
        self.bytes.put_handle(desc.surface);
        self.bytes.put_u8(tag::format_code(desc.format));
        self.bytes.put_u32(desc.extent.0);
        self.bytes.put_u32(desc.extent.1);
        self.bytes.put_u32(desc.image_count);
        self.bytes.put_u8(tag::present_mode_code(desc.present_mode));
        self.bytes
            .put_u8(tag::composite_alpha_code(desc.composite_alpha));
    }

    /// [`Device::acquire_next_frame`](crcbl_hal::Device::acquire_next_frame) — the
    /// swapchain, then the two caller-allocated handles the acquired texture and
    /// its view are filed under.
    ///
    /// Positional identity for [`create_surface`](Self::create_surface)'s reason:
    /// acquire is synchronous and deterministic on WebGPU, so nothing is answered
    /// and wasm allocates the `image` and `view` ids. See
    /// [`Command::AcquireNextFrame`](crate::Command::AcquireNextFrame).
    pub fn acquire_next_frame(
        &mut self,
        swapchain: SwapchainHandle,
        image: ImageHandle,
        view: ImageViewHandle,
    ) -> u64 {
        let sequence = self.push_tag(tag::ACQUIRE_NEXT_FRAME_TAG);
        self.bytes.put_handle(swapchain);
        self.bytes.put_handle(image);
        self.bytes.put_handle(view);
        sequence
    }

    /// [`Device::present`](crcbl_hal::Device::present) — the documented no-op.
    ///
    /// The whole of [`PresentInfo`]: the swapchain, the counted `waits`, then the
    /// optional `present_id` behind a presence byte.
    ///
    /// **The wait list crosses whole, empty or not.** WebGPU has no semaphores, so
    /// a non-empty list is what the replayer refuses by name — a dropped wait is a
    /// synchronisation bug — exactly as a [`submit`](Self::submit)'s waits are. The
    /// writer carries what the caller gives; the replayer refuses what WebGPU can't
    /// do. See [`Command::Present`](crate::Command::Present).
    pub fn present(&mut self, present: &PresentInfo<'_>) -> u64 {
        let sequence = self.push_tag(tag::PRESENT_TAG);
        self.bytes.put_handle(present.swapchain);
        self.bytes.put_count(present.waits.len());
        for wait in present.waits {
            self.bytes.put_handle(*wait);
        }
        match present.present_id {
            None => self.bytes.put_u8(tag::ABSENT),
            Some(present_id) => {
                self.bytes.put_u8(tag::PRESENT);
                self.bytes.put_u64(present_id);
            }
        }
        sequence
    }

    /// [`Device::destroy_swapchain`](crcbl_hal::Device::destroy_swapchain).
    pub fn destroy_swapchain(&mut self, swapchain: SwapchainHandle) -> u64 {
        let sequence = self.push_tag(tag::DESTROY_SWAPCHAIN_TAG);
        self.bytes.put_handle(swapchain);
        sequence
    }
}
