//! Opening a device: the queue, the fence and what every device holds.

use std::num::NonZeroU64;
use std::sync::{
    Arc,
    Mutex,
};

use crcbl_core::Pool;
use crcbl_hal::{
    DeviceCaps,
    DeviceDesc,
    DeviceType,
    HalError,
};
use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::{
    D3D12_COMMAND_LIST_TYPE_DIRECT,
    D3D12_COMMAND_QUEUE_DESC,
    D3D12_COMMAND_QUEUE_FLAG_NONE,
    D3D12_COMMAND_QUEUE_PRIORITY_NORMAL,
    D3D12_FENCE_FLAG_NONE,
    D3D12_HEAP_FLAG_NONE,
    D3D12_HEAP_TYPE_DEFAULT,
    D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_BUFFER,
    D3D12_RESOURCE_FLAG_NONE,
    D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
    D3D12CreateDevice,
    ID3D12CommandQueue,
    ID3D12Device,
    ID3D12Fence,
    ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};

use super::{
    DeviceInner,
    DeviceState,
    Dx12Device,
    FIRST_NODE,
    ZERO_SOURCE_BYTES,
    creation_error,
    heap_properties,
    label_object,
};
use crate::binding::VisibleHeaps;
use crate::descriptor::Descriptors;
use crate::dxil::Dxil;
use crate::handle::Owner;
use crate::instance::{
    AdapterRecord,
    InstanceInner,
    next_owner_id,
};
use crate::retire::RetireQueue;
use crate::{
    adapter,
    conv,
    debug,
    query,
};

#[cfg(doc)]
use crcbl_hal::{
    Features,
    MemoryLocation,
};

/// AMD's PCI vendor id, fixed by the PCI-SIG; what
/// [`DeviceInner::task_draws_end_counting`] is decided by.
const PCI_VENDOR_AMD: u32 = 0x1002;

/// Creates [`DeviceInner::zero`], the zeroed resource a zero fill copies out of.
///
/// A committed resource on the default heap in `COMMON`, exactly as
/// [`create_buffer`](crcbl_hal::Device::create_buffer) makes a
/// [`MemoryLocation::DeviceLocal`] buffer — a copy source needs no flag of its
/// own, and D3D12 promotes a buffer out of `COMMON` into `COPY_SOURCE`
/// implicitly, so nothing has to barrier it. `wgpu-hal`'s dx12 backend allocates
/// the same thing at device creation for the same call.
///
/// # Errors
///
/// As every other creation here: [`HalError::OutOfDeviceMemory`] for
/// `E_OUTOFMEMORY` and [`HalError::Backend`] otherwise, through
/// [`creation_error`].
fn zero_source(device: &ID3D12Device) -> Result<ID3D12Resource, HalError> {
    let resource_desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: ZERO_SOURCE_BYTES,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: DXGI_FORMAT_UNKNOWN,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_NONE,
    };
    let properties = heap_properties(D3D12_HEAP_TYPE_DEFAULT);
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: both descriptors are live, fully initialised locals borrowed for
    // the duration of the call, and `resource` is a live `Option` the call
    // writes through. `D3D12_HEAP_FLAG_NONE` is what leaves the zeroing on,
    // since the flag that turns it off is `CREATE_NOT_ZEROED`. No optimised
    // clear value is passed, which is required for a buffer.
    unsafe {
        device.CreateCommittedResource(
            &properties,
            D3D12_HEAP_FLAG_NONE,
            &resource_desc,
            conv::initial_state(D3D12_HEAP_TYPE_DEFAULT),
            None,
            &mut resource,
        )
    }
    .map_err(|error| {
        creation_error(device, "CreateCommittedResource (zero fill source)", &error)
    })?;
    let raw = resource.ok_or_else(|| {
        HalError::Backend(
            "CreateCommittedResource reported success and wrote no zero fill source".to_string(),
        )
    })?;
    label_object(&raw, "crcbl-dx12 zero fill source");
    Ok(raw)
}

/// Capabilities, queue frequency, and adapter quirks resolved when opening a device.
#[derive(Debug)]
struct OpenedCapabilities {
    caps: DeviceCaps,
    timestamp_frequency: NonZeroU64,
    gpu_upload_heap: bool,
    mesh_statistics: bool,
    task_draws_end_counting: bool,
    null_pixel: Option<Dxil>,
}

/// Creates the device's single direct command queue and its monotonic fence.
fn create_queue_and_fence(
    raw: &ID3D12Device,
) -> Result<(ID3D12CommandQueue, ID3D12Fence), HalError> {
    let queue_desc = D3D12_COMMAND_QUEUE_DESC {
        Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
        Priority: D3D12_COMMAND_QUEUE_PRIORITY_NORMAL.0,
        // `DISABLE_GPU_TIMEOUT` is the only other flag and it turns off the
        // driver's watchdog, which is how a hung shader becomes a hung
        // desktop instead of a device removal this backend can report.
        Flags: D3D12_COMMAND_QUEUE_FLAG_NONE,
        NodeMask: FIRST_NODE,
    };
    // SAFETY: `queue_desc` is a live, fully initialised descriptor borrowed
    // for the duration of the call, and `ID3D12CommandQueue` is the IID
    // asked for.
    let queue: ID3D12CommandQueue = unsafe { raw.CreateCommandQueue(&queue_desc) }
        .map_err(|error| HalError::Backend(format!("CreateCommandQueue failed: {error}")))?;

    // SAFETY: `raw` is the device just created. `CreateFence` takes only
    // scalars and writes the interface it returns.
    let fence: ID3D12Fence = unsafe { raw.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
        .map_err(|error| HalError::Backend(format!("CreateFence failed: {error}")))?;

    Ok((queue, fence))
}

/// Resolves the granted capabilities, queue timestamp frequency, and adapter-specific flags.
fn device_capabilities(
    raw: &ID3D12Device,
    queue: &ID3D12CommandQueue,
    record: &AdapterRecord,
    caps: DeviceCaps,
    desc: &DeviceDesc<'_>,
) -> Result<OpenedCapabilities, HalError> {
    // **D3D12 has no `pEnabledFeatures`, and grants only what was asked
    // all the same.** An `ID3D12Device` can do whatever `CheckFeatureSupport`
    // answered, always, but a caller that declines a feature has to find it
    // off: a renderer opened without the task stage takes it wherever the
    // caps report it. So this device reports what `crcbl-vk`'s does, the
    // adapter's features intersected with the request
    // (`DeviceDesc::granted`), with the limits narrowed to match.
    // `required_features` was checked in `open_device` before this call.
    let caps = {
        let features = desc.granted(caps.features);
        DeviceCaps {
            features,
            limits: adapter::limits_of(features),
        }
    };
    // **The timestamp clock's rate is a *queue* question**, and
    // `crate::adapter` computes its caps before any device or queue exists.
    // So `Features::TIMESTAMP_QUERY` is reported there, where
    // `DeviceDesc::required_features` is checked against it, and the rate is
    // read here, where there is finally something to ask. It does not reach
    // the seam at all — `Device::query_results` spends it converting a tick
    // to the nanoseconds the seam reports.
    //
    // SAFETY: `queue` is the live `ID3D12CommandQueue` created immediately
    // above. `GetTimestampFrequency` takes no pointer of ours and writes the
    // `u64` it returns.
    let frequency = unsafe { queue.GetTimestampFrequency() }.map_err(|error| {
        HalError::Backend(format!(
            "ID3D12CommandQueue::GetTimestampFrequency failed on a DIRECT queue, which is \
             where D3D12 defines it: {error}{}",
            debug::diagnosis(raw)
        ))
    })?;
    let timestamp_frequency = query::timestamp_frequency(frequency)?;
    let gpu_upload_heap = adapter::gpu_upload_heap(raw);
    let mesh_statistics = adapter::mesh_statistics(raw);
    let task_draws_end_counting =
        record.info.vendor_id == PCI_VENDOR_AMD && record.info.device_type != DeviceType::Cpu;
    let null_pixel = if record.info.device_type == DeviceType::Cpu {
        let (_, bytes) = crcbl_shaders::NULL_PIXEL
            .dxil_containers()
            .into_iter()
            .find(|(entry, _)| *entry == "fragmentMain")
            .ok_or_else(|| {
                HalError::Backend(
                    "crcbl-shaders carries no DXIL for null_pixel.slang's fragmentMain".to_string(),
                )
            })?;
        Some(Dxil::parse(bytes, "null_pixel")?)
    } else {
        None
    };

    Ok(OpenedCapabilities {
        caps,
        timestamp_frequency,
        gpu_upload_heap,
        mesh_statistics,
        task_draws_end_counting,
        null_pixel,
    })
}

impl Dx12Device {
    /// Opens a device on `record`'s adapter.
    ///
    /// `D3D12CreateDevice` at [`D3D_FEATURE_LEVEL_11_0`], the same floor
    /// enumeration used, for the same reason: which tier a device can run is
    /// decided by [`Features`], never by the feature level it was opened at, and
    /// asking for a higher one would refuse adapters this backend has already
    /// described. Both this call and `CreateCommandQueue` return before this
    /// function does, which is why
    /// [`Instance::request_device`](crcbl_hal::Instance::request_device)
    /// completes on its first poll.
    pub(crate) fn open(
        instance: Arc<InstanceInner>,
        record: &AdapterRecord,
        caps: DeviceCaps,
        desc: &DeviceDesc<'_>,
    ) -> Result<Self, HalError> {
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: `record.adapter` is a live `IDXGIAdapter1` the instance owns a
        // reference to, and `device` is a live `Option<ID3D12Device>` the call
        // writes through. A failure leaves it `None`, which is why it is read
        // back rather than assumed.
        unsafe { D3D12CreateDevice(&record.adapter, D3D_FEATURE_LEVEL_11_0, &mut device) }
            .map_err(|error| {
                HalError::Backend(format!(
                    "D3D12CreateDevice failed for \"{}\": {error}",
                    record.info.name
                ))
            })?;
        // The probe already opened this adapter once, so a `None` here is not
        // a case anyone expects — but the binding's out-parameter is an `Option`
        // and a `None` would be a null pointer to call through.
        let raw = device.ok_or_else(|| {
            HalError::Backend(format!(
                "D3D12CreateDevice reported success and wrote no device for \"{}\"",
                record.info.name
            ))
        })?;
        // This device holds its adapter's D3D12 device now, so every probe
        // can go, the chosen adapter's included, and none is held from here
        // on; see `AdapterRecord::probe`.
        instance
            .opened
            .store(true, std::sync::atomic::Ordering::Release);
        for record in &instance.adapters {
            record
                .probe
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
        }
        // Says whether this device's validation messages can be read back at
        // all, and drops whatever the info queue already held so a later
        // failure reports its own messages rather than the process's.
        // What comes back writes them to the log when this device goes.
        let teardown = debug::attach(&raw);

        let (queue, fence) = create_queue_and_fence(&raw)?;

        // Before any command list exists, because `clear_buffer` may not fail
        // for want of it: an encoder has nowhere to report an allocation failure
        // until `finish`, and this device would then have opened successfully
        // while every clear on it refused.
        let zero = zero_source(&raw)?;

        if let Some(label) = desc.label {
            // The device object names hardware rather than something a program
            // made, so the caller's name goes on the queue — which is where PIX
            // shows it.
            label_object(&queue, label);
        }

        let OpenedCapabilities {
            caps,
            timestamp_frequency,
            gpu_upload_heap,
            mesh_statistics,
            task_draws_end_counting,
            null_pixel,
        } = device_capabilities(&raw, &queue, record, caps, desc)?;
        let owner = Owner::new(next_owner_id());
        let state = DeviceState {
            buffers: Pool::new(),
            images: Pool::new(),
            views: Pool::new(),
            samplers: Pool::new(),
            command_buffers: Pool::new(),
            readbacks: Pool::new(),
            semaphores: Pool::new(),
            query_sets: Pool::new(),
            shader_modules: Pool::new(),
            bind_group_layouts: Pool::new(),
            bind_groups: Pool::new(),
            pipeline_layouts: Pool::new(),
            graphics_pipelines: Pool::new(),
            compute_pipelines: Pool::new(),
            swapchains: Pool::new(),
            descriptors: Descriptors::new(&raw),
            visible: VisibleHeaps::new(),
            retire: RetireQueue::new(),
            signatures: Vec::new(),
            next_fence_value: 0,
        };
        let inner = Arc::new(DeviceInner {
            instance,
            raw,
            queue,
            fence,
            caps,
            timestamp_frequency,
            gpu_upload_heap,
            mesh_statistics,
            task_draws_end_counting,
            null_pixel,
            zero,
            owner,
            state: Mutex::new(state),
            _teardown: teardown,
        });
        crcbl_core::log::info!(
            "crcbl-dx12: opened \"{}\" (geometry {:?}, binding {:?}, lighting {:?}, upload \
             heap {})",
            record.info.name,
            caps.geometry_path(),
            caps.binding_model(),
            caps.lighting_path(),
            if gpu_upload_heap {
                "GPU_UPLOAD"
            } else {
                "UPLOAD"
            }
        );
        Ok(Self { inner })
    }
}
