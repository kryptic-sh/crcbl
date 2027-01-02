//! [`VkInstance`]: the loader, the instance, adapter enumeration and surfaces.

use core::ffi::{
    CStr,
    c_void,
};
use std::sync::{
    Arc,
    Mutex,
};

use ash::{
    ext,
    khr,
    lunarg,
    vk,
};

use crcbl_core::SurfaceTarget;
use crcbl_hal::{
    AdapterId,
    AdapterInfo,
    BackendKind,
    Device,
    DeviceCaps,
    DeviceDesc,
    DeviceRequestState,
    HalError,
    Instance,
    SurfaceCaps,
    SurfaceHandle,
};

use crate::adapter::{
    self,
    AdapterRecord,
};
use crate::debug::{
    self,
    ValidationReport,
    ValidationSink,
};
use crate::loader;
use crate::surface::Surfaces;

pub(crate) use crate::surface::{
    surface_composite_alpha,
    surface_formats,
};

/// The Vulkan API version this backend targets.
///
/// The backend is the HAL on Vulkan 1.3, with dynamic rendering and `sync2`
/// and no legacy render passes. Asking for 1.3 in
/// `VkApplicationInfo` is what makes `vkCmdBeginRendering`,
/// `vkCmdPipelineBarrier2` and `vkQueueSubmit2` core entry points rather than
/// extension ones, so nothing below has to carry a promoted/unpromoted branch.
pub const API_VERSION: u32 = vk::API_VERSION_1_3;

/// Process-wide source of owner ids.
///
/// `crcbl-hal`'s [`device`](crcbl_hal::device) rule 3 obliges every backend to
/// stamp an owner identity into its own side table, because a
/// [`Handle`](crcbl_core::Handle) has no room for one and two instances
/// genuinely do issue identical bits. A counter is enough and is cheaper to
/// compare than a `VkInstance` pointer.
static NEXT_OWNER_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(crate) fn next_owner_id() -> u64 {
    NEXT_OWNER_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Everything a device needs to keep alive from the instance that made it.
///
/// `crcbl-hal`'s obligation 1: a `Device` may outlive its `Instance`, and the
/// backend **must** keep the instance-level state alive internally. This is that
/// `Arc`. Dropping the public [`VkInstance`] while a device is open therefore
/// does not call `vkDestroyInstance`.
pub(crate) struct InstanceInner {
    /// The dynamically loaded entry points. Held because `ash::Entry` owns the
    /// `dlopen` handle: dropping it unloads `libvulkan.so.1` out from under
    /// every function pointer in this struct.
    pub(crate) entry: ash::Entry,
    pub(crate) raw: ash::Instance,
    pub(crate) surface_ext: Option<khr::surface::Instance>,
    pub(crate) wayland_ext: Option<khr::wayland_surface::Instance>,
    pub(crate) xcb_ext: Option<khr::xcb_surface::Instance>,
    pub(crate) win32_ext: Option<khr::win32_surface::Instance>,
    pub(crate) debug_ext: Option<ext::debug_utils::Instance>,
    messenger: vk::DebugUtilsMessengerEXT,
    messenger_user_data: *mut c_void,
    pub(crate) sink: ValidationSink,
    pub(crate) validation_enabled: bool,
    /// Whether [`crate::VkDevice`]'s `take_error` reports what the layer said,
    /// which is what turns a validation error into a failed run rather than a
    /// log line. Off unless [`debug::FATAL_VALIDATION_ENV_VAR`] asks for it —
    /// see that module's "Failing the run on an error".
    pub(crate) fatal_validation: bool,
    pub(crate) id: u64,
    pub(crate) adapters: Vec<AdapterRecord>,
    pub(crate) surfaces: Mutex<Surfaces>,
}

// SAFETY: every field is either `Send + Sync` already (`ash::Entry`,
// `ash::Instance` and the extension tables are all documented as such) or is
// protected by the `Mutex`. The one raw pointer, `messenger_user_data`, is an
// `Arc::into_raw` of a `Sync` allocation that is only ever read by the driver's
// callback and reclaimed once, in `Drop`.
unsafe impl Send for InstanceInner {}
// SAFETY: as above.
unsafe impl Sync for InstanceInner {}

impl core::fmt::Debug for InstanceInner {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("InstanceInner")
            .field("id", &self.id)
            .field("adapters", &self.adapters.len())
            .field("validation", &self.validation_enabled)
            .finish_non_exhaustive()
    }
}

impl Drop for InstanceInner {
    fn drop(&mut self) {
        // Anything still referenced here is a caller leak, not a reason to skip
        // the free: the process is going away either way, and leaving a surface
        // behind hides the leak from the driver's own validation.
        let mut surfaces = self.surfaces();
        let leaked = surfaces.live.len() + surfaces.zombies.len();
        if leaked > 0 {
            crcbl_core::log::warn!(
                "crcbl-vk: {leaked} surface(s) still alive at instance teardown; \
                 the seam's teardown order is swapchain, surface, device, instance"
            );
        }
        let raws: Vec<vk::SurfaceKHR> = surfaces
            .live
            .iter()
            .map(|(_, entry)| entry.raw)
            .chain(surfaces.zombies.iter().map(|entry| entry.raw))
            .collect();
        surfaces.live.clear();
        surfaces.zombies.clear();
        drop(surfaces);
        for raw in raws {
            self.destroy_surface_object(raw);
        }

        if let Some(debug_ext) = self.debug_ext.as_ref()
            && self.messenger != vk::DebugUtilsMessengerEXT::null()
        {
            // SAFETY: the messenger was created from this instance and is
            // destroyed exactly once. It must go before the instance, and
            // before its user data is reclaimed below.
            unsafe { debug_ext.destroy_debug_utils_messenger(self.messenger, None) };
        }
        // SAFETY: no device or surface remains (both are gone above; a live
        // device would still be holding an `Arc` to this struct and `Drop`
        // would not be running). Exclusive: it removes this instance from the
        // loader's global list — see `loader`.
        loader::exclusive(|| unsafe { self.raw.destroy_instance(None) });
        // Strictly after the messenger, which is the only thing that could
        // still dereference it.
        // SAFETY: this is the pointer `debug::messenger_user_data` produced in
        // `VkInstance::open`, reclaimed once, with the messenger already gone.
        unsafe { debug::drop_messenger_user_data(self.messenger_user_data) };
    }
}

/// The Vulkan backend's entry point.
///
/// One per process is the intended shape, but nothing enforces it: two
/// instances get distinct owner ids and their handles are foreign to each other,
/// which is exactly what `crcbl-hal`'s obligation 3 requires.
#[derive(Clone, Debug)]
pub struct VkInstance {
    pub(crate) inner: Arc<InstanceInner>,
}

impl VkInstance {
    /// The shared state, for this crate's tests that open a device by hand.
    #[cfg(all(test, target_os = "windows"))]
    pub(crate) const fn inner(&self) -> &Arc<InstanceInner> {
        &self.inner
    }
}

/// Why the Vulkan backend could not start.
///
/// Separate from [`HalError`] only at the constructor, because "there is no
/// Vulkan loader on this machine" is a *selection* answer — the registry above
/// moves to the next backend — rather than a device failure.
#[derive(Debug, crcbl_error::Error)]
pub enum OpenError {
    /// `libvulkan.so.1` (or the platform equivalent) could not be `dlopen`ed.
    ///
    /// The expected outcome on a machine with no Vulkan runtime at all, which
    /// is why this backend loads dynamically — see the crate docs.
    #[error("no Vulkan loader: {0}")]
    NoLoader(String),

    /// The loader is present but reports an API version below 1.3.
    #[error(
        "the Vulkan loader reports {major}.{minor}, and crcbl-vk targets 1.3 \
         (dynamic rendering, synchronization2, timeline semaphores)"
    )]
    ApiTooOld {
        /// Major version the loader reported.
        major: u32,
        /// Minor version the loader reported.
        minor: u32,
    },

    /// `vkCreateInstance` failed.
    #[error("vkCreateInstance failed: {0}")]
    Instance(String),

    /// The loader works but enumerated no physical device.
    #[error("the Vulkan loader found no physical device")]
    NoAdapters,

    /// The driver [`VkInstance::open_driver`] was given could not be read or
    /// loaded.
    #[error("{0}")]
    Driver(#[from] crate::drivers::DriverError),

    /// The loader cannot open an instance on one driver alone: it lacks
    /// `VK_LUNARG_direct_driver_loading`, which loaders before 1.3.2xx do.
    #[error("the Vulkan loader does not offer VK_LUNARG_direct_driver_loading")]
    NoDirectDriverLoading,

    /// A run asked for validation to be able to fail it, and the layer that
    /// would do the failing is not installed.
    ///
    /// The one place a missing layer is fatal, and it is fatal because of what
    /// was asked for rather than because the layer is missing: a caller who set
    /// [`debug::FATAL_VALIDATION_ENV_VAR`] said the run's result is only worth
    /// having if a specification violation could have stopped it. Opening
    /// anyway would hand back exactly the green-light-wired-to-nothing that
    /// variable exists to remove — and silently, since the only other signal is
    /// a warning nothing in a CI step reads. Every other caller still gets the
    /// warning and a working engine.
    #[error(
        "{0} is not installed, so {1}=1 cannot be honoured; install it (Arch: \
         vulkan-validation-layers, Debian/Ubuntu: vulkan-validationlayers) or \
         unset the variable"
    )]
    FatalValidationUnavailable(&'static str, &'static str),
}

impl From<OpenError> for HalError {
    fn from(error: OpenError) -> Self {
        Self::Backend(error.to_string())
    }
}

/// The instance extensions an open on one driver asks for without asking
/// the loader which exist — see [`VkInstance::open_driver`]: the surfaces the
/// desktop drivers offer, `VK_KHR_get_surface_capabilities2`, which present
/// timing needs, `VK_EXT_debug_utils`, which the loader itself provides, and
/// `VK_LUNARG_direct_driver_loading`, which is what makes it one driver.
const DIRECT_EXTENSIONS: &[&CStr] = &[
    khr::surface::NAME,
    #[cfg(not(windows))]
    khr::wayland_surface::NAME,
    #[cfg(not(windows))]
    khr::xcb_surface::NAME,
    #[cfg(windows)]
    khr::win32_surface::NAME,
    khr::get_surface_capabilities2::NAME,
    ext::debug_utils::NAME,
    lunarg::direct_driver_loading::NAME,
];

impl VkInstance {
    /// Loads Vulkan, creates an instance and enumerates adapters.
    ///
    /// # Errors
    ///
    /// [`OpenError::NoLoader`] when there is no Vulkan runtime — the case a
    /// backend registry falls through on — or the other variants when there is
    /// one and it refused.
    pub fn open() -> Result<Self, OpenError> {
        Self::open_with(None)
    }

    /// Opens an instance on `driver` alone: the loader loads that driver and
    /// none of the others, through `VK_LUNARG_direct_driver_loading` in its
    /// exclusive mode — see [`crate::drivers`].
    ///
    /// # Errors
    ///
    /// [`OpenError::Driver`] when the driver will not load,
    /// [`OpenError::NoDirectDriverLoading`] when the loader cannot open on
    /// one driver, [`OpenError::NoAdapters`] when the driver serves no device
    /// here, and otherwise what [`open`](Self::open) returns.
    pub fn open_driver(driver: &crate::drivers::Driver) -> Result<Self, OpenError> {
        let entry_point = driver.load()?;
        Self::open_with(Some(entry_point))
    }

    /// The adapter whose primary or render node is the DRM device number
    /// `device` — what [`display_adapter`](crcbl_hal::Instance::display_adapter)
    /// matches a window's surface on, asked without one. `None` when no
    /// adapter here reports that node, or none reports DRM nodes at all.
    #[must_use]
    pub fn drm_adapter(&self, device: u64) -> Option<AdapterInfo> {
        self.inner
            .adapters
            .iter()
            .find(|record| record.drm.contains(device))
            .map(|record| record.info.clone())
    }

    /// [`open`](Self::open), on the one driver whose
    /// `vk_icdGetInstanceProcAddr` is `direct` when there is one.
    fn open_with(direct: Option<vk::PFN_vkGetInstanceProcAddrLUNARG>) -> Result<Self, OpenError> {
        let (entry, validation) = load_entry_and_layers()?;
        let extensions = select_extensions(&entry, direct.is_some(), validation.enabled)?;

        let layers: Vec<*const core::ffi::c_char> = if validation.enabled {
            vec![debug::VALIDATION_LAYER_C.as_ptr()]
        } else {
            Vec::new()
        };

        let sink = if direct.is_some() {
            ValidationSink::for_one_driver()
        } else {
            ValidationSink::new()
        };
        let user_data = if validation.enabled && extensions.debug_utils {
            debug::messenger_user_data(&sink)
        } else {
            core::ptr::null_mut()
        };

        let application = vk::ApplicationInfo::default()
            .application_name(c"crcbl")
            .application_version(vk::make_api_version(0, 0, 1, 0))
            .engine_name(c"crucible")
            .engine_version(vk::make_api_version(0, 0, 1, 0))
            .api_version(API_VERSION);

        // Chained into `VkInstanceCreateInfo` rather than only created
        // afterwards, because a messenger created after `vkCreateInstance`
        // cannot report anything that went wrong *during* it — and instance
        // creation is exactly where a bad extension list shows up.
        let mut messenger_info = debug::messenger_create_info(user_data);
        let sync_enables = [vk::ValidationFeatureEnableEXT::SYNCHRONIZATION_VALIDATION];
        let mut validation_features =
            vk::ValidationFeaturesEXT::default().enabled_validation_features(&sync_enables);

        // One driver alone, when asked: the loader loads it from the entry
        // point given and, in the exclusive mode, no other.
        let direct_drivers: Vec<vk::DirectDriverLoadingInfoLUNARG<'_>> = direct
            .into_iter()
            .map(|entry_point| {
                vk::DirectDriverLoadingInfoLUNARG::default().pfn_get_instance_proc_addr(entry_point)
            })
            .collect();
        let mut direct_list = vk::DirectDriverLoadingListLUNARG::default()
            .mode(vk::DirectDriverLoadingModeLUNARG::EXCLUSIVE)
            .drivers(&direct_drivers);
        let extension_ptrs: Vec<*const core::ffi::c_char> =
            extensions.names.iter().map(|name| name.as_ptr()).collect();

        let mut create_info = vk::InstanceCreateInfo::default()
            .application_info(&application)
            .enabled_layer_names(&layers)
            .enabled_extension_names(&extension_ptrs);
        if direct.is_some() {
            create_info = create_info.push_next(&mut direct_list);
        }
        if validation.enabled && extensions.debug_utils {
            create_info = create_info.push_next(&mut messenger_info);
        }
        if extensions.validation_features {
            create_info = create_info.push_next(&mut validation_features);
        }

        // SAFETY: every pointer in `create_info` borrows a local that outlives
        // this call, both name arrays are NUL-terminated `&CStr` pointers, and
        // the chained structs are `push_next`ed exactly once each.
        //
        // Exclusive: creation adds to the loader's global instance list, which
        // `vkSetDebugUtilsObjectNameEXT` walks — see `loader`. The messenger
        // chained above may call back inside; it only logs and counts.
        let raw = match loader::exclusive(|| unsafe { entry.create_instance(&create_info, None) }) {
            Ok(raw) => raw,
            Err(error) => {
                // SAFETY: the messenger was never created, so nothing can call
                // back through this pointer.
                unsafe { debug::drop_messenger_user_data(user_data) };
                return Err(OpenError::Instance(format!("{error:?}")));
            }
        };

        let (debug_ext, messenger) = create_debug_messenger(
            &entry,
            &raw,
            extensions.debug_utils,
            validation.enabled,
            &messenger_info,
        );

        let surface_ext = extensions
            .has(khr::surface::NAME)
            .then(|| khr::surface::Instance::new(&entry, &raw));
        let wayland_ext = extensions
            .has(khr::wayland_surface::NAME)
            .then(|| khr::wayland_surface::Instance::new(&entry, &raw));
        let xcb_ext = extensions
            .has(khr::xcb_surface::NAME)
            .then(|| khr::xcb_surface::Instance::new(&entry, &raw));
        let win32_ext = extensions
            .has(khr::win32_surface::NAME)
            .then(|| khr::win32_surface::Instance::new(&entry, &raw));

        let Some(adapters) = enumerate_adapters(&entry, &raw, &extensions, direct.is_some()) else {
            // Tear the instance down by hand: `InstanceInner` does not exist
            // yet, so there is no `Drop` to do it.
            if let Some(debug_ext) = debug_ext.as_ref()
                && messenger != vk::DebugUtilsMessengerEXT::null()
            {
                // SAFETY: created just above from this instance, destroyed once.
                unsafe { debug_ext.destroy_debug_utils_messenger(messenger, None) };
            }
            // SAFETY: nothing was created from this instance.
            loader::exclusive(|| unsafe { raw.destroy_instance(None) });
            // SAFETY: the messenger is gone, so nothing can call back.
            unsafe { debug::drop_messenger_user_data(user_data) };
            return Err(OpenError::NoAdapters);
        };

        Ok(Self {
            inner: Arc::new(InstanceInner {
                entry,
                raw,
                surface_ext,
                wayland_ext,
                xcb_ext,
                win32_ext,
                debug_ext,
                messenger,
                messenger_user_data: user_data,
                sink,
                validation_enabled: validation.enabled,
                fatal_validation: validation.fatal,
                id: next_owner_id(),
                adapters,
                surfaces: Mutex::new(Surfaces::default()),
            }),
        })
    }

    /// Everything the validation layer has said so far.
    ///
    /// The requirement of zero validation errors or warnings is checked with
    /// [`ValidationReport::assert_clean`] on this, which is what turns it from
    /// a thing someone reads in a log into a thing that fails a test.
    #[must_use]
    pub fn validation_report(&self) -> ValidationReport {
        self.inner.sink.report(self.inner.validation_enabled)
    }

    /// Whether the validation layer is actually loaded.
    #[must_use]
    pub fn validation_enabled(&self) -> bool {
        self.inner.validation_enabled
    }

    /// The Vulkan version the *loader* reports, as `(major, minor, patch)`.
    ///
    /// Worth logging alongside the adapter's own `apiVersion`: the two differ
    /// routinely (a 1.4 loader in front of a 1.3 driver, or the reverse), and
    /// "which 1.3 am I actually getting" is the first question a driver bug
    /// raises.
    #[must_use]
    pub fn loader_version(&self) -> (u32, u32, u32) {
        // Exclusive like `open`'s own version query: the loader runs it
        // through every implicit layer, which it loads to do so.
        //
        // SAFETY: `entry` is the live entry table this instance was created
        // from; the call only reads the loader's own version.
        let raw =
            loader::exclusive(|| unsafe { self.inner.entry.try_enumerate_instance_version() })
                .ok()
                .flatten()
                .unwrap_or(vk::API_VERSION_1_0);
        (
            vk::api_version_major(raw),
            vk::api_version_minor(raw),
            vk::api_version_patch(raw),
        )
    }

    pub(crate) fn record(&self, adapter: AdapterId) -> Result<&AdapterRecord, HalError> {
        self.inner
            .adapters
            .get(adapter.0 as usize)
            .ok_or(HalError::NoSuchAdapter(adapter.0))
    }
}

struct ValidationConfig {
    enabled: bool,
    fatal: bool,
}

struct InstanceExtensions {
    names: Vec<&'static CStr>,
    surface_caps2: bool,
    debug_utils: bool,
    validation_features: bool,
}

impl InstanceExtensions {
    fn has(&self, name: &CStr) -> bool {
        self.names.contains(&name)
    }
}

fn load_entry_and_layers() -> Result<(ash::Entry, ValidationConfig), OpenError> {
    // The loading decision, in one call. See the crate docs for why this is
    // `load()` and not `linked()`.
    //
    // SAFETY: `Entry::load` `dlopen`s the system Vulkan loader and reads
    // its exported symbols. It is `unsafe` because a hostile or mismatched
    // `libvulkan.so.1` on the search path could export the right names with
    // the wrong signatures; that is the same trust the process already
    // extends to every other system library it resolves, and it is exactly
    // the trust `crcbl-shell` extends to `libwayland-client.so.0`.
    let entry =
        unsafe { ash::Entry::load() }.map_err(|error| OpenError::NoLoader(error.to_string()))?;

    // Exclusive, as are the other pre-instance queries below: the loader
    // answers them by loading and unloading layer and driver libraries —
    // see `loader`.
    //
    // SAFETY: `entry` is a freshly loaded, valid entry table.
    let loader_version = loader::exclusive(|| unsafe { entry.try_enumerate_instance_version() })
        .map_err(|error| OpenError::Instance(format!("{error:?}")))?
        .unwrap_or(vk::API_VERSION_1_0);
    if vk::api_version_major(loader_version) < 1
        || (vk::api_version_major(loader_version) == 1 && vk::api_version_minor(loader_version) < 3)
    {
        return Err(OpenError::ApiTooOld {
            major: vk::api_version_major(loader_version),
            minor: vk::api_version_minor(loader_version),
        });
    }

    // SAFETY: `entry` is valid; the call only reads the loader's tables.
    let available_layers =
        loader::exclusive(|| unsafe { entry.enumerate_instance_layer_properties() })
            .map_err(|error| OpenError::Instance(format!("{error:?}")))?;
    let validation_available = available_layers.iter().any(|properties| {
        properties
            .layer_name_as_c_str()
            .is_ok_and(|name| name == debug::VALIDATION_LAYER_C)
    });
    let want_validation = debug::validation_wanted();
    if want_validation && !validation_available {
        // A warning, never a failure: a machine without the layers package
        // must still run the engine. The *tests* refuse a clean report from
        // a disabled layer, which is where the strictness belongs.
        crcbl_core::log::warn!(
            "crcbl-vk: {} was requested but is not installed; validation is off",
            debug::VALIDATION_LAYER
        );
    }
    let validation_enabled = want_validation && validation_available;
    if debug::fatal_validation_wanted() && !validation_enabled {
        // **The one case where a missing layer is fatal.** Everywhere else
        // the warning above is the whole answer, because a machine without
        // the layers package must still run the engine. Here the caller has
        // said the run's result is only worth having if a violation could
        // have stopped it, and opening anyway would return a green light
        // wired to nothing — which is what the seven CI steps setting this
        // variable would then be.
        return Err(OpenError::FatalValidationUnavailable(
            debug::VALIDATION_LAYER,
            debug::FATAL_VALIDATION_ENV_VAR,
        ));
    }
    // `&&` rather than the flag alone so that the field answers the question
    // a reader has — "will an error stop this run" — instead of the one the
    // environment answered. The refusal above is what makes the two agree.
    let fatal_validation = validation_enabled && debug::fatal_validation_wanted();

    Ok((
        entry,
        ValidationConfig {
            enabled: validation_enabled,
            fatal: fatal_validation,
        },
    ))
}

fn select_extensions(
    entry: &ash::Entry,
    one_driver: bool,
    validation_enabled: bool,
) -> Result<InstanceExtensions, OpenError> {
    // **Not asked on one driver.** The loader answers this query by loading
    // every installed driver and every implicit layer, which is the cost
    // opening on one driver exists to avoid: measured on the office laptop
    // (Intel and NVIDIA), the query alone kept NVIDIA's libraries mapped
    // and its device files open. On one driver the extensions are instead
    // the ones every desktop driver and the loader offer
    // (`DIRECT_EXTENSIONS`); a driver missing one fails `vkCreateInstance`,
    // which the caller reads as a choice that no longer holds.
    let available_extensions = if one_driver {
        Vec::new()
    } else {
        // SAFETY: `entry` is valid; the call only reads the loader's tables.
        loader::exclusive(|| unsafe { entry.enumerate_instance_extension_properties(None) })
            .map_err(|error| OpenError::Instance(format!("{error:?}")))?
    };
    let has_extension = |name: &CStr| {
        if one_driver {
            return DIRECT_EXTENSIONS.contains(&name);
        }
        available_extensions.iter().any(|properties| {
            properties
                .extension_name_as_c_str()
                .is_ok_and(|available| available == name)
        })
    };

    // Only ever the intersection of wanted and available. Requesting an
    // absent extension fails `vkCreateInstance` outright, and this backend
    // must degrade on a headless container with no WSI at all rather than
    // refusing to start — offscreen rendering needs none of these.
    let mut enabled_names: Vec<&'static CStr> = Vec::new();
    for name in [
        khr::surface::NAME,
        khr::wayland_surface::NAME,
        khr::xcb_surface::NAME,
        khr::win32_surface::NAME,
        // Not used directly by anything here — it is a *dependency* of the
        // device-level `VK_EXT_present_timing`, which `vk.xml` declares as
        // `VK_KHR_swapchain+VK_KHR_present_id2+VK_KHR_get_surface_capabilities2+VK_KHR_calibrated_timestamps`.
        // An extension chain is not partially satisfiable, so a device that
        // wants present timing needs this one enabled on the instance under
        // it, and instance extensions can only be asked for here.
        khr::get_surface_capabilities2::NAME,
    ] {
        if has_extension(name) {
            enabled_names.push(name);
        }
    }
    // Enabled exactly when available, by the loop above, so the two are the
    // same question — and it is the *enabled* one the adapter probe needs,
    // because a device extension whose instance-level dependency was never
    // enabled must not be asked for.
    let surface_caps2 = has_extension(khr::get_surface_capabilities2::NAME);
    let debug_utils = has_extension(ext::debug_utils::NAME);
    if debug_utils {
        enabled_names.push(ext::debug_utils::NAME);
    }
    let want_sync_validation = validation_enabled && debug::sync_validation_wanted();
    // **`VK_EXT_validation_features` is a *layer* extension, not an instance
    // one.** `vkEnumerateInstanceExtensionProperties(NULL, …)` returns only
    // what the loader and the ICDs provide, and the validation layer's own
    // extensions are invisible to it — so probing the implicit list alone
    // finds nothing, and synchronisation validation is silently never
    // enabled. `CRCBL_VK_SYNC_VALIDATION=1` then buys a log line and no
    // checking, on the developer's machine *and* in CI, which is precisely
    // the vacuous-gate failure `ValidationReport::assert_clean` exists to
    // prevent one level up.
    //
    // Found while building the pipeline surface: sync bugs were the Vulkan
    // plan's headline risk and sync validation the mitigation
    // (`docs/backends.md`), and the mitigation had never run.
    let layer_extensions = if validation_enabled {
        // SAFETY: `entry` is valid and `VALIDATION_LAYER_C` is a NUL-
        // terminated name the loader just reported as available.
        loader::exclusive(|| unsafe {
            entry.enumerate_instance_extension_properties(Some(debug::VALIDATION_LAYER_C))
        })
        .unwrap_or_default()
    } else {
        Vec::new()
    };
    let has_layer_extension = |name: &CStr| {
        layer_extensions.iter().any(|properties| {
            properties
                .extension_name_as_c_str()
                .is_ok_and(|available| available == name)
        })
    };
    let validation_features = want_sync_validation
        && (has_extension(ext::validation_features::NAME)
            || has_layer_extension(ext::validation_features::NAME));
    if validation_features {
        enabled_names.push(ext::validation_features::NAME);
    } else if want_sync_validation {
        crcbl_core::log::warn!(
            "crcbl-vk: synchronisation validation was asked for but {} is absent from both \
             the loader's extensions and {}'s",
            ext::validation_features::NAME.to_string_lossy(),
            debug::VALIDATION_LAYER
        );
    }
    if validation_features {
        // At info, not debug: "sync validation is on" is the fact that makes
        // a green run mean something, and a run where it is off must not
        // look identical in the log to one where it is on.
        crcbl_core::log::info!("crcbl-vk: synchronisation validation enabled");
    }
    crcbl_core::log::debug!(
        "crcbl-vk: instance extensions {:?}",
        enabled_names
            .iter()
            .map(|name| name.to_string_lossy())
            .collect::<Vec<_>>()
    );
    if one_driver {
        if !has_extension(lunarg::direct_driver_loading::NAME) {
            return Err(OpenError::NoDirectDriverLoading);
        }
        enabled_names.push(lunarg::direct_driver_loading::NAME);
    }

    Ok(InstanceExtensions {
        names: enabled_names,
        surface_caps2,
        debug_utils,
        validation_features,
    })
}

fn create_debug_messenger(
    entry: &ash::Entry,
    raw: &ash::Instance,
    debug_utils: bool,
    validation_enabled: bool,
    messenger_info: &vk::DebugUtilsMessengerCreateInfoEXT<'_>,
) -> (
    Option<ext::debug_utils::Instance>,
    vk::DebugUtilsMessengerEXT,
) {
    let debug_ext = debug_utils.then(|| ext::debug_utils::Instance::new(entry, raw));
    let messenger = match debug_ext.as_ref().filter(|_| validation_enabled) {
        Some(debug_ext) => {
            // SAFETY: `raw` is a live instance created with `VK_EXT_debug_utils`
            // enabled, and `messenger_info` is the same descriptor the chained
            // one used.
            unsafe { debug_ext.create_debug_utils_messenger(messenger_info, None) }.unwrap_or_else(
                |error| {
                    crcbl_core::log::warn!(
                        "crcbl-vk: could not create the debug messenger: {error:?}"
                    );
                    vk::DebugUtilsMessengerEXT::null()
                },
            )
        }
        None => vk::DebugUtilsMessengerEXT::null(),
    };
    if messenger != vk::DebugUtilsMessengerEXT::null() {
        // **The half of `ValidationReport::assert_clean` a shell script can
        // read.** A harness that greps a run's log for validation errors is
        // vacuous unless the callback was wired, and until this line existed
        // the log said nothing either way: the layer being absent produces a
        // warning, a messenger that failed to be created produces another,
        // and a run where everything worked produced neither. Every gate
        // reading this log — `tools/run-samples-windowed.sh` and the two
        // shell e2e harnesses — asserts this line is present before it
        // believes the absence of errors below it. `debug` emits it rather
        // than this module so that one log filter governs the line and the
        // errors it vouches for; see `announce_messenger`.
        debug::announce_messenger();

        // **And, when a harness asks, one synthetic message through the
        // messenger that line just vouched for.** The line above is half of
        // what a harness checks; the other half is that no error line
        // follows it, and nothing had ever shown that half able to fail —
        // a messenger the loader never calls back, or a log record that
        // moved out from under the harness's pattern, both read as silence.
        // Debug builds only, and see `debug`'s "Proving the report path is
        // live" for the limit of what it settles. Here rather than
        // anywhere else because the messenger is what it travels through,
        // so where that line is absent there is nothing to inject into.
        #[cfg(debug_assertions)]
        if debug::validation_self_test_wanted()
            && let Some(debug_ext) = debug_ext.as_ref()
        {
            debug::submit_self_test_message(debug_ext);
        }
    }
    // **A self-test that could not be run says so, rather than being a run
    // that quietly did not do it.** Not a refusal to open, unlike
    // `OpenError::FatalValidationUnavailable`: that variant exists because
    // a run whose errors cannot stop it is indistinguishable, from the
    // outside, from a run that had none — nothing else in the log carries
    // the difference. Here the difference is already in the log twice over:
    // the "validation enabled" line is missing for exactly the case below,
    // and the harness that set this variable fails on that line's absence
    // before it ever looks for the injected message. A second gate on an
    // already-gated condition would only decide *which* error a developer
    // reads first.
    if debug::validation_self_test_wanted()
        && (messenger == vk::DebugUtilsMessengerEXT::null() || !cfg!(debug_assertions))
    {
        // The two ways the request goes unhonoured, one per profile,
        // because "not supported here" arriving as silence is the failure
        // this whole variable exists to remove.
        #[cfg(debug_assertions)]
        const WHY: &str = "there is no debug messenger to put one through";
        #[cfg(not(debug_assertions))]
        const WHY: &str = "this is a release build, which does not carry the injection";
        crcbl_core::log::warn!(
            "crcbl-vk: {} asked for a validation self-test and none was injected: {}",
            debug::SELF_TEST_VALIDATION_ENV_VAR,
            WHY
        );
    }

    (debug_ext, messenger)
}

fn enumerate_adapters(
    entry: &ash::Entry,
    raw: &ash::Instance,
    extensions: &InstanceExtensions,
    one_driver: bool,
) -> Option<Vec<AdapterRecord>> {
    let adapters = adapter::enumerate(
        entry,
        raw,
        extensions.debug_utils,
        extensions.surface_caps2,
        one_driver,
    );
    if adapters.is_empty() {
        return None;
    }
    for record in &adapters {
        crcbl_core::log::info!(
            "crcbl-vk: adapter {} — {} ({:?}), {}, geometry {:?}, binding {:?}, lighting {:?}",
            record.info.id.0,
            record.info.name,
            record.info.device_type,
            record.info.driver,
            record.caps.geometry_path(),
            record.caps.binding_model(),
            record.caps.lighting_path()
        );
    }
    Some(adapters)
}

impl Instance for VkInstance {
    fn backend(&self) -> BackendKind {
        BackendKind::Vulkan
    }

    fn adapters(&self) -> Vec<AdapterInfo> {
        self.inner
            .adapters
            .iter()
            .map(|record| record.info.clone())
            .collect()
    }

    /// Read during enumeration, so this opens nothing.
    fn adapter_caps(&self, adapter: AdapterId) -> Result<DeviceCaps, HalError> {
        self.record(adapter).map(|record| record.caps)
    }

    unsafe fn create_surface(&self, target: &SurfaceTarget) -> Result<SurfaceHandle, HalError> {
        // SAFETY: forwarded verbatim — this function adds no assumption of its
        // own, and the callee enforces the same caller contract the trait does.
        unsafe { self.create_surface_impl(target) }
    }

    fn destroy_surface(&self, surface: SurfaceHandle) {
        self.destroy_surface_impl(surface);
    }

    fn surface_caps(
        &self,
        surface: SurfaceHandle,
        adapter: AdapterId,
    ) -> Result<SurfaceCaps, HalError> {
        self.surface_caps_impl(surface, adapter)
    }

    /// On Win32, the physical device whose `deviceLUID` is the LUID of the
    /// adapter scanning out the monitor `surface`'s window is on; see
    /// `crcbl_vk::display` for how that LUID is found. On Wayland, the one
    /// whose DRM primary or render node is the compositor's main device, read
    /// through `VK_EXT_physical_device_drm`; on X11 the same match against the
    /// device DRI3 says the server renders on.
    fn display_adapter(&self, surface: SurfaceHandle) -> Result<Option<AdapterId>, HalError> {
        self.display_adapter_impl(surface)
    }

    /// Opens the device *now* and hands it over on the first poll.
    ///
    /// `vkCreateDevice` is synchronous, so there is nothing to wait for and this
    /// backend does not pretend otherwise: no simulated latency, no deferred
    /// work. The seam is poll-shaped because WebGPU's `requestDevice` is a
    /// promise (see `crcbl_hal::device`); a backend whose creation completes
    /// immediately says so by completing immediately.
    fn request_device(
        &self,
        desc: &DeviceDesc<'_>,
    ) -> Result<Box<dyn crcbl_hal::PendingDevice>, HalError> {
        let record = self.record(desc.adapter)?;
        let present_surface = match desc.compatible_surface {
            Some(surface) => Some((surface, self.inner.surface_raw(surface)?)),
            None => None,
        };
        let device = crate::device::VkDevice::open(
            Arc::clone(&self.inner),
            record,
            desc,
            present_surface.map(|(_, raw)| raw),
        )?;
        Ok(Box::new(VkPendingDevice {
            device: Some(Box::new(device)),
        }))
    }
}

/// A Vulkan device request — already finished before it is returned.
///
/// See [`Instance::request_device`] above for why this exists at all on a
/// backend with a synchronous device-creation call.
#[derive(Debug)]
struct VkPendingDevice {
    /// `None` once handed over, so a second poll is the caller bug it is rather
    /// than a second device.
    device: Option<Box<dyn Device>>,
}

impl crcbl_hal::PendingDevice for VkPendingDevice {
    fn backend(&self) -> BackendKind {
        BackendKind::Vulkan
    }

    fn poll(&mut self) -> Result<DeviceRequestState, HalError> {
        self.device
            .take()
            .map(DeviceRequestState::Ready)
            .ok_or_else(|| {
                HalError::InvalidDescriptor(
                    "this device request already produced its device".to_string(),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The registry above this crate falls through on `NoLoader`, so the error
    /// must stay distinguishable after the conversion into `HalError`.
    #[test]
    fn open_errors_survive_conversion_with_their_reason_intact() {
        let error: HalError = OpenError::NoLoader("libvulkan.so.1: not found".to_string()).into();
        assert!(error.to_string().contains("no Vulkan loader"), "{error}");
        let error: HalError = OpenError::ApiTooOld { major: 1, minor: 2 }.into();
        assert!(error.to_string().contains("1.2"), "{error}");
        assert!(error.to_string().contains("1.3"), "{error}");
    }
}
