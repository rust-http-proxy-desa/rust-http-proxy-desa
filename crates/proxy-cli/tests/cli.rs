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
    assert!(stderr.contains("refresh"), "{stderr}");
}

#[test]
fn the_refresh_mode_can_be_started_and_is_in_the_help() {
    let (code, stdout, _) = output(&["run", "--help"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("refresh"), "{stdout}");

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
            "refresh",
        ])
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stderr.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(line.contains("mode: refresh"), "{line}");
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

/// `proxy-cli --config-dir <dir> ca env <extra…>`.
fn ca_env(config: &std::path::Path, extra: &[&str]) -> (i32, String, String) {
    let mut args = vec!["--config-dir", config.to_str().unwrap(), "ca", "env"];
    args.extend_from_slice(extra);
    output(&args)
}

#[test]
fn ca_env_prints_the_four_snippets_with_the_port_and_the_config_dir() {
    let dir = tempfile::tempdir().unwrap();
    // The syntax is fixed: without `--shell` it follows the system.
    let (code, stdout, _) = ca_env(dir.path(), &["--shell", "posix", "--port", "9090"]);
    assert_eq!(code, 0);
    for title in [
        "# Node",
        "# curl",
        "# Python (requests)",
        "# Proxy variables",
    ] {
        assert!(stdout.contains(title), "no {title:?} in:\n{stdout}");
    }
    assert!(
        stdout.contains("HTTPS_PROXY=http://127.0.0.1:9090"),
        "{stdout}"
    );
    let cert = dir.path().join("ca").join("ca-cert.pem");
    assert!(
        stdout.contains(&format!("NODE_EXTRA_CA_CERTS='{}'", cert.display())),
        "{stdout}"
    );
    assert!(stdout.contains("NODE_USE_ENV_PROXY=1"), "{stdout}");
}

#[test]
fn ca_env_uses_8080_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, _) = ca_env(dir.path(), &["--shell", "posix"]);
    assert_eq!(code, 0);
    assert!(
        stdout.contains("HTTPS_PROXY=http://127.0.0.1:8080"),
        "{stdout}"
    );
}

#[test]
fn ca_env_can_write_powershell() {
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, _) = ca_env(dir.path(), &["--shell", "powershell"]);
    assert_eq!(code, 0);
    for expected in ["$env:NODE_EXTRA_CA_CERTS", "curl.exe", "--ssl-no-revoke"] {
        assert!(stdout.contains(expected), "no {expected:?} in:\n{stdout}");
    }
    assert!(!stdout.contains("export "), "{stdout}");

    let (code, stdout, _) = ca_env(dir.path(), &["--shell", "posix"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("export "), "{stdout}");
    assert!(!stdout.contains("$env:"), "{stdout}");
}

#[test]
fn ca_env_defaults_to_the_syntax_of_the_system() {
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, _) = ca_env(dir.path(), &[]);
    assert_eq!(code, 0);
    if cfg!(windows) {
        assert!(stdout.contains("$env:"), "{stdout}");
        assert!(!stdout.contains("export "), "{stdout}");
    } else {
        assert!(stdout.contains("export "), "{stdout}");
        assert!(!stdout.contains("$env:"), "{stdout}");
    }
}

#[test]
fn ca_env_rejects_an_unknown_shell() {
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, _) = ca_env(dir.path(), &["--shell", "fish"]);
    assert_eq!(code, 1);
    assert!(stdout.is_empty(), "nothing is printed on a usage error");
}

#[test]
fn ca_env_never_prints_the_private_key() {
    let dir = tempfile::tempdir().unwrap();
    let (code, stdout, stderr) = ca_env(dir.path(), &[]);
    assert_eq!(code, 0);
    let key = std::fs::read_to_string(dir.path().join("ca").join("ca-key.pem")).unwrap();
    assert!(key.contains("PRIVATE KEY"));
    for text in [&stdout, &stderr] {
        assert!(!text.contains("ca-key"), "{text}");
        assert!(!text.contains("PRIVATE KEY"), "{text}");
        assert!(!text.contains(key.trim()), "{text}");
    }
}

#[test]
fn ca_env_creates_the_ca_like_export_does() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!dir.path().join("ca").exists());
    let (code, _, _) = ca_env(dir.path(), &[]);
    assert_eq!(code, 0);
    assert!(dir.path().join("ca").join("ca-cert.pem").is_file());
}

#[test]
fn ca_env_notes_are_comments_in_english() {
    let dir = tempfile::tempdir().unwrap();
    let (_, stdout, _) = ca_env(dir.path(), &["--shell", "posix"]);
    let scope: Vec<&str> = stdout
        .lines()
        .filter(|line| line.contains("Affects this terminal only"))
        .collect();
    assert_eq!(scope.len(), 4, "one scope line per snippet:\n{stdout}");
    assert!(scope.iter().all(|line| line.starts_with("# ")), "{scope:?}");
    assert!(stdout.contains("# Needs Node 22.21 or 24.5+"), "{stdout}");
    assert_eq!(stdout.matches("# Replaces (does not extend)").count(), 2);
    assert!(
        !stdout.contains("revocation"),
        "that one is for PowerShell only"
    );
}

#[cfg(unix)]
#[test]
fn a_config_dir_with_a_space_and_a_quote_still_works() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("it's mine");
    let (code, stdout, _) = ca_env(&config, &[]);
    assert_eq!(code, 0);
    // Only the first block: the curl one is a command, not a setting.
    let node = stdout.split("\n\n").next().unwrap();
    let script = format!("{node}\nprintf %s \"$NODE_EXTRA_CA_CERTS\"");
    let out = Command::new("sh").args(["-c", &script]).output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        config.join("ca").join("ca-cert.pem").to_str().unwrap()
    );
}

#[cfg(unix)]
#[test]
fn a_config_dir_the_shell_cannot_quote_is_a_usage_error() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("two\nlines");
    let (code, stdout, stderr) = ca_env(&config, &[]);
    assert_eq!(code, 1);
    assert!(stdout.is_empty(), "{stdout}");
    assert!(stderr.contains("ca export"), "{stderr}");
}

#[test]
fn help_lists_ca_env() {
    let (code, stdout, _) = output(&["ca", "--help"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("env"), "{stdout}");
    assert!(stdout.contains("export"), "{stdout}");
}

/// Runs `sets list` with its home in `home`, so the default data folder is
/// temporary too.
fn sets_list(home: &std::path::Path, extra: &[&str]) -> (String, String) {
    let out = cli()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .args(["--config-dir", home.join("cfg").to_str().unwrap()])
        .args(extra)
        .args(["sets", "list"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// A data folder with one set called `name`.
fn data_with_set(dir: &std::path::Path, name: &str) {
    std::fs::create_dir_all(dir.join("sets").join(name).join("responses")).unwrap();
    std::fs::write(
        dir.join("state.json"),
        format!(r#"{{"active_set":"{name}"}}"#),
    )
    .unwrap();
}

fn remember(home: &std::path::Path, dir: &std::path::Path) {
    proxy_core::location::save_preference(&home.join("cfg"), Some(dir)).unwrap();
}

#[test]
fn the_remembered_data_folder_is_used_unless_another_is_given() {
    let home = tempfile::tempdir().unwrap();
    let (mine, other) = (home.path().join("mine"), home.path().join("other"));
    data_with_set(&mine, "chosen");
    data_with_set(&other, "explicit");
    remember(home.path(), &mine);

    let (stdout, stderr) = sets_list(home.path(), &[]);
    assert!(stdout.contains("chosen"), "{stdout}");
    assert!(!stderr.contains("warning"), "{stderr}");
    let (stdout, _) = sets_list(home.path(), &["--data-dir", other.to_str().unwrap()]);
    assert!(stdout.contains("explicit"), "{stdout}");
}

#[test]
fn a_missing_data_folder_is_warned_about_and_the_default_is_used() {
    let home = tempfile::tempdir().unwrap();
    let gone = home.path().join("gone");
    remember(home.path(), &gone);
    let (stdout, stderr) = sets_list(home.path(), &[]);
    let default = home.path().join(".http-proxy").join("data");
    assert!(stdout.contains("default"), "{stdout}");
    assert!(
        stderr.contains(&format!(
            "warning: data folder {} is not available; using {}",
            gone.display(),
            default.display()
        )),
        "{stderr}"
    );
    assert!(default.is_dir());
    assert!(!gone.exists());
}

#[test]
fn the_selective_mode_can_be_started_and_is_in_the_help() {
    let (code, stdout, _) = output(&["run", "--help"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("selective"), "{stdout}");
    let (_, _, stderr) = output(&["run", "--mode", "nope"]);
    assert!(stderr.contains("selective"), "{stderr}");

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
            "selective",
        ])
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stderr.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(line.contains("mode: selective"), "{line}");
}
