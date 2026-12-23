use std::ffi::OsString;
use std::io;
use std::path::Path;

use proxy_gui::report::{self, Fatal};

#[test]
fn entries_are_appended_and_the_directory_is_created() {
    let dir = tempfile::tempdir().unwrap();
    let log = report::log_path(&dir.path().join("not-yet-created"));
    report::append(&log, "fatal", "first").unwrap();
    report::append(&log, "fatal", "second").unwrap();
    let text = std::fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].ends_with("[fatal] first"), "{text}");
    assert!(lines[1].ends_with("[fatal] second"), "{text}");
}

#[test]
fn the_log_lives_in_the_config_directory() {
    let log = report::log_path(Path::new("cfg"));
    assert_eq!(log, Path::new("cfg").join("proxy-gui.log"));
}

#[test]
fn the_log_lives_next_to_the_executable() {
    let exe = Path::new("app").join("proxy-gui.exe");
    let log = report::log_path_beside(Some(&exe), Path::new("cfg"));
    assert_eq!(log, Path::new("app").join("proxy-gui.log"));
}

#[test]
fn without_a_known_executable_folder_the_log_falls_back_to_the_config_directory() {
    let fallback = Path::new("cfg").join("proxy-gui.log");
    assert_eq!(report::log_path_beside(None, Path::new("cfg")), fallback);
    assert_eq!(
        report::log_path_beside(Some(Path::new("proxy-gui.exe")), Path::new("cfg")),
        fallback
    );
}

#[test]
fn the_start_entry_names_the_version_the_executable_and_the_home() {
    let exe = Path::new("app").join("proxy-gui.exe");
    let text = report::start_entry(Some(&exe), Path::new("home"));
    assert!(text.contains(proxy_gui::VERSION), "{text}");
    assert!(text.contains(&exe.display().to_string()), "{text}");
    assert!(text.contains("home home"), "{text}");
    assert!(text.contains("WGPU_BACKEND"), "{text}");
    assert!(report::start_entry(None, Path::new("h")).contains("exe unknown"));
}

/// The one test that touches the process-wide log, so the order is fixed.
#[test]
fn milestones_stall_and_first_frame_go_to_the_log_that_was_set() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("proxy-gui.log");
    report::note("early", "before the log is set: dropped");
    report::set_log(log.clone());
    report::note("init", "graphics ready");

    report::watch_for_stall(std::time::Duration::from_millis(50));
    std::thread::sleep(std::time::Duration::from_millis(400));
    report::first_frame();
    report::first_frame();

    let text = std::fs::read_to_string(&log).unwrap();
    assert!(!text.contains("early"), "{text}");
    assert!(text.contains("[init] graphics ready"), "{text}");
    assert!(text.contains("[stall] no frame drawn"), "{text}");
    assert_eq!(text.matches("[ready]").count(), 1, "{text}");
}

#[test]
fn a_window_failure_names_the_error_the_graphics_hint_and_the_log() {
    let log = Path::new("cfg").join("proxy-gui.log");
    let text = report::dialog_text(
        &Fatal::Window("no suitable adapter".into()),
        &log,
        Ok(()),
        true,
    );
    assert!(text.contains("no suitable adapter"), "{text}");
    assert!(text.contains("WGPU_BACKEND"), "{text}");
    assert!(text.contains(&log.display().to_string()), "{text}");
}

#[test]
fn a_panic_names_the_error_and_says_when_the_log_could_not_be_written() {
    let log = Path::new("cfg").join("proxy-gui.log");
    let error = io::Error::new(io::ErrorKind::PermissionDenied, "access denied");
    let text = report::dialog_text(&Fatal::Panic("boom".into()), &log, Err(&error), true);
    assert!(text.contains("boom"), "{text}");
    assert!(text.contains("access denied"), "{text}");
    assert!(
        !text.contains("WGPU_BACKEND"),
        "no graphics hint for a panic: {text}"
    );
}

#[test]
fn panic_payloads_are_turned_into_text() {
    let payload = std::panic::catch_unwind(|| panic!("static text")).unwrap_err();
    assert_eq!(report::payload_text(&*payload), "static text");

    let payload = std::panic::catch_unwind(|| panic!("{}", "formatted")).unwrap_err();
    assert_eq!(report::payload_text(&*payload), "formatted");

    let payload = std::panic::catch_unwind(|| std::panic::panic_any(42_u8)).unwrap_err();
    assert_eq!(report::payload_text(&*payload), "unknown panic");
}

// ---- no graphical session (a Linux server or container) ----

#[test]
fn without_a_display_the_window_error_suggests_the_cli() {
    let log = Path::new("cfg").join("proxy-gui.log");
    let text = report::dialog_text(&Fatal::Window("x".into()), &log, Ok(()), false);
    for expected in [
        "No hay una sesión gráfica",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "proxy-cli",
    ] {
        assert!(text.contains(expected), "no {expected:?} in:\n{text}");
    }
    assert!(text.contains(&log.display().to_string()), "{text}");
}

#[test]
fn with_a_display_the_text_is_unchanged() {
    let log = Path::new("cfg").join("proxy-gui.log");
    let text = report::dialog_text(&Fatal::Window("x".into()), &log, Ok(()), true);
    assert!(!text.contains("No hay una sesión gráfica"), "{text}");
    assert!(text.contains("WGPU_BACKEND"), "{text}");
}

#[test]
fn a_panic_never_gets_the_display_hint() {
    let log = Path::new("cfg").join("proxy-gui.log");
    let text = report::dialog_text(&Fatal::Panic("boom".into()), &log, Ok(()), false);
    assert!(!text.contains("No hay una sesión gráfica"), "{text}");
}

#[test]
fn has_display_is_always_true_outside_linux() {
    assert!(report::has_display(false, |_| None));
}

fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<OsString> {
    move |name| {
        pairs
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| OsString::from(value))
    }
}

#[test]
fn on_linux_a_display_variable_is_needed() {
    assert!(!report::has_display(true, |_| None));
    assert!(report::has_display(true, env(&[("DISPLAY", ":0")])));
    assert!(report::has_display(
        true,
        env(&[("WAYLAND_DISPLAY", "wayland-0")])
    ));
    assert!(
        !report::has_display(true, env(&[("DISPLAY", "")])),
        "an empty value is no display"
    );
    assert!(!report::has_display(
        true,
        env(&[("DISPLAY", ""), ("WAYLAND_DISPLAY", "")])
    ));
}
