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
    BackendKind, Barriers, BindGroupDesc, BindGroupEntry, BindGroupHandle, BindGroupLayoutDesc,
    BindGroupLayoutEntry, BindGroupLayoutHandle, BindingFlags, BindingKind, BindingResource,
    BufferCopy, BufferDesc, BufferImageCopy, BufferUsage, ClearValue, ColorAttachment,
    ColorTargetState, CommandBufferHandle, CommandEncoder, CommandEncoderDesc, CompareOp,
    CompositeAlpha, ComputePassDesc, ComputePipelineDesc, ComputePipelineHandle, Device,
    DeviceDesc, DeviceType, DrawIndirect, DrawIndirectCount, Extent3d, Features, FilterMode,
    GraphicsPipelineDesc, GraphicsPipelineHandle, ImageAspect, ImageBarrier, ImageCopy, ImageDesc,
    ImageHandle, ImageSubresourceLayers, ImageViewDesc, ImageViewHandle, ImageViewType,
    IndexFormat, Instance, LoadOp, MultisampleState, Offset3d, PipelineLayoutDesc,
    PipelineLayoutHandle, PresentInfo, PresentMode, PrimitiveState, QueryKind, QuerySetDesc,
    QueueKind, ReadbackDesc, ReadbackHandle, ReadbackState, Rect2d, RenderPassDesc, ResourceState,
    SamplerDesc, SemaphoreDesc, SemaphoreKind, SemaphoreSignal, SemaphoreWait, ShaderEntry,
    ShaderModuleDesc, ShaderModuleHandle, ShaderStages, StoreOp, SubmitInfo, SurfaceError,
    SwapchainDesc,
};

use crate::command::Dx12CommandEncoder;
use crate::instance::tests::{desc as device_desc, open as open_instance, pinned_adapter};
use crate::{adapter, conv, handle, query, swapchain};
use std::time::Duration;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_TYPE_GPU_UPLOAD, D3D12_HEAP_TYPE_UPLOAD, D3D12_RANGE, ID3D12Device5,
};
use windows::core::Interface;

use compute_probe::*;
use harness::*;
pub(crate) use harness::{POISON, drain, open_device, readback_buffer};
