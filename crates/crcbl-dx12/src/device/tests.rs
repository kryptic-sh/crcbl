//! The device tests of the D3D12 backend.

mod bindings;
mod caps;
mod cluster;
mod commands;
mod compute;
mod compute_probe;
mod copies;
mod harness;
mod mesh;
mod queries;
mod raster;
mod refusals;
mod resources;
mod semaphores;
mod swapchains;

use super::*;
use crcbl_core::Handle;
use crcbl_hal::{
    Barriers, BindGroupLayoutEntry, BindingFlags, BindingKind, BindingResource, BufferCopy,
    BufferImageCopy, BufferUsage, ClearValue, ColorAttachment, ColorTargetState, CompareOp,
    CompositeAlpha, ComputePassDesc, DeviceDesc, DeviceType, DrawIndirect, DrawIndirectCount,
    Extent3d, Features, FilterMode, ImageAspect, ImageBarrier, ImageCopy, ImageSubresourceLayers,
    ImageViewType, IndexFormat, Instance, LoadOp, MultisampleState, Offset3d, PresentMode,
    PrimitiveState, QueryKind, Rect2d, RenderPassDesc, ResourceState, SemaphoreKind,
    SemaphoreSignal, SemaphoreWait, ShaderEntry, ShaderStages, StoreOp,
};

use crate::instance::tests::{desc as device_desc, open as open_instance, pinned_adapter};
use crate::{adapter, conv, query, swapchain};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_TYPE_GPU_UPLOAD, D3D12_HEAP_TYPE_UPLOAD, D3D12_RANGE, ID3D12Device5,
};
use windows::core::Interface;

use compute_probe::*;
use harness::*;
pub(crate) use harness::{POISON, drain, open_device, readback_buffer};
