//! Draw calls: direct, indexed, indirect, count-limited and mesh.

use core::ops::Range;

use ash::vk::Handle as _;

use crcbl_hal::indirect::{
    plan_count_structures,
    plan_structures,
    structure_bytes,
};
use crcbl_hal::{
    DrawIndirect,
    DrawIndirectCount,
    HalError,
};

use super::VkCommandEncoder;

impl VkCommandEncoder {
    pub(super) fn draw_impl(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        if !self.ok() {
            return;
        }
        self.count_vertex_draw();
        // SAFETY: `self.raw` is recording inside a render pass with a graphics
        // pipeline bound. The seam makes both the caller's responsibility, and
        // the validation layer is what holds them to it — this layer never
        // infers a pass or a pipeline.
        unsafe {
            self.device.raw.cmd_draw(
                self.raw,
                vertices.len() as u32,
                instances.len() as u32,
                vertices.start,
                instances.start,
            );
        }
    }

    pub(super) fn draw_indexed_impl(
        &mut self,
        indices: Range<u32>,
        base_vertex: i32,
        instances: Range<u32>,
    ) {
        if !self.ok() {
            return;
        }
        self.count_vertex_draw();
        // SAFETY: as `draw`.
        unsafe {
            self.device.raw.cmd_draw_indexed(
                self.raw,
                indices.len() as u32,
                instances.len() as u32,
                indices.start,
                base_vertex,
                instances.start,
            );
        }
    }

    pub(super) fn draw_indirect_impl(&mut self, draw: &DrawIndirect) {
        self.count_vertex_draw();
        self.indirect(draw, false);
    }

    pub(super) fn draw_indexed_indirect_impl(&mut self, draw: &DrawIndirect) {
        self.count_vertex_draw();
        self.indirect(draw, true);
    }

    pub(super) fn draw_indirect_count_impl(&mut self, draw: &DrawIndirectCount) {
        self.count_vertex_draw();
        self.indirect_count(draw, false);
    }

    pub(super) fn draw_indexed_indirect_count_impl(&mut self, draw: &DrawIndirectCount) {
        self.count_vertex_draw();
        self.indirect_count(draw, true);
    }

    pub(super) fn draw_mesh_tasks_impl(&mut self, x: u32, y: u32, z: u32) {
        if !self.ok() {
            return;
        }
        self.count_mesh_draw();
        let Some(mesh) = self.device.mesh_shader_ext.as_ref() else {
            // Unreachable through the seam — `create_mesh_pipeline` refuses on
            // a device without the extension, so there is no pipeline to have
            // bound. Reported rather than ignored because the alternative is a
            // draw that silently does nothing, which is the exact failure the
            // capability model exists to prevent.
            self.fail(HalError::Unsupported {
                backend: crcbl_hal::BackendKind::Vulkan,
                what: "draw_mesh_tasks on a device without MESH_SHADER",
            });
            return;
        };
        // SAFETY: as `draw` — `self.raw` is recording inside a render pass with
        // a mesh pipeline bound, which the seam makes the caller's
        // responsibility and the validation layer holds them to. `mesh` was
        // loaded from this device, whose extension was enabled at creation.
        unsafe { mesh.cmd_draw_mesh_tasks(self.raw, x, y, z) };
    }

    pub(super) fn draw_mesh_tasks_indirect_impl(&mut self, draw: &DrawIndirect) {
        if !self.ok() {
            return;
        }
        self.count_mesh_draw();
        // Cloned rather than borrowed — three function pointers and a device
        // handle — because `use_object` below needs `&mut self` and a borrow of
        // the extension table held across it is a second one.
        let Some(mesh) = self.device.mesh_shader_ext.clone() else {
            // Unreachable through the seam, and reported rather than ignored,
            // for the reason `draw_mesh_tasks` gives above.
            self.fail(HalError::Unsupported {
                backend: crcbl_hal::BackendKind::Vulkan,
                what: "draw_mesh_tasks_indirect on a device without MESH_SHADER",
            });
            return;
        };
        let state = self.device.state();
        let (args, size) = match self.device.buffer_raw_size_and_location(&state, draw.args) {
            Ok((args, size, _)) => (args, size),
            Err(error) => {
                drop(state);
                self.fail(error);
                return;
            }
        };
        drop(state);
        // The three-word mesh structure, stepped by the same rules a draw's is:
        // a four-byte offset, a stride at least one structure wide, and the
        // structures inside the buffer. Unchecked until now, so a misaligned
        // offset reached the driver and was read from the wrong bytes.
        if let Err(error) = crcbl_hal::plan_mesh_indirect(draw, size) {
            self.fail(error);
            return;
        }
        self.use_object(args.as_raw());
        // SAFETY: as `indirect` — `self.raw` is recording inside a render pass
        // with a mesh pipeline bound and `args` is a live buffer with
        // `INDIRECT` usage in `IndirectArgument` state, whose size the offset,
        // stride and count have just been checked against. `mesh` was loaded
        // from this device, whose extension was enabled at creation.
        unsafe {
            mesh.cmd_draw_mesh_tasks_indirect(
                self.raw,
                args,
                draw.offset,
                draw.draw_count,
                draw.stride,
            );
        }
    }

    fn indirect(&mut self, draw: &DrawIndirect, indexed: bool) {
        if !self.ok() {
            return;
        }
        let state = self.device.state();
        let Ok((args, size, _)) = self.device.buffer_raw_size_and_location(&state, draw.args)
        else {
            drop(state);
            self.fail(HalError::invalid_handle("buffer", draw.args));
            return;
        };
        drop(state);
        // The seam's rules for stepping an array of argument structures, which
        // Vulkan reports worst of all: a misaligned offset is
        // `VUID-vkCmdDrawIndirect-offset-02710` and an over-run is
        // `VUID-vkCmdDrawIndirect-offset-02711`, neither of which has an error
        // code — the driver reads the arguments from the wrong bytes and draws
        // whatever it finds. Refused here for the reason a bad handle is:
        // recording carries on and `finish` reports it.
        if let Err(error) = plan_structures(draw, structure_bytes(indexed), size) {
            self.fail(error);
            return;
        }
        self.use_object(args.as_raw());
        // SAFETY: `self.raw` is recording inside a render pass and `args` is a
        // live buffer with `INDIRECT` usage in `IndirectArgument` state, whose
        // size the offset, stride and count have just been checked against.
        unsafe {
            if indexed {
                self.device.raw.cmd_draw_indexed_indirect(
                    self.raw,
                    args,
                    draw.offset,
                    draw.draw_count,
                    draw.stride,
                );
            } else {
                self.device.raw.cmd_draw_indirect(
                    self.raw,
                    args,
                    draw.offset,
                    draw.draw_count,
                    draw.stride,
                );
            }
        }
    }

    fn indirect_count(&mut self, draw: &DrawIndirectCount, indexed: bool) {
        if !self.ok() {
            return;
        }
        if !self
            .device
            .caps
            .features
            .contains(crcbl_hal::Features::DRAW_INDIRECT_COUNT)
        {
            self.fail(HalError::Unsupported {
                backend: crcbl_hal::BackendKind::Vulkan,
                what: "this device has no draw_indirect_count; use the Tier B path",
            });
            return;
        }
        let state = self.device.state();
        let resolved = self
            .device
            .buffer_raw_size_and_location(&state, draw.args)
            .and_then(|(args, args_size, _)| {
                self.device
                    .buffer_raw_size_and_location(&state, draw.count_buffer)
                    .map(|(count, count_size, _)| (args, args_size, count, count_size))
            });
        drop(state);
        let (args, args_size, count, count_size) = match resolved {
            Ok(resolved) => resolved,
            // `lookup` names the buffer that actually failed to resolve, and
            // that error is what crosses: reporting `draw.args` for a bad
            // `count_buffer` sends the caller looking at the handle that was
            // fine.
            Err(error) => {
                self.fail(error);
                return;
            }
        };
        // The seam's rules for the count word and for stepping the argument
        // array. Vulkan reports them as badly here as it does for the plain
        // form — `vkCmdDrawIndirectCount` states its own alignment and range
        // conditions on `offset` and `countBufferOffset`, and no condition on
        // either has an error code, so the driver reads a draw count and a set
        // of arguments out of whatever is there. Refused here as a bad handle
        // is: recording carries on and `finish` reports it.
        if let Err(error) =
            plan_count_structures(draw, structure_bytes(indexed), args_size, count_size)
        {
            self.fail(error);
            return;
        }
        self.use_object(args.as_raw());
        self.use_object(count.as_raw());
        // SAFETY: `self.raw` is recording inside a render pass; both buffers
        // are live, have `INDIRECT` usage and are in `IndirectArgument` state,
        // and both offsets, the stride and the bound have just been checked
        // against their buffers' sizes.
        unsafe {
            if indexed {
                self.device.raw.cmd_draw_indexed_indirect_count(
                    self.raw,
                    args,
                    draw.args_offset,
                    count,
                    draw.count_offset,
                    draw.max_draw_count,
                    draw.stride,
                );
            } else {
                self.device.raw.cmd_draw_indirect_count(
                    self.raw,
                    args,
                    draw.args_offset,
                    count,
                    draw.count_offset,
                    draw.max_draw_count,
                    draw.stride,
                );
            }
        }
    }
}
