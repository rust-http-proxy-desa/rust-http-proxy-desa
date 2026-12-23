//! The real runner against harmless programs, and, on macOS and Windows, a
//! read-only question to the real system. Nothing here installs or removes a
//! certificate (research.md, D14).

use proxy_core::trust::{Cmd, Runner, SystemRunner};

#[test]
fn a_missing_program_is_reported_as_not_launched() {
    let result = SystemRunner::default().run(&Cmd {
        program: "definitely-not-a-program-xyz",
        args: vec![],
    });
    assert_eq!(result.exit_code, None);
    assert!(!result.timed_out);
    assert!(!result.output.is_empty(), "the reason is kept");
}

#[cfg(unix)]
mod unix {
    use std::time::{Duration, Instant};

    use super::*;

    fn sh(script: &str) -> Cmd {
        Cmd {
            program: "sh",
            args: vec!["-c".into(), script.into()],
        }
    }

    #[test]
    fn the_output_is_trimmed() {
        let result = SystemRunner::default().run(&sh("head -c 2000 /dev/zero | tr '\\0' 'x'"));
        assert_eq!(result.exit_code, Some(0));
        assert!(
            result.output.chars().count() <= 500,
            "{}",
            result.output.len()
        );
        assert!(result.output.starts_with("xxx"));
    }

    #[test]
    fn stdout_and_stderr_are_both_kept_without_extra_spaces() {
        let result = SystemRunner::default().run(&sh("echo '  out  '; echo err 1>&2; exit 3"));
        assert_eq!(result.exit_code, Some(3));
        assert!(result.output.contains("out"), "{}", result.output);
        assert!(result.output.contains("err"), "{}", result.output);
        assert_eq!(result.output, result.output.trim());
    }

    #[test]
    fn a_program_that_finishes_in_time_is_not_timed_out() {
        let result = SystemRunner::with_timeout(Duration::from_secs(5)).run(&sh("exit 0"));
        assert_eq!(result.exit_code, Some(0));
        assert!(!result.timed_out);
    }

    #[test]
    fn a_stuck_program_is_stopped_after_the_timeout() {
        let started = Instant::now();
        let result = SystemRunner::with_timeout(Duration::from_millis(300)).run(&sh("sleep 30"));
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "took {:?}",
            started.elapsed()
        );
        assert!(result.timed_out);
        assert_eq!(result.exit_code, None);
    }
}

#[cfg(any(target_os = "macos", windows))]
#[test]
fn a_fresh_ca_is_not_installed() {
    use proxy_core::tls::LocalCa;
    use proxy_core::trust::{status, Platform, TrustState};

    // A CA that was just made cannot be trusted by anyone. This only asks the
    // system (`security verify-cert`, `certutil -store`); it changes nothing.
    let dir = tempfile::tempdir().unwrap();
    let ca = LocalCa::load_or_create(dir.path()).unwrap();
    assert_eq!(
        status(
            Platform::current(),
            ca.cert_path(),
            &SystemRunner::default()
        ),
        TrustState::NotInstalled
    );
}
