// The panic hook is process-wide, so this test has a binary of its own.

use proxy_gui::report;

#[test]
fn every_panic_is_written_to_the_log_with_its_thread_and_location() {
    let dir = tempfile::tempdir().unwrap();
    let log = report::log_path(dir.path());
    report::install_panic_hook(log.clone());

    let worker = std::thread::Builder::new()
        .name("worker".into())
        .spawn(|| panic!("worker failed"))
        .unwrap();
    assert!(worker.join().is_err());

    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("[panic]"), "{text}");
    assert!(text.contains("thread 'worker'"), "{text}");
    assert!(text.contains("worker failed"), "{text}");
    assert!(text.contains("panic_hook.rs"), "{text}");
}
