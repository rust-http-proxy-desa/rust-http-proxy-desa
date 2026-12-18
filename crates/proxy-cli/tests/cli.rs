use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::process::{Command, Stdio};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_proxy-cli"))
}

fn output(args: &[&str]) -> (i32, String, String) {
    let out = cli().args(args).output().unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn help_offers_no_option_to_choose_the_listen_address() {
    for args in [vec!["--help"], vec!["run", "--help"]] {
        let (code, stdout, _) = output(&args);
        assert_eq!(code, 0);
        let text = stdout.to_lowercase();
        for forbidden in ["--host", "--bind", "--address", "--listen", "0.0.0.0"] {
            assert!(!text.contains(forbidden), "{args:?} mentions {forbidden}");
        }
    }
}

#[test]
fn a_host_option_is_rejected_as_a_usage_error() {
    let (code, _, _) = output(&["run", "--host", "0.0.0.0"]);
    assert_eq!(code, 1);
    let (code, _, _) = output(&["run", "--bind", "0.0.0.0:8080"]);
    assert_eq!(code, 1);
}

#[test]
fn an_unknown_mode_is_a_usage_error() {
    let (code, _, stderr) = output(&["run", "--mode", "nope"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("unknown mode"), "{stderr}");
}

#[test]
fn a_busy_port_exits_with_code_2() {
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = busy.local_addr().unwrap().port().to_string();
    let dir = tempfile::tempdir().unwrap();
    let (code, _, stderr) = output(&[
        "--data-dir",
        dir.path().to_str().unwrap(),
        "--config-dir",
        dir.path().join("config").to_str().unwrap(),
        "run",
        "--port",
        &port,
    ]);
    assert_eq!(code, 2);
    assert!(stderr.contains("already in use"), "{stderr}");
}

#[test]
fn run_announces_the_loopback_address_and_can_be_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let mut child = cli()
        .args([
            "--data-dir",
            dir.path().to_str().unwrap(),
            "--config-dir",
            dir.path().join("config").to_str().unwrap(),
            "run",
            "--port",
            "0",
            "--mode",
            "record",
        ])
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stderr.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert!(line.starts_with("listening on 127.0.0.1:"), "{line}");
    assert!(line.contains("mode: record"), "{line}");
    child.kill().unwrap();
    child.wait().unwrap();
}

#[test]
fn sets_can_be_created_listed_and_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().to_str().unwrap();
    assert_eq!(output(&["--data-dir", d, "sets", "create", "mi-app"]).0, 0);
    let (code, stdout, _) = output(&["--data-dir", d, "sets", "list"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("mi-app"), "{stdout}");
    assert!(stdout.contains("default"), "{stdout}");
    assert_eq!(
        output(&["--data-dir", d, "sets", "create", "../escape"]).0,
        1
    );
    assert_eq!(output(&["--data-dir", d, "sets", "delete", "mi-app"]).0, 0);
    assert_eq!(output(&["--data-dir", d, "sets", "delete", "mi-app"]).0, 1);
}

#[test]
fn responses_list_on_an_empty_set_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, _) = output(&[
        "--data-dir",
        dir.path().to_str().unwrap(),
        "responses",
        "list",
    ]);
    assert_eq!(code, 0);
    assert!(stdout.is_empty());
}

#[test]
fn ca_export_writes_only_the_public_certificate_and_is_stable() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    let target = dir.path().join("ca.pem");
    let args = |path: &std::path::Path| {
        vec![
            "--config-dir".to_string(),
            config.to_str().unwrap().to_string(),
            "ca".to_string(),
            "export".to_string(),
            path.to_str().unwrap().to_string(),
        ]
    };
    let run = |path: &std::path::Path| {
        let a = args(path);
        let refs: Vec<&str> = a.iter().map(String::as_str).collect();
        output(&refs)
    };
    assert_eq!(run(&target).0, 0);
    let first = std::fs::read_to_string(&target).unwrap();
    assert!(first.contains("BEGIN CERTIFICATE"));
    assert!(!first.contains("PRIVATE KEY"));

    let again = dir.path().join("again.pem");
    assert_eq!(run(&again).0, 0);
    assert_eq!(
        std::fs::read_to_string(&again).unwrap(),
        first,
        "same CA every time"
    );

    let bad = dir.path().join("missing-dir/ca.pem");
    assert_eq!(run(&bad).0, 2);
}
