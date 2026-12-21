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
fn the_start_entry_names_the_version_and_the_executable() {
    let exe = Path::new("app").join("proxy-gui.exe");
    let text = report::start_entry(Some(&exe));
    assert!(text.contains(env!("CARGO_PKG_VERSION")), "{text}");
    assert!(text.contains(&exe.display().to_string()), "{text}");
    assert!(report::start_entry(None).contains("exe unknown"));
}

#[test]
fn a_window_failure_names_the_error_the_graphics_hint_and_the_log() {
    let log = Path::new("cfg").join("proxy-gui.log");
    let text = report::dialog_text(&Fatal::Window("no suitable adapter".into()), &log, Ok(()));
    assert!(text.contains("no suitable adapter"), "{text}");
    assert!(text.contains("WGPU_BACKEND"), "{text}");
    assert!(text.contains(&log.display().to_string()), "{text}");
}

#[test]
fn a_panic_names_the_error_and_says_when_the_log_could_not_be_written() {
    let log = Path::new("cfg").join("proxy-gui.log");
    let error = io::Error::new(io::ErrorKind::PermissionDenied, "access denied");
    let text = report::dialog_text(&Fatal::Panic("boom".into()), &log, Err(&error));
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
