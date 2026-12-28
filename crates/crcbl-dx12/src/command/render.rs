//! Render passes: viewport, scissor, stencil state and MSAA resolves.

use crcbl_hal::{
    ColorAttachment,
    DepthStencilAttachment,
    Format,
    HalError,
    LoadOp,
    Rect2d,
    RenderPassDesc,
    Viewport,
};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_CLEAR_FLAG_DEPTH,
    D3D12_CLEAR_FLAG_STENCIL,
    D3D12_CLEAR_FLAGS,
    D3D12_CPU_DESCRIPTOR_HANDLE,
    D3D12_RESOURCE_STATE_RENDER_TARGET,
    D3D12_RESOURCE_STATE_RESOLVE_DEST,
    D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
    D3D12_VIEWPORT,
    ID3D12GraphicsCommandList,
};
use windows::core::Interface;

use crate::conv;
use crate::device::AttachmentRef;
use crate::resolve;

use super::{
    Dx12CommandEncoder,
    PendingResolve,
    Transitions,
};

impl Dx12CommandEncoder {
    pub(super) fn begin_render_pass_impl(&mut self, desc: &RenderPassDesc<'_>) {
        if self.list().is_none() {
            return;
        }
        if self.in_render_pass || self.in_compute_pass {
            self.fail(HalError::InvalidDescriptor(
                "begin_render_pass inside a pass; passes do not nest".to_string(),
            ));
            return;
        }
        if desc.color_attachments.is_empty() && desc.depth_stencil_attachment.is_none() {
            self.fail(HalError::InvalidDescriptor(
                "a render pass with no colour and no depth/stencil attachment renders nowhere"
                    .to_string(),
            ));
            return;
        }
        let ceiling = self.device.caps.limits.max_color_attachments as usize;
        if desc.color_attachments.len() > ceiling {
            self.fail(HalError::InvalidDescriptor(format!(
                "{} colour attachments exceed this device's limit of {ceiling}",
                desc.color_attachments.len()
            )));
            return;
        }
        let area = match rect(&desc.render_area) {
            Ok(area) => area,
            Err(error) => {
                self.fail(error);
                return;
            }
        };

        let colors = match self.resolve_color_attachments(desc.color_attachments) {
            Ok(colors) => colors,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let depth_stencil = match self.resolve_depth_attachment(desc.depth_stencil_attachment) {
            Ok(depth_stencil) => depth_stencil,
            Err(error) => {
                self.fail(error);
                return;
            }
        };

        {
            let Some(list) = self.list() else { return };
            if let Err(error) =
                bind_and_clear_targets(list, desc, &colors, depth_stencil.as_ref(), area)
            {
                self.fail(error);
                return;
            }
        }
        let Some(list) = self.list() else { return };

        // A D3D12 command list starts with no viewport and no scissor at all, so
        // a pass that never calls `set_viewport` would rasterise nothing. The
        // render area is the only defensible default and is what the caller
        // already said the pass covers.
        #[allow(clippy::cast_precision_loss)]
        let viewport = D3D12_VIEWPORT {
            TopLeftX: desc.render_area.x as f32,
            TopLeftY: desc.render_area.y as f32,
            Width: desc.render_area.width as f32,
            Height: desc.render_area.height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        // The stencil reference is the same shape of problem as the viewport,
        // one step worse: `OMSetStencilRef` is command-list state, so a second
        // pass on the same list would inherit whatever the first one set. The
        // seam promises every pass opens at `stencil::INITIAL_REFERENCE`.
        //
        // SAFETY: `list` is live and recording; both arrays are live locals
        // borrowed for the duration of their calls, and `OMSetStencilRef` takes
        // a scalar.
        unsafe {
            list.RSSetViewports(&[viewport]);
            list.RSSetScissorRects(&[area]);
            list.OMSetStencilRef(crcbl_hal::stencil::INITIAL_REFERENCE);
        }
        if let Some(label) = desc.label {
            self.begin_debug_label(label);
            self.render_pass_label = true;
        }
        self.open_pass_timestamps("begin_render_pass", desc.timestamp_writes);
        self.open_pass_statistics("begin_render_pass", desc.statistics_writes);
        self.in_render_pass = true;
    }

    /// Resolves and retains colour attachments and plans their MSAA resolves.
    fn resolve_color_attachments(
        &mut self,
        attachments: &[ColorAttachment],
    ) -> Result<Vec<AttachmentRef>, HalError> {
        // A pass records its own resolves and nothing carries over from the last
        // one, including a pass that failed partway through this loop.
        self.resolves.clear();
        let mut colors: Vec<AttachmentRef> = Vec::with_capacity(attachments.len());
        // Every subresource the pass's resolve barriers will name, tagged with
        // the attachment that asked for it. See `resolve::check_unique`, which
        // is the one rule no single attachment can be checked against.
        let mut touched: Vec<(usize, usize, u32)> = Vec::new();
        for (index, attachment) in attachments.iter().enumerate() {
            let reference = self.device.color_attachment(attachment.view)?;
            self.retain(&reference.image);
            if let Some(view) = attachment.resolve {
                // An MSAA resolve is `ResolveSubresource` after the pass rather
                // than a field of the attachment, so all that happens here is
                // that the pairing is settled while both views are still named.
                // `end_render_pass` records it.
                let target = self.device.color_attachment(view)?;
                self.retain(&target.image);
                let subresources = resolve::plan(index, &reference.attached, &target.attached)?;
                // The interface pointers are identities to compare and are never
                // dereferenced, which is what lets the rule live in a module
                // that compiles anywhere.
                let source_id = reference.image.as_raw() as usize;
                let target_id = target.image.as_raw() as usize;
                for &(from, to) in &subresources {
                    touched.push((index, source_id, from));
                    touched.push((index, target_id, to));
                }
                self.resolves.push(PendingResolve {
                    source: reference.image.clone(),
                    target: target.image,
                    format: conv::dxgi_format(target.attached.format),
                    subresources,
                });
            }
            colors.push(reference);
        }
        resolve::check_unique(&touched)?;
        Ok(colors)
    }

    /// Resolves and retains the pass's depth/stencil attachment, if any.
    fn resolve_depth_attachment(
        &mut self,
        attachment: Option<DepthStencilAttachment>,
    ) -> Result<Option<AttachmentRef>, HalError> {
        let Some(attachment) = attachment else {
            return Ok(None);
        };
        let clears = matches!(attachment.depth_load, LoadOp::Clear)
            || matches!(attachment.stencil_load, LoadOp::Clear);
        if attachment.read_only && clears {
            // `ClearDepthStencilView` writes the plane, and a read-only
            // DSV is the descriptor that says this pass will not. D3D12
            // reports that as a debug-layer message and nothing else,
            // so the clear is dropped on a driver with no debug layer
            // and the pass tests whatever the last one left.
            return Err(HalError::InvalidDescriptor(
                "a read-only depth/stencil attachment cannot be cleared: the pass declared it \
                 will only test the plane it is asking to overwrite"
                    .to_string(),
            ));
        }
        // `read_only` picks the DSV whose flags say this pass only
        // tests depth; `create_image_view` builds both. Binding the
        // writable descriptor for a read-only pass would be the silent
        // version: the pass reads correctly and the image is in the
        // wrong state.
        let reference = self
            .device
            .depth_attachment(attachment.view, attachment.read_only)?;
        self.retain(&reference.image);
        Ok(Some(reference))
    }

    pub(super) fn end_render_pass_impl(&mut self) {
        if !self.in_render_pass {
            return;
        }
        self.in_render_pass = false;
        // Deliberately not gated on the failure flag: the attachments stay bound
        // otherwise, and a copy recorded after a failed pass would then be a
        // copy of a resource D3D12 still believes is a render target.
        let Some(list) = self.list.as_ref() else {
            return;
        };
        // SAFETY: `list` is live and recording. Unbinding takes a count of zero
        // and three null pointers, which is what `None` compiles to here.
        unsafe { list.OMSetRenderTargets(0, None, false, None) };
        // After the unbind, so that nothing is transitioning a subresource the
        // output merger still holds a descriptor for.
        self.record_resolves();
        self.close_pass_statistics();
        self.close_pass_timestamps();
        if core::mem::take(&mut self.render_pass_label) {
            self.end_debug_label();
        }
    }

    /// Sets the viewport, one to one.
    ///
    /// **No Y flip and no depth inversion.** D3D12's clip space is the seam's,
    /// and the engine's reversed-Z lives in the projection matrix rather than in
    /// the viewport's depth range — see [`Viewport`]'s own docs, and
    /// `crcbl-mtl`, which says the same about Metal for the same reason.
    pub(super) fn set_viewport_impl(&mut self, viewport: &Viewport) {
        let Some(list) = self.list() else { return };
        let raw = D3D12_VIEWPORT {
            TopLeftX: viewport.x,
            TopLeftY: viewport.y,
            Width: viewport.width,
            Height: viewport.height,
            MinDepth: viewport.depth_min,
            MaxDepth: viewport.depth_max,
        };
        // SAFETY: `list` is live and recording, and `raw` is a live local
        // borrowed for the duration of the call.
        unsafe { list.RSSetViewports(&[raw]) };
    }

    pub(super) fn set_scissor_impl(&mut self, area: &Rect2d) {
        if self.list().is_none() {
            return;
        }
        let area = match rect(area) {
            Ok(area) => area,
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        let Some(list) = self.list() else { return };
        // SAFETY: as `set_viewport`.
        unsafe { list.RSSetScissorRects(&[area]) };
    }

    pub(super) fn set_stencil_reference_impl(&mut self, reference: u32) {
        let Some(list) = self.list() else { return };
        // SAFETY: `list` is live and recording; the call takes one scalar.
        unsafe { list.OMSetStencilRef(reference) };
    }

    /// Records the `ResolveSubresource` calls the closing pass asked for, with
    /// the state excursion each one needs around it.
    ///
    /// # Who owns the resolve target's resource state
    ///
    /// **This seam's graph owns resource states and this backend tracks none of
    /// them**: a transition is a caller's command, and between two of them the
    /// backend knows only what the seam obliges. `wgpu-hal`'s dx12 backend does
    /// the same three steps here and its own comment admits it *assumes* both
    /// resources are in `RENDER_TARGET`.
    ///
    /// The assumption is the seam's rule rather than a guess:
    /// [`ColorAttachment::view`](crcbl_hal::ColorAttachment::view) must already
    /// be in [`ResourceState::ColorAttachment`](crcbl_hal::ResourceState::ColorAttachment),
    /// and `crcbl-vk` reads the resolve view the same way — it names
    /// `COLOR_ATTACHMENT_OPTIMAL` as the resolve image's layout, which is the
    /// Vulkan spelling of the same requirement on the same handle.
    ///
    /// **The excursion is the encoder's business, not the caller's**, because it
    /// is closed: both subresources leave `RENDER_TARGET`, are resolved, and are
    /// put back before the encoder records anything else. Every barrier the
    /// caller writes around the pass is true before this runs and true after, so
    /// there is nothing here for a graph to have asked for. The alternative
    /// would be `ResourceState::ResolveSource` and `ResolveDest` in the seam's
    /// enum for every caller to name — a pair of D3D12 words that Vulkan and
    /// Metal have no counterpart for, since both resolve inside the pass, and
    /// which a caller omitting them would be told about by a debug-layer message
    /// on one backend rather than by an error anywhere.
    fn record_resolves(&mut self) {
        let resolves = core::mem::take(&mut self.resolves);
        // `list()` rather than `self.list`: a pass that failed records no
        // resolve, exactly as it records no draw.
        if resolves.is_empty() || self.list().is_none() {
            return;
        }
        let mut out = Transitions::new();
        let mut back = Transitions::new();
        for resolve in &resolves {
            for &(source, target) in &resolve.subresources {
                out.push(
                    &resolve.source,
                    source,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
                );
                out.push(
                    &resolve.target,
                    target,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                    D3D12_RESOURCE_STATE_RESOLVE_DEST,
                );
                back.push(
                    &resolve.source,
                    source,
                    D3D12_RESOURCE_STATE_RESOLVE_SOURCE,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                );
                back.push(
                    &resolve.target,
                    target,
                    D3D12_RESOURCE_STATE_RESOLVE_DEST,
                    D3D12_RESOURCE_STATE_RENDER_TARGET,
                );
            }
        }
        // One batch rather than a barrier per resolve: a `ResourceBarrier` is a
        // synchronisation point, and every transition here is independent of
        // every other.
        self.barrier(&out);
        let Some(list) = self.list() else { return };
        for resolve in &resolves {
            for &(source, target) in &resolve.subresources {
                // SAFETY: both resources are live, are retained by this encoder
                // for the submission's length, and are in the states the batch
                // above put them in. `crate::resolve::plan` held the two views to
                // one format — which is what `resolve.format` names — to the same
                // resource type, extent and layer count, and produced each index
                // pair from the images' own geometry.
                unsafe {
                    list.ResolveSubresource(
                        &resolve.target,
                        target,
                        &resolve.source,
                        source,
                        resolve.format,
                    );
                }
            }
        }
        self.barrier(&back);
    }
}

/// Binds the pass's attachments to the output merger and records any requested
/// colour or depth/stencil clears.
fn bind_and_clear_targets(
    list: &ID3D12GraphicsCommandList,
    desc: &RenderPassDesc<'_>,
    colors: &[AttachmentRef],
    depth_stencil: Option<&AttachmentRef>,
    area: RECT,
) -> Result<(), HalError> {
    let descriptors: Vec<D3D12_CPU_DESCRIPTOR_HANDLE> =
        colors.iter().map(|color| color.descriptor).collect();
    // SAFETY: `list` is live and recording. `descriptors` is a live array of
    // exactly `len` render target descriptors, each allocated out of this
    // device's own RTV heap and still live because the view that owns it is;
    // the pointer is borrowed for the duration of the call only. `false`
    // says the handles are separate rather than a contiguous range, which is
    // what a `Vec` of independently allocated slots is. The depth pointer is
    // `None` when there is no depth attachment.
    unsafe {
        list.OMSetRenderTargets(
            descriptors.len() as u32,
            if descriptors.is_empty() {
                None
            } else {
                Some(descriptors.as_ptr())
            },
            false,
            depth_stencil.map(|attachment| core::ptr::from_ref(&attachment.descriptor)),
        );
    }

    for (attachment, reference) in desc.color_attachments.iter().zip(colors) {
        if !matches!(attachment.load, LoadOp::Clear) {
            continue;
        }
        let color = attachment.clear.color;
        // SAFETY: `reference.descriptor` is a render target view this device
        // wrote into its own non-shader-visible RTV heap, which is the heap
        // this call requires; the resource behind it is retained by this
        // encoder. `color` and the rectangle are live locals borrowed for the
        // call.
        unsafe { list.ClearRenderTargetView(reference.descriptor, &color, Some(&[area])) };
    }
    if let (Some(attachment), Some(reference)) = (desc.depth_stencil_attachment, depth_stencil)
        && let Some(flags) = clear_flags(
            reference.attached.format,
            attachment.depth_load,
            attachment.stencil_load,
        )
    {
        let Ok(stencil) = u8::try_from(attachment.clear.stencil) else {
            return Err(HalError::InvalidDescriptor(format!(
                "a stencil clear value of {} does not fit D3D12's 8-bit stencil plane",
                attachment.clear.stencil
            )));
        };
        // SAFETY: as the colour clear above, into this device's own DSV
        // heap. `flags` names only planes `reference.format` has.
        unsafe {
            list.ClearDepthStencilView(
                reference.descriptor,
                flags,
                attachment.clear.depth,
                stencil,
                Some(&[area]),
            );
        }
    }
    Ok(())
}

/// A scissor or render area as D3D12 spells it.
///
/// The seam's rectangle carries a signed origin and an unsigned size; D3D12's
/// is four signed edges and rejects a negative one. Both failures are real
/// rather than theoretical — a scissor derived from a window that moved
/// off-screen is negative, and one derived from a swapchain extent can overflow
/// when added to an origin.
fn rect(area: &Rect2d) -> Result<RECT, HalError> {
    let refuse = || {
        HalError::InvalidDescriptor(format!(
            "the rectangle {area:?} is not a D3D12 rectangle: its edges must be non-negative and \
             must fit an i32"
        ))
    };
    if area.x < 0 || area.y < 0 {
        return Err(refuse());
    }
    let width = i32::try_from(area.width).map_err(|_| refuse())?;
    let height = i32::try_from(area.height).map_err(|_| refuse())?;
    Ok(RECT {
        left: area.x,
        top: area.y,
        right: area.x.checked_add(width).ok_or_else(refuse)?,
        bottom: area.y.checked_add(height).ok_or_else(refuse)?,
    })
}

/// Which planes a depth-stencil clear touches, or `None` if it touches neither.
///
/// Keyed on the format as well as the load ops: asking D3D12 to clear the
/// stencil plane of a format that has none is an error, and a caller that
/// spelled `LoadOp::Clear` for both planes of a `D32Float` attachment has done
/// nothing wrong — the seam's `DepthStencilAttachment` carries both pairs of ops
/// whatever the format is.
fn clear_flags(format: Format, depth: LoadOp, stencil: LoadOp) -> Option<D3D12_CLEAR_FLAGS> {
    let mut flags = D3D12_CLEAR_FLAGS(0);
    if format.has_depth() && matches!(depth, LoadOp::Clear) {
        flags |= D3D12_CLEAR_FLAG_DEPTH;
    }
    if format.has_stencil() && matches!(stencil, LoadOp::Clear) {
        flags |= D3D12_CLEAR_FLAG_STENCIL;
    }
    if flags.0 == 0 { None } else { Some(flags) }
}
