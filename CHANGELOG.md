# v7.0.0

* Upgrade to wgpu 31
* Bump DLSS SDK to v310.9.16
* Fix Windows builds linking the dynamic-CRT NGX library when `crt-static` is enabled only for the target (e.g. with `--target`)
* Link `advapi32` and `user32` on Windows, which the NGX static library needs
* Fix the Vulkan SDK include directory lookup when cross-compiling
* Rebuild when `DLSS_SDK` or `VULKAN_SDK` change, instead of linking the previously configured SDK
* Enable the Vulkan `bufferDeviceAddress` device feature, which NGX uses but doesn't list in its requirements, when wgpu doesn't already enable it
* `DlssSuperResolution::suggested_jitter` now uses at least 32 jitter phases, like `DlssRayReconstruction` (previously 8 at DLAA and 18 at Quality), improving anti-aliasing quality
* `suggested_jitter` now starts the Halton sequence at index 1, so no jitter sample lands exactly on the pixel corner
* Fix wgpu zero-clearing DLSS output textures that were not written by anything else, by marking them as initialized
* Fix dropping DLSS objects racing with queue submissions from other threads, which could cause device loss. `DlssSuperResolution` and `DlssRayReconstruction` no longer call `vkDeviceWaitIdle` when dropped: their NGX feature is released once the GPU has finished every command buffer that uses it, so dropping never stalls, and a command buffer returned by `render` may be submitted after its DLSS object was dropped
* `DlssSdk` must not be locked while submitting, polling, or dropping a DLSS feature object, since features are released under its lock from wgpu callbacks
* `DlssSdk` no longer calls `vkDeviceWaitIdle` when dropped, and no longer panics if the device is lost

# v6.0.1

* Fix `DlssSuperResolution::render_resolution` returning the minimum render resolution instead of the optimal one for the chosen quality mode

# v6.0.0

* Bump DLSS SDK to v310.9.1
* Add support for aarch64 on Linux and Windows
* Add `transparency_overlay`, `color_before_transparency`, `depth_of_field_guide`, `responsivity_mask`, `alpha`, and `dlss_output_alpha` to `DlssRayReconstructionRenderParameters`
* Remove `bias` from `DlssRayReconstructionRenderParameters`
* `DlssRayReconstruction::new` now returns an error if `DlssFeatureFlags::AutoExposure` is set
* Fix dlss_wgpu incorrectly turning errors into Result::Ok(())
* Add DlssError::Unknown

# v5.0.0

* Upgrade to wgpu 30
* Bump DLSS SDK to v310.7.0

# v4.0.0
* Remove glam dependency
* `request_device` now accepts an `Option<Limits>` since wgpu's `open_with_callback` now requires it. The `Option<Limits>` will be used if provided, otherwise the value will fall back to `adapter.limits()`.
* Upgrade to wgpu 29
* Bump DLSS SDK to v310.5.3

# v3.0.0
* Upgrade to wgpu 28
* Bump DLSS SDK to v310.5.0
* DlssSuperResolution::render and DlssRayReconstruction::render now return a CommandBuffer that you must submit to a queue in a specific way. Read the documentation for more info.

# v2.0.0
* Upgrade to wgpu 27

# v1.0.1
* Lookup $DLSS_SDK at runtime, instead of compiling it into the binary for finding DLSS DLL locations
* Fix README instructions to mention that you need both the DLSS and DLSS-RR DLLs to use DLSS-RR
* Bump DLSS SDK to v310.4.0

# v1.0.0
* Initial release
