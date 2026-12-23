//! Certificate trust without touching the system: the fingerprint, the commands
//! each platform runs, and the state and the install against a fake system
//! (contracts/os-trust.md).

mod common;

use std::path::{Path, PathBuf};

use common::FakeRunner;
use proxy_core::trust::{
    install, install_plan, remove, remove_plan, sha1_of_pem, status, status_plan, Cmd, Platform,
    TrustFailure, TrustOutcome, TrustState,
};

/// Two certificates made once with
/// `openssl req -x509 -newkey rsa:2048 -nodes -keyout /dev/null -subj "/CN=fixture-a" -days 36500`
/// and their fingerprints with `openssl x509 -noout -fingerprint -sha1`
/// (without the colons, in lowercase).
const FIXTURE_A: &str = "-----BEGIN CERTIFICATE-----\nMIIDCzCCAfOgAwIBAgIUbbs5P0AWlN6K+Cd53ZZvKW2q9wYwDQYJKoZIhvcNAQEL\nBQAwFDESMBAGA1UEAwwJZml4dHVyZS1hMCAXDTI2MTIyMzEyMTM1N1oYDzIxMjYx\nMTI5MTIxMzU3WjAUMRIwEAYDVQQDDAlmaXh0dXJlLWEwggEiMA0GCSqGSIb3DQEB\nAQUAA4IBDwAwggEKAoIBAQClT6w9FLYEP1ljISaZSbehaKNETGPp0rzHNQCPNgtJ\nWVzOlf2bl1b3uv20W9PXuR7GyLIRCmfhCOsxmOeNBeJzAzlUKCkXh9zBQa7HmHok\nwDMNxuTJgP0sBHF6uFFppBbFmfu0Y7IgbVBl1P/obfQMB8CVwCAaPNs/z52vd1/w\nIccCMJgA5BtYlHNlqBJzz6j85L6LG2Km7BBVTVq/YNzjKvubD2qyPY8IT7JpNwr5\nKDkP2k9sFJ8cSmjtpMVrH05as2q8n18DmJDUsOaQfKBX8SdY+iL6ukR4d84iz3/d\n+ptqofoBUQc1PPsEffjeL17EFbvrrcF9oYOqBgUHopInAgMBAAGjUzBRMB0GA1Ud\nDgQWBBStWBh/xFdCdOyfAj8mzgtg5oREezAfBgNVHSMEGDAWgBStWBh/xFdCdOyf\nAj8mzgtg5oREezAPBgNVHRMBAf8EBTADAQH/MA0GCSqGSIb3DQEBCwUAA4IBAQBg\n24uuhlqknrQBu37BhPqzMXjNs2VNZGxVhu8Xe5GUiiVhlQ8BrsUQlmxbyBbosZES\ndiSnTGzgIhX3eH+WdHEYMiMvIk3TOPv2ukoF4fHUq5UFR4nkcElefC6V6HF3rgGf\n+PM9bBqeaJvm+N7/H1PtEegfjND/WmDdXvQ+IjWPkwDTfa00yMmDgVGPZjNXgErG\nv0qcEH98P9d/haOQlelN/9nJ1Go/SNKS/LB34V4r9txplpRHOPXppUTFNoBzuPxL\nDxtvzSUPOEIflyfwPDyMkLzOgtARsYgMbGDI48WtFmmy+KQNGyxYaTO+D4NHSEph\npJL2yXdZDmNQKr8Cq9eh\n-----END CERTIFICATE-----\n";
const FIXTURE_A_SHA1: &str = "79913ea7d15d9b083633520be99acd1b51bd44c8";
const FIXTURE_B: &str = "-----BEGIN CERTIFICATE-----\nMIIDCzCCAfOgAwIBAgIUY/M/WE6oHdjdooOsMfUEqEal3TMwDQYJKoZIhvcNAQEL\nBQAwFDESMBAGA1UEAwwJZml4dHVyZS1iMCAXDTI2MTIyMzEyMTM1N1oYDzIxMjYx\nMTI5MTIxMzU3WjAUMRIwEAYDVQQDDAlmaXh0dXJlLWIwggEiMA0GCSqGSIb3DQEB\nAQUAA4IBDwAwggEKAoIBAQDd4C0o8qnBvxWXDCwxCiKH62Z4H5J5Y1NU/nzcfD+y\naIT2UZWpE7TwsyzmN2T7WMrv6uByU+kymDWTQxFvLwN3LboOiGFPziuyAdeZ1bte\nWyEU5y+OlKljDzYCsQNoT2Fu9foV3cKuFhGJe47+9wi+xQS87gK0Il1uoTm3dQle\natYPacyrIoQPJCD9rKwecPLyBJlJuf80ItpzabnYZ1Wo40SiUgeh7tZNeNpHQGNQ\nYJloEDQZHtS5WJGC+FGz17e3PFAD5RP45GMDbXh17uMnVJcNedvGyEFPvZwEvXYV\n7qPkE67RMmdzjQwZWipX8iivGmYWG8YUvA1NGgMBlq/TAgMBAAGjUzBRMB0GA1Ud\nDgQWBBSSHPETbXaZEqAiO222qOiMiVMhujAfBgNVHSMEGDAWgBSSHPETbXaZEqAi\nO222qOiMiVMhujAPBgNVHRMBAf8EBTADAQH/MA0GCSqGSIb3DQEBCwUAA4IBAQDY\nAClJlQ9xD7Fplsy+2s8Clm4SttKKTVjD/xHlai8PwBNzgA64/WKrtCFw9vU/tQnG\nXBSmQ3UGMbmkd+NmK6Q5Ic/0VtJaeaHNcz1AuMSt0orVYH55NPnmnEGLK5OS4Kss\n2taUrGppo3Vj52FpZXUesXAx5NonL1GLiYeLh2kV1DIoPdGVrZvZwY4qUT+cfVy2\nOHG4KX7OeDTF6Hr4fgP1yWFVs+WD3AvKpQORFTpzjss3fWytLGoQL0XVfj8r1uDM\njMJdXOMymUSzRaXG/YCsSiTG8FiUgpcv4ddQChfn6rmPPJlLdzq9IozzugJ4GScW\nJN4PKu0+krzj4uXGTSQq\n-----END CERTIFICATE-----\n";
const FIXTURE_B_SHA1: &str = "2b5b3355df10365c1356c9af5c00ce9558ea6d2e";

/// A folder with `ca-cert.pem` holding `pem`.
fn cert_with(pem: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ca-cert.pem");
    std::fs::write(&path, pem).unwrap();
    (dir, path)
}

fn programs(runner: &FakeRunner) -> Vec<String> {
    runner
        .calls()
        .iter()
        .map(|c| {
            format!(
                "{} {}",
                c.program,
                c.args.first().cloned().unwrap_or_default()
            )
        })
        .collect()
}

fn is_add(cmd: &Cmd) -> bool {
    cmd.args
        .iter()
        .any(|a| a == "add-trusted-cert" || a == "-addstore")
}

// ---- fingerprint ----

#[test]
fn sha1_of_pem_matches_openssl() {
    assert_eq!(sha1_of_pem(FIXTURE_A).unwrap(), FIXTURE_A_SHA1);
    assert_eq!(sha1_of_pem(FIXTURE_B).unwrap(), FIXTURE_B_SHA1);
}

#[test]
fn sha1_of_pem_rejects_text_that_is_not_a_certificate() {
    for text in [
        "",
        "hello",
        "-----BEGIN CERTIFICATE-----\n!!!not base64!!!\n-----END CERTIFICATE-----\n",
        "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
    ] {
        assert!(sha1_of_pem(text).is_err(), "{text:?} was accepted");
    }
}

// ---- plans ----

fn cmd(program: &'static str, args: &[&str]) -> Cmd {
    Cmd {
        program,
        args: args.iter().map(|a| a.to_string()).collect(),
    }
}

#[test]
fn the_status_plans_are_the_ones_of_the_contract() {
    let cert = Path::new("/home/ana/ca/ca-cert.pem");
    assert_eq!(
        status_plan(Platform::MacOs, cert, FIXTURE_A_SHA1),
        vec![cmd(
            "security",
            &["verify-cert", "-c", "/home/ana/ca/ca-cert.pem"]
        )]
    );
    assert_eq!(
        status_plan(Platform::Windows, cert, FIXTURE_A_SHA1),
        vec![
            cmd("certutil", &["-user", "-store", "Root", FIXTURE_A_SHA1]),
            cmd("certutil", &["-store", "Root", FIXTURE_A_SHA1]),
        ]
    );
    assert!(status_plan(Platform::Other, cert, FIXTURE_A_SHA1).is_empty());
}

#[test]
fn the_install_plans_are_the_ones_of_the_contract() {
    let cert = Path::new("/home/ana/ca/ca-cert.pem");
    assert_eq!(
        install_plan(Platform::MacOs, cert),
        vec![cmd(
            "security",
            &[
                "add-trusted-cert",
                "-r",
                "trustRoot",
                "/home/ana/ca/ca-cert.pem"
            ]
        )]
    );
    assert_eq!(
        install_plan(Platform::Windows, cert),
        vec![cmd(
            "certutil",
            &["-user", "-addstore", "Root", "/home/ana/ca/ca-cert.pem"]
        )]
    );
    assert!(install_plan(Platform::Other, cert).is_empty());
}

#[test]
fn no_command_has_d_sudo_or_the_key() {
    let cert = Path::new("/home/ana/ca/ca-cert.pem");
    for platform in [Platform::MacOs, Platform::Windows, Platform::Other] {
        let mut all = status_plan(platform, cert, FIXTURE_A_SHA1);
        all.extend(install_plan(platform, cert));
        for cmd in all {
            assert_ne!(cmd.program, "sudo");
            for arg in &cmd.args {
                assert_ne!(arg, "-d", "{cmd:?}");
                assert_ne!(arg, "sudo", "{cmd:?}");
                assert!(!arg.contains("ca-key"), "{cmd:?}");
            }
        }
    }
}

// ---- state ----

#[test]
fn the_state_on_macos_follows_the_exit_code() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    let trusted = FakeRunner::system(Platform::MacOs).installed(FIXTURE_A_SHA1);
    assert_eq!(
        status(Platform::MacOs, &cert, &trusted),
        TrustState::Installed
    );
    let clean = FakeRunner::system(Platform::MacOs);
    assert_eq!(
        status(Platform::MacOs, &cert, &clean),
        TrustState::NotInstalled
    );
}

#[test]
fn a_missing_certificate_file_is_unknown_not_uninstalled() {
    let dir = tempfile::tempdir().unwrap();
    let runner = FakeRunner::system(Platform::MacOs);
    let state = status(Platform::MacOs, &dir.path().join("nope.pem"), &runner);
    assert!(matches!(state, TrustState::Unknown(_)), "{state:?}");
    assert!(
        runner.calls().is_empty(),
        "nothing is asked about a file that is not there"
    );
}

#[test]
fn on_windows_the_user_store_is_asked_first_and_the_machine_one_only_if_needed() {
    let (_dir, cert) = cert_with(FIXTURE_A);

    let user = FakeRunner::system(Platform::Windows).installed(FIXTURE_A_SHA1);
    assert_eq!(
        status(Platform::Windows, &cert, &user),
        TrustState::Installed
    );
    assert_eq!(user.calls().len(), 1, "the second command is not run");

    let machine = FakeRunner::system(Platform::Windows).installed_for_the_machine(FIXTURE_A_SHA1);
    assert_eq!(
        status(Platform::Windows, &cert, &machine),
        TrustState::Installed
    );
    assert_eq!(machine.calls().len(), 2);

    let neither = FakeRunner::system(Platform::Windows);
    assert_eq!(
        status(Platform::Windows, &cert, &neither),
        TrustState::NotInstalled
    );
    assert_eq!(neither.calls().len(), 2);
}

#[test]
fn a_missing_tool_makes_the_state_unknown() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    for platform in [Platform::MacOs, Platform::Windows] {
        let runner = FakeRunner::system(platform).missing_tool();
        let state = status(platform, &cert, &runner);
        assert!(
            matches!(state, TrustState::Unknown(_)),
            "{platform:?}: {state:?}"
        );
    }
}

#[test]
fn a_timed_out_status_is_unknown() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    for platform in [Platform::MacOs, Platform::Windows] {
        let runner = FakeRunner::system(platform).status_timing_out();
        let state = status(platform, &cert, &runner);
        assert!(
            matches!(state, TrustState::Unknown(_)),
            "{platform:?}: {state:?}"
        );
    }
}

#[test]
fn other_platforms_have_no_state_and_run_nothing() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    let runner = FakeRunner::system(Platform::MacOs);
    assert_eq!(
        status(Platform::Other, &cert, &runner),
        TrustState::Unsupported
    );
    assert!(runner.calls().is_empty());
}

#[test]
fn a_regenerated_ca_is_not_reported_as_installed() {
    for platform in [Platform::MacOs, Platform::Windows] {
        let runner = FakeRunner::system(platform).installed(FIXTURE_A_SHA1);
        let (dir, cert) = cert_with(FIXTURE_A);
        assert_eq!(status(platform, &cert, &runner), TrustState::Installed);

        // The CA is created again: another certificate with the same name.
        std::fs::write(dir.path().join("ca-cert.pem"), FIXTURE_B).unwrap();
        assert_eq!(
            status(platform, &cert, &runner),
            TrustState::NotInstalled,
            "{platform:?}: the old certificate must not count"
        );
        assert_eq!(install(platform, &cert, &runner), TrustOutcome::Done);
        assert!(
            runner.calls().iter().any(is_add),
            "{platform:?}: the new certificate has to be added"
        );
        assert!(runner.is_installed(FIXTURE_B_SHA1));
        assert!(
            runner.is_installed(FIXTURE_A_SHA1),
            "the old one is left alone"
        );
    }
}

#[test]
fn windows_status_asks_about_the_hash_of_the_current_certificate() {
    let (_dir, cert) = cert_with(FIXTURE_B);
    let runner = FakeRunner::system(Platform::Windows);
    status(Platform::Windows, &cert, &runner);
    let first = &runner.calls()[0];
    assert_eq!(first.args.last().unwrap(), &sha1_of_pem(FIXTURE_B).unwrap());
}

// ---- install ----

#[test]
fn install_succeeds_and_the_state_is_checked_after() {
    let (_dir, cert) = cert_with(FIXTURE_A);

    let mac = FakeRunner::system(Platform::MacOs);
    assert_eq!(install(Platform::MacOs, &cert, &mac), TrustOutcome::Done);
    assert_eq!(
        programs(&mac),
        [
            "security verify-cert",
            "security add-trusted-cert",
            "security verify-cert"
        ]
    );
    assert!(mac.is_installed(FIXTURE_A_SHA1));

    let win = FakeRunner::system(Platform::Windows);
    assert_eq!(install(Platform::Windows, &cert, &win), TrustOutcome::Done);
    assert_eq!(
        programs(&win),
        [
            "certutil -user",  // user store
            "certutil -store", // machine store
            "certutil -user",  // -addstore
            "certutil -user",  // user store again
        ]
    );
    assert!(win.calls()[2].args.contains(&"-addstore".to_string()));
    assert!(win.is_installed(FIXTURE_A_SHA1));
}

#[test]
fn install_when_already_installed_runs_nothing() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    for platform in [Platform::MacOs, Platform::Windows] {
        let runner = FakeRunner::system(platform).installed(FIXTURE_A_SHA1);
        assert_eq!(install(platform, &cert, &runner), TrustOutcome::Done);
        assert!(!runner.calls().iter().any(is_add), "{platform:?}");
    }
}

#[test]
fn a_cancelled_install_is_not_an_error() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    for platform in [Platform::MacOs, Platform::Windows] {
        let runner = FakeRunner::system(platform).cancelling();
        assert_eq!(
            install(platform, &cert, &runner),
            TrustOutcome::Cancelled,
            "{platform:?}"
        );
        assert!(!runner.is_installed(FIXTURE_A_SHA1));
        assert_eq!(status(platform, &cert, &runner), TrustState::NotInstalled);
    }
}

#[test]
fn a_refused_install_carries_the_reason() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    let runner = FakeRunner::system(Platform::MacOs).refusing("denied by policy");
    assert_eq!(
        install(Platform::MacOs, &cert, &runner),
        TrustOutcome::Failed(TrustFailure::Refused("denied by policy".into()))
    );
}

#[test]
fn a_missing_tool_is_reported() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    for platform in [Platform::MacOs, Platform::Windows] {
        let runner = FakeRunner::system(platform).missing_tool();
        assert_eq!(
            install(platform, &cert, &runner),
            TrustOutcome::Failed(TrustFailure::ToolMissing),
            "{platform:?}"
        );
    }
}

#[test]
fn a_timed_out_install_is_a_failure_with_a_reason() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    let runner = FakeRunner::system(Platform::MacOs).timing_out();
    assert_eq!(
        install(Platform::MacOs, &cert, &runner),
        TrustOutcome::Failed(TrustFailure::Refused(
            "timed out waiting for the system".into()
        ))
    );
    assert_eq!(
        status(Platform::MacOs, &cert, &runner),
        TrustState::NotInstalled
    );
}

#[test]
fn exit_zero_without_effect_is_a_failure() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    for platform in [Platform::MacOs, Platform::Windows] {
        let runner = FakeRunner::system(platform).ignoring_changes();
        let outcome = install(platform, &cert, &runner);
        assert!(
            matches!(outcome, TrustOutcome::Failed(TrustFailure::Refused(_))),
            "{platform:?}: {outcome:?}"
        );
    }
}

#[test]
fn a_failing_tool_but_a_trusted_result_is_done() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    let runner = FakeRunner::system(Platform::MacOs).failing_after_changing();
    assert_eq!(install(Platform::MacOs, &cert, &runner), TrustOutcome::Done);
    assert!(runner.is_installed(FIXTURE_A_SHA1));
}

#[test]
fn the_reason_is_trimmed_to_500_characters() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    let runner = FakeRunner::system(Platform::MacOs).refusing(&"x".repeat(2000));
    match install(Platform::MacOs, &cert, &runner) {
        TrustOutcome::Failed(TrustFailure::Refused(reason)) => {
            assert!(
                reason.chars().count() <= 500,
                "{} characters",
                reason.chars().count()
            );
            assert!(reason.starts_with("xxx"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn other_platforms_do_not_install() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    let runner = FakeRunner::system(Platform::MacOs);
    assert_eq!(
        install(Platform::Other, &cert, &runner),
        TrustOutcome::Failed(TrustFailure::Unsupported)
    );
    assert!(runner.calls().is_empty());
}

// ---- remove ----

fn is_delete(cmd: &Cmd) -> bool {
    cmd.args
        .iter()
        .any(|a| a == "delete-certificate" || a == "-delstore")
}

#[test]
fn the_remove_plans_are_the_ones_of_the_contract() {
    assert_eq!(
        remove_plan(Platform::MacOs, FIXTURE_A_SHA1),
        vec![cmd(
            "security",
            &[
                "delete-certificate",
                "-Z",
                "79913EA7D15D9B083633520BE99ACD1B51BD44C8",
                "-t"
            ]
        )],
        "macOS takes the fingerprint in capitals"
    );
    assert_eq!(
        remove_plan(Platform::Windows, FIXTURE_A_SHA1),
        vec![cmd(
            "certutil",
            &["-user", "-delstore", "Root", FIXTURE_A_SHA1]
        )]
    );
    assert!(remove_plan(Platform::Other, FIXTURE_A_SHA1).is_empty());
}

#[test]
fn a_removal_never_has_d_sudo_or_the_key() {
    for platform in [Platform::MacOs, Platform::Windows, Platform::Other] {
        for cmd in remove_plan(platform, FIXTURE_A_SHA1) {
            assert!(cmd.args.iter().all(|a| a != "-d" && a != "sudo"), "{cmd:?}");
            assert!(cmd.args.iter().all(|a| !a.contains("ca-key")), "{cmd:?}");
        }
    }
}

#[test]
fn remove_succeeds_and_the_state_is_checked_after() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    let mac = FakeRunner::system(Platform::MacOs).installed(FIXTURE_A_SHA1);
    assert_eq!(remove(Platform::MacOs, &cert, &mac), TrustOutcome::Done);
    assert!(!mac.is_installed(FIXTURE_A_SHA1));
    assert_eq!(
        programs(&mac),
        [
            "security verify-cert",
            "security delete-certificate",
            "security verify-cert"
        ]
    );

    let win = FakeRunner::system(Platform::Windows).installed(FIXTURE_A_SHA1);
    assert_eq!(remove(Platform::Windows, &cert, &win), TrustOutcome::Done);
    assert!(!win.is_installed(FIXTURE_A_SHA1));
}

#[test]
fn removing_what_is_not_installed_is_done_and_runs_nothing() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    for platform in [Platform::MacOs, Platform::Windows] {
        let runner = FakeRunner::system(platform);
        assert_eq!(remove(platform, &cert, &runner), TrustOutcome::Done);
        assert!(!runner.calls().iter().any(is_delete), "{platform:?}");
    }
}

#[test]
fn a_cancelled_removal_is_not_an_error() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    for platform in [Platform::MacOs, Platform::Windows] {
        let runner = FakeRunner::system(platform)
            .installed(FIXTURE_A_SHA1)
            .cancelling();
        assert_eq!(remove(platform, &cert, &runner), TrustOutcome::Cancelled);
        assert!(
            runner.is_installed(FIXTURE_A_SHA1),
            "{platform:?}: nothing changed"
        );
    }
}

#[test]
fn a_refused_removal_carries_the_reason() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    let runner = FakeRunner::system(Platform::Windows)
        .installed(FIXTURE_A_SHA1)
        .refusing("access denied");
    assert_eq!(
        remove(Platform::Windows, &cert, &runner),
        TrustOutcome::Failed(TrustFailure::Refused("access denied".into()))
    );
}

#[test]
fn a_missing_tool_on_removal() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    let runner = FakeRunner::system(Platform::MacOs)
        .installed(FIXTURE_A_SHA1)
        .missing_tool();
    assert_eq!(
        remove(Platform::MacOs, &cert, &runner),
        TrustOutcome::Failed(TrustFailure::ToolMissing)
    );
}

#[test]
fn exit_zero_without_effect_on_removal_is_still_trusted() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    for platform in [Platform::MacOs, Platform::Windows] {
        let runner = FakeRunner::system(platform)
            .installed(FIXTURE_A_SHA1)
            .ignoring_changes();
        assert_eq!(
            remove(platform, &cert, &runner),
            TrustOutcome::Failed(TrustFailure::StillTrusted),
            "{platform:?}"
        );
    }
}

#[test]
fn a_certificate_trusted_machine_wide_stays_trusted() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    let runner = FakeRunner::system(Platform::Windows)
        .installed(FIXTURE_A_SHA1)
        .machine_wide();
    assert_eq!(
        remove(Platform::Windows, &cert, &runner),
        TrustOutcome::Failed(TrustFailure::StillTrusted)
    );
    assert!(
        !runner.is_installed(FIXTURE_A_SHA1),
        "the user's copy is gone"
    );
}

#[test]
fn install_then_remove_leaves_the_system_as_before() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    for platform in [Platform::MacOs, Platform::Windows] {
        let runner = FakeRunner::system(platform);
        assert_eq!(status(platform, &cert, &runner), TrustState::NotInstalled);
        assert_eq!(install(platform, &cert, &runner), TrustOutcome::Done);
        assert_eq!(status(platform, &cert, &runner), TrustState::Installed);
        assert_eq!(remove(platform, &cert, &runner), TrustOutcome::Done);
        assert_eq!(status(platform, &cert, &runner), TrustState::NotInstalled);
        assert!(
            runner.installed_hashes().is_empty(),
            "{platform:?}: nothing left"
        );

        // Installing again and again adds it once: the others see it installed.
        for _ in 0..5 {
            assert_eq!(install(platform, &cert, &runner), TrustOutcome::Done);
        }
        assert!(runner.is_installed(FIXTURE_A_SHA1));
        assert_eq!(runner.installed_hashes().len(), 1);
        let adds = runner.calls().iter().filter(|c| is_add(c)).count();
        assert_eq!(
            adds, 2,
            "{platform:?}: one add before the removal, one after"
        );
    }
}

#[test]
fn other_platforms_do_not_remove() {
    let (_dir, cert) = cert_with(FIXTURE_A);
    let runner = FakeRunner::system(Platform::MacOs).installed(FIXTURE_A_SHA1);
    assert_eq!(
        remove(Platform::Other, &cert, &runner),
        TrustOutcome::Failed(TrustFailure::Unsupported)
    );
    assert!(runner.calls().is_empty());
}
