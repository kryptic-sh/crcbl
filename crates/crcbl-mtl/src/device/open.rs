//! Opening a device: the queue, its caps and its state.

use std::sync::{
    Arc,
    Condvar,
    Mutex,
    Once,
};

use crcbl_hal::{
    Device,
    DeviceCaps,
    DeviceDesc,
    HalError,
};
use objc2_foundation::NSString;
use objc2_metal::{
    MTLCommandQueue,
    MTLDevice,
};

use crate::handle::device_tag;
use crate::instance::{
    AdapterRecord,
    InstanceInner,
    next_owner_id,
};

use super::{
    DeviceInner,
    DeviceState,
    MetalDevice,
};

impl MetalDevice {
    /// Opens a device on `record`'s adapter.
    ///
    /// There is no `vkCreateDevice` equivalent: the `MTLDevice` already exists
    /// from enumeration, so opening a device means taking a reference to it and
    /// creating the queue every submission will go through. Both steps are
    /// synchronous, which is why
    /// [`Instance::request_device`](crcbl_hal::Instance::request_device)
    /// completes on its first poll.
    pub(crate) fn open(
        instance: Arc<InstanceInner>,
        record: &AdapterRecord,
        desc: &DeviceDesc<'_>,
    ) -> Result<Self, HalError> {
        let raw = record.raw.clone();
        let Some(queue) = raw.newCommandQueue() else {
            return Err(HalError::Backend(format!(
                "MTLDevice::newCommandQueue returned nil for adapter {:?}",
                record.info.name
            )));
        };
        // `MTLDevice` has no settable label — it names hardware, not an object
        // a program made — so the device's debug name goes on the queue, which
        // is where Xcode's GPU capture shows it.
        if let Some(label) = desc.label {
            queue.setLabel(Some(&NSString::from_str(label)));
        }
        // What validation this device is running under, stated once at open.
        // `crcbl_dx12::debug::enable_debug_layer` and `crcbl_vk::debug` both log
        // the equivalent, and for the same reason: Metal's switches are
        // environment variables set before the process started, so without a
        // line here a log gives a reader no way to tell a validated run from an
        // unvalidated one.
        crcbl_core::log::info!(
            "crcbl-mtl: {}",
            crate::fault::ValidationReport::of(&raw, &crate::fault::FaultLog::default()).line()
        );
        // Before any pipeline exists, because every pipeline without a
        // depth/stencil state binds it and nil is not an alternative here.
        let default_depth_stencil = crate::pipeline::default_depth_stencil_state(&raw)?;

        // **Metal has no `pEnabledFeatures`, and grants only what was asked all
        // the same.** An `MTLDevice` can do whatever the adapter answered,
        // always, but a caller that declines a feature has to find it off: a
        // renderer opened without the task stage takes it wherever the caps
        // report it. So this device reports what `crcbl-vk`'s and `crcbl-dx12`'s
        // do, the adapter's features intersected with the request
        // (`DeviceDesc::granted`), with the limits narrowed to match.
        // `required_features` was checked in `open_device` before this call.
        let caps = {
            let features = desc.granted(record.caps.features);
            DeviceCaps {
                features,
                limits: crate::adapter::limits_of(&raw, features),
            }
        };
        let id = next_owner_id();
        // Before anything can be sampled, so the window a timestamp is scaled
        // against is the whole life of the device.
        let timestamp_baseline = crate::adapter::sample_correlation(&raw);
        let inner = Arc::new(DeviceInner {
            instance,
            raw,
            queue,
            default_depth_stencil,
            caps,
            first_present_wait: Once::new(),
            timestamp_baseline,
            id,
            tag: device_tag(id),
            state: Mutex::new(DeviceState::default()),
            released: Condvar::new(),
        });
        let device = Self { inner };
        crcbl_core::log::info!(
            "crcbl-mtl: opened {:?} (geometry {:?}, ceiling {:?}, binding {:?}, lighting {:?})",
            record.info.name,
            device.preferred_geometry_path(),
            caps.geometry_path(),
            caps.binding_model(),
            caps.lighting_path()
        );
        Ok(device)
    }
}
