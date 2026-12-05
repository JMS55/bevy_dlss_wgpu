use crate::{feature_info::with_feature_info, nvsdk_ngx::*};
use std::{
    ptr,
    sync::{Arc, Mutex, PoisonError, TryLockError},
    thread,
};
use uuid::Uuid;
use wgpu::{CommandEncoder, Device, TextureView, hal::api::Vulkan};

/// Application-wide DLSS object.
///
/// DLSS feature objects lock this mutex for every NGX call. A feature is released once the GPU has finished
/// its last command buffer, which wgpu reports on the next [`wgpu::Queue::submit`] or [`wgpu::Device::poll`]
/// (or when the queue is dropped). If this mutex is locked at that moment, the release is deferred to the next
/// DLSS call, or to when the SDK is dropped.
pub struct DlssSdk {
    pub(crate) parameters: *mut NVSDK_NGX_Parameter,
    pub(crate) device: Device,
    pending_releases: Arc<PendingReleases>,
}

/// Features whose release was deferred because the SDK lock was held when their last reference dropped.
#[derive(Default)]
struct PendingReleases(Mutex<Vec<RawFeature>>);

struct RawFeature(*mut NVSDK_NGX_Handle);

// SAFETY: the handle is only passed to NGX while holding the SDK lock
unsafe impl Send for RawFeature {}

fn release_feature(feature: RawFeature) {
    // This usually runs inside a wgpu callback, where panicking would unwind through wgpu. A failed release
    // (e.g. after device loss) leaves nothing to clean up, so ignore the result.
    let _ = check_ngx_result(unsafe { NVSDK_NGX_VULKAN_ReleaseFeature(feature.0) });
}

impl DlssSdk {
    /// Creates the DLSS SDK.
    ///
    /// This should be done once per application.
    pub fn new(project_id: Uuid, device: Device) -> Result<Arc<Mutex<Self>>, DlssError> {
        check_for_updates(project_id);

        let mut parameters = ptr::null_mut();
        unsafe {
            let hal_device = device.as_hal::<Vulkan>().unwrap();
            let shared_instance = hal_device.shared_instance();
            let raw_instance = shared_instance.raw_instance();

            with_feature_info(project_id, Default::default(), |feature_info| {
                check_ngx_result(NVSDK_NGX_VULKAN_Init_with_ProjectID(
                    feature_info.Identifier.v.ProjectDesc.ProjectId,
                    NVSDK_NGX_EngineType_NVSDK_NGX_ENGINE_TYPE_CUSTOM,
                    feature_info.Identifier.v.ProjectDesc.EngineVersion,
                    feature_info.ApplicationDataPath,
                    raw_instance.handle(),
                    hal_device.raw_physical_device(),
                    hal_device.raw_device().handle(),
                    shared_instance.entry().static_fn().get_instance_proc_addr,
                    raw_instance.fp_v1_0().get_device_proc_addr,
                    feature_info.FeatureInfo,
                    NVSDK_NGX_Version_NVSDK_NGX_Version_API,
                ))
            })?;

            check_ngx_result(NVSDK_NGX_VULKAN_GetCapabilityParameters(&mut parameters))?;

            let mut dlss_supported = 0;
            let result = check_ngx_result(NVSDK_NGX_Parameter_GetI(
                parameters,
                NVSDK_NGX_Parameter_SuperSampling_Available.as_ptr().cast(),
                &mut dlss_supported,
            ));
            if result.is_err() {
                check_ngx_result(NVSDK_NGX_VULKAN_DestroyParameters(parameters))?;
                result?;
            }
            if dlss_supported == 0 {
                check_ngx_result(NVSDK_NGX_VULKAN_DestroyParameters(parameters))?;
                return Err(DlssError::FeatureNotSupported);
            }
        }

        Ok(Arc::new(Mutex::new(Self {
            parameters,
            device,
            pending_releases: Arc::default(),
        })))
    }

    /// Releases features whose release was deferred while the SDK lock was held. Requires the SDK lock.
    pub(crate) fn release_pending_features(&mut self) {
        let pending = std::mem::take(
            &mut *self
                .pending_releases
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        pending.into_iter().for_each(release_feature);
    }

    /// Returns the number of bytes of VRAM allocated by DLSS.
    pub fn get_vram_allocated_bytes(&mut self) -> Result<u64, DlssError> {
        self.release_pending_features();
        let mut vram_allocated_bytes = 0;
        check_ngx_result(unsafe {
            NGX_DLSS_GET_STATS(self.parameters, &mut vram_allocated_bytes)
        })?;
        Ok(vram_allocated_bytes)
    }
}

fn check_for_updates(project_id: Uuid) {
    thread::spawn(move || {
        with_feature_info(
            project_id,
            NVSDK_NGX_Feature_NVSDK_NGX_Feature_SuperSampling,
            |feature_info| unsafe {
                NVSDK_NGX_UpdateFeature(&feature_info.Identifier, feature_info.FeatureID);
            },
        );
        with_feature_info(
            project_id,
            NVSDK_NGX_Feature_NVSDK_NGX_Feature_RayReconstruction,
            |feature_info| unsafe {
                NVSDK_NGX_UpdateFeature(&feature_info.Identifier, feature_info.FeatureID);
            },
        );
    });
}

impl Drop for DlssSdk {
    fn drop(&mut self) {
        // Every feature holds a reference to the SDK, and a feature's last reference only drops once the GPU
        // has finished all of its work, so no DLSS work is in flight here and every feature is released or
        // pending. No need to wait for the GPU, which would also run unrelated wgpu callbacks here (this can
        // itself run inside one).
        self.release_pending_features();
        // This can run inside a wgpu callback or while the queue is dropped, where panicking would unwind
        // through wgpu. After device loss there is nothing left to clean up, so ignore failures.
        unsafe {
            let hal_device = self.device.as_hal::<Vulkan>().unwrap();
            let _ = check_ngx_result(NVSDK_NGX_VULKAN_DestroyParameters(self.parameters));
            let _ = check_ngx_result(NVSDK_NGX_VULKAN_Shutdown1(hal_device.raw_device().handle()));
        }
    }
}

unsafe impl Send for DlssSdk {}
unsafe impl Sync for DlssSdk {}

/// An NGX feature (one DLSS Super Resolution or Ray Reconstruction instance), released when the last
/// reference is dropped.
///
/// The DLSS object holds one reference. Every command buffer that uses the feature holds another until the
/// GPU has finished executing it, or until the command buffer is dropped without being submitted. The feature
/// is therefore never released while the GPU may still use it, and dropping the DLSS object never stalls.
pub struct FeatureHandle {
    feature: *mut NVSDK_NGX_Handle,
    sdk: Arc<Mutex<DlssSdk>>,
    pending_releases: Arc<PendingReleases>,
}

impl FeatureHandle {
    /// Requires the SDK lock (`locked_sdk` must be the locked `sdk`).
    pub fn new(
        feature: *mut NVSDK_NGX_Handle,
        sdk: Arc<Mutex<DlssSdk>>,
        locked_sdk: &DlssSdk,
    ) -> Arc<Self> {
        Arc::new(Self {
            feature,
            sdk,
            pending_releases: Arc::clone(&locked_sdk.pending_releases),
        })
    }

    pub fn raw(&self) -> *mut NVSDK_NGX_Handle {
        self.feature
    }

    pub fn sdk(&self) -> &Arc<Mutex<DlssSdk>> {
        &self.sdk
    }

    /// Keeps the feature, and the texture views NGX reads or writes, alive until the GPU has finished the work
    /// recorded in `command_encoder`.
    ///
    /// NGX uses the views through raw Vulkan handles that wgpu doesn't track, so without this a caller dropping
    /// a view right after encoding would let wgpu destroy it while the command buffer still uses it. Each view
    /// also keeps its texture alive.
    pub fn keep_alive_until_done(
        self: &Arc<Self>,
        command_encoder: &CommandEncoder,
        texture_views: Vec<TextureView>,
    ) {
        let feature = Arc::clone(self);
        command_encoder.on_submitted_work_done(move || drop((feature, texture_views)));
    }
}

impl Drop for FeatureHandle {
    fn drop(&mut self) {
        let feature = RawFeature(self.feature);
        // NGX is not thread safe, so serialize with the other NGX calls, which all happen under the SDK lock.
        // Never block on it: this can run inside a wgpu callback on a thread that already holds the lock.
        match self.sdk.try_lock() {
            Ok(mut sdk) => {
                release_feature(feature);
                sdk.release_pending_features();
            }
            Err(TryLockError::Poisoned(sdk)) => {
                release_feature(feature);
                sdk.into_inner().release_pending_features();
            }
            Err(TryLockError::WouldBlock) => self
                .pending_releases
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(feature),
        }
    }
}

// SAFETY: the raw feature handle is only used under the SDK lock
unsafe impl Send for FeatureHandle {}
unsafe impl Sync for FeatureHandle {}
