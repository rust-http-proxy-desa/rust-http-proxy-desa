use eframe::wgpu::Backends;
use proxy_gui::graphics::{backends, wgpu_configuration};

#[test]
fn windows_uses_dx12_only_when_the_user_did_not_choose_a_backend() {
    let configuration = wgpu_configuration(false, true);
    assert_eq!(backends(&configuration), Some(Backends::DX12));
}

#[test]
fn a_backend_chosen_by_the_user_is_left_to_wgpu() {
    let default = wgpu_configuration(true, false);
    let forced_on_windows = wgpu_configuration(true, true);
    assert_eq!(backends(&forced_on_windows), backends(&default));
}

#[test]
fn other_systems_keep_the_wgpu_defaults() {
    let configuration = wgpu_configuration(false, false);
    assert_eq!(
        backends(&configuration),
        backends(&wgpu_configuration(true, false))
    );
}
