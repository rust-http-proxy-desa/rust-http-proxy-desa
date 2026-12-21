//! Which graphics backend the window renders with.
//!
//! By default wgpu tries Vulkan first. On some Windows machines (laptops with
//! two GPUs, third-party Vulkan layers) that hangs or kills the process while
//! the window is being created, with nothing to show for it. DX12 is native to
//! Windows and works there, so it is the default on Windows.

use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};
use eframe::wgpu::Backends;

/// Environment variable that picks the backend (`dx12`, `vulkan`, `opengl`).
pub const BACKEND_VAR: &str = "WGPU_BACKEND";

/// Graphics configuration for the window.
///
/// `backend_forced` says the user set [`BACKEND_VAR`]: then wgpu's own
/// handling of it applies untouched. Otherwise, on `windows`, only DX12 is
/// tried; elsewhere wgpu's defaults apply.
pub fn wgpu_configuration(backend_forced: bool, windows: bool) -> WgpuConfiguration {
    let mut configuration = WgpuConfiguration::default();
    if windows && !backend_forced {
        if let WgpuSetup::CreateNew(setup) = &mut configuration.wgpu_setup {
            setup.instance_descriptor.backends = Backends::DX12;
        }
    }
    configuration
}

/// [`wgpu_configuration`] for this machine and its environment.
pub fn default_configuration() -> WgpuConfiguration {
    let forced = std::env::var_os(BACKEND_VAR).is_some_and(|value| !value.is_empty());
    wgpu_configuration(forced, cfg!(windows))
}

/// Backends that `configuration` will try, when it creates its own instance.
pub fn backends(configuration: &WgpuConfiguration) -> Option<Backends> {
    match &configuration.wgpu_setup {
        WgpuSetup::CreateNew(setup) => Some(setup.instance_descriptor.backends),
        WgpuSetup::Existing(_) => None,
    }
}
