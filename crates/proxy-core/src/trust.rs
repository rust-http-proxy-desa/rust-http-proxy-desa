//! Whether the operating system trusts the local CA, and how to add that trust
//! for the **current user only** (never for the whole machine: no `sudo`, no
//! administrator rights).
//!
//! The logic is split so it can be tested without touching a real system:
//! the commands to run are described by pure *plans* ([`status_plan`],
//! [`install_plan`]), a [`Runner`] executes them ([`SystemRunner`] for real,
//! a fake one in tests) and the functions [`status`] and [`install`] turn what
//! came back into a [`TrustState`] or a [`TrustOutcome`].
//!
//! Nothing here ever names the private key: the only file the commands receive
//! is the public certificate (principle II).

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use sha1::Digest as _;

use crate::error::{CoreError, Result};

/// The longest text kept from what a program printed.
const MAX_OUTPUT_CHARS: usize = 500;

/// How much of a program's output is read at most; the rest is discarded.
const MAX_CAPTURED_BYTES: usize = 8 * 1024;

/// How long one command may take, including the time the user needs to
/// authorize it in a system dialog.
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// `ERROR_CANCELLED` (0x800704C7) as `certutil` exits with it.
const WINDOWS_CANCELLED: i32 = -2_147_023_673;

/// Why a command that ran too long ended in a failure.
const TIMED_OUT: &str = "timed out waiting for the system";

/// The operating system the certificate would be installed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOs,
    Windows,
    /// Any other system (Linux): the installation is manual there.
    Other,
}

impl Platform {
    /// The system this program runs on.
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Platform::MacOs
        } else if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Other
        }
    }
}

/// What the system says about the current certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustState {
    Installed,
    NotInstalled,
    /// The question could not be answered (tool missing, certificate unreadable…).
    Unknown(String),
    /// This system has no supported way to install the certificate.
    Unsupported,
}

/// What the user can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustAction {
    Install,
    Remove,
}

/// How an installation or a removal ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustOutcome {
    Done,
    /// The user dismissed the system dialog: not an error.
    Cancelled,
    Failed(TrustFailure),
}

/// Why an installation or a removal did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustFailure {
    /// The system program could not be launched.
    ToolMissing,
    /// The system refused, with the reason it gave.
    Refused(String),
    /// A removal ran but the certificate is still trusted.
    StillTrusted,
    /// Another operation is still running.
    Busy,
    /// This system is not supported.
    Unsupported,
}

/// A program and its arguments. It is never run through a shell, so a path
/// with spaces or quotes needs no quoting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cmd {
    pub program: &'static str,
    pub args: Vec<String>,
}

/// What a command did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunResult {
    /// `None` when the program could not be launched (or was stopped).
    pub exit_code: Option<i32>,
    /// What it printed (stdout and stderr), trimmed to 500 characters.
    pub output: String,
    /// The command was stopped for taking too long.
    pub timed_out: bool,
}

/// Runs commands. The real one launches programs; tests inject a fake.
pub trait Runner: Send + Sync + std::fmt::Debug {
    fn run(&self, cmd: &Cmd) -> RunResult;
}

/// Launches the real system tools, waiting at most `timeout` for each.
#[derive(Debug, Clone)]
pub struct SystemRunner {
    timeout: Duration,
}

impl Default for SystemRunner {
    /// Five minutes per command.
    fn default() -> Self {
        Self::with_timeout(DEFAULT_TIMEOUT)
    }
}

impl SystemRunner {
    pub fn with_timeout(timeout: Duration) -> Self {
        Self { timeout }
    }
}

impl Runner for SystemRunner {
    fn run(&self, cmd: &Cmd) -> RunResult {
        let mut command = Command::new(cmd.program);
        command
            .args(&cmd.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            // No console window flashing in front of a GUI (CREATE_NO_WINDOW).
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(e) => return not_run(e.to_string()),
        };
        let stdout = capture(child.stdout.take());
        let stderr = capture(child.stderr.take());

        let deadline = Instant::now() + self.timeout;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return RunResult {
                        exit_code: status.code(),
                        output: tidy(&[collect(&stdout), collect(&stderr)]),
                        timed_out: false,
                    };
                }
                Ok(None) if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return RunResult {
                        exit_code: None,
                        output: format!("timed out after {} s", self.timeout.as_secs()),
                        timed_out: true,
                    };
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(e) => {
                    let _ = child.kill();
                    return not_run(e.to_string());
                }
            }
        }
    }
}

fn not_run(reason: String) -> RunResult {
    RunResult {
        exit_code: None,
        output: tidy(&[reason]),
        timed_out: false,
    }
}

/// Reads a pipe in the background, keeping the beginning of what it carries.
fn capture(pipe: Option<impl Read + Send + 'static>) -> mpsc::Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        if let Some(mut pipe) = pipe {
            let mut chunk = [0u8; 1024];
            while let Ok(read) = pipe.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                let room = MAX_CAPTURED_BYTES.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..read.min(room)]);
            }
        }
        let _ = sender.send(String::from_utf8_lossy(&kept).into_owned());
    });
    receiver
}

/// What a captured pipe held, once the program is gone. A grandchild that
/// keeps the pipe open must not make this wait for long.
fn collect(receiver: &mpsc::Receiver<String>) -> String {
    receiver
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default()
}

/// The non-empty parts joined by a line break, without surrounding blanks and
/// cut to 500 characters.
fn tidy(parts: &[String]) -> String {
    let joined = parts
        .iter()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    let cut: String = joined.chars().take(MAX_OUTPUT_CHARS).collect();
    cut.trim_end().to_string()
}

/// SHA-1 (lowercase hex, 40 characters) of the DER bytes of the first
/// certificate in `pem`. It is how both systems identify a certificate.
pub fn sha1_of_pem(pem: &str) -> Result<String> {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let not_pem = || CoreError::Tls("not a PEM certificate".into());

    let start = pem.find(BEGIN).ok_or_else(not_pem)? + BEGIN.len();
    let end = start + pem[start..].find(END).ok_or_else(not_pem)?;
    let body: String = pem[start..end]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body)
        .map_err(|_| not_pem())?;
    if der.is_empty() {
        return Err(not_pem());
    }
    Ok(hex::encode(sha1::Sha1::digest(&der)))
}

/// The commands that ask whether the certificate is trusted, in the order they
/// are tried. Nothing is run.
pub fn status_plan(platform: Platform, cert: &Path, sha1: &str) -> Vec<Cmd> {
    match platform {
        Platform::MacOs => vec![cmd(
            "security",
            ["verify-cert".into(), "-c".into(), path_arg(cert)],
        )],
        Platform::Windows => vec![
            cmd(
                "certutil",
                ["-user".into(), "-store".into(), "Root".into(), sha1.into()],
            ),
            cmd("certutil", ["-store".into(), "Root".into(), sha1.into()]),
        ],
        Platform::Other => Vec::new(),
    }
}

/// The commands that trust the certificate for the current user. Nothing is run.
pub fn install_plan(platform: Platform, cert: &Path) -> Vec<Cmd> {
    match platform {
        Platform::MacOs => vec![cmd(
            "security",
            [
                "add-trusted-cert".into(),
                "-r".into(),
                "trustRoot".into(),
                path_arg(cert),
            ],
        )],
        Platform::Windows => vec![cmd(
            "certutil",
            [
                "-user".into(),
                "-addstore".into(),
                "Root".into(),
                path_arg(cert),
            ],
        )],
        Platform::Other => Vec::new(),
    }
}

/// The commands that take the certificate out of the current user's trust,
/// identified by `sha1` (all certificates of this app share one name, so the
/// name would be ambiguous). Nothing is run.
pub fn remove_plan(platform: Platform, sha1: &str) -> Vec<Cmd> {
    match platform {
        // `security` prints fingerprints in capitals; `-t` also drops the trust
        // settings, which leaves the keychain as it was before installing.
        Platform::MacOs => vec![cmd(
            "security",
            [
                "delete-certificate".into(),
                "-Z".into(),
                sha1.to_uppercase(),
                "-t".into(),
            ],
        )],
        Platform::Windows => vec![cmd(
            "certutil",
            [
                "-user".into(),
                "-delstore".into(),
                "Root".into(),
                sha1.into(),
            ],
        )],
        Platform::Other => Vec::new(),
    }
}

fn cmd<const N: usize>(program: &'static str, args: [String; N]) -> Cmd {
    Cmd {
        program,
        args: args.into(),
    }
}

fn path_arg(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Whether the system trusts the certificate at `cert`. It only asks.
pub fn status(platform: Platform, cert: &Path, runner: &dyn Runner) -> TrustState {
    if platform == Platform::Other {
        return TrustState::Unsupported;
    }
    let sha1 = match fingerprint_of(cert) {
        Ok(sha1) => sha1,
        Err(reason) => {
            return TrustState::Unknown(format!("cannot read the certificate: {reason}"))
        }
    };
    for cmd in status_plan(platform, cert, &sha1) {
        let result = runner.run(&cmd);
        if result.timed_out {
            return TrustState::Unknown(format!("timed out waiting for {}", cmd.program));
        }
        match result.exit_code {
            None => return TrustState::Unknown(format!("could not run {}", cmd.program)),
            Some(0) => return TrustState::Installed,
            Some(_) => {}
        }
    }
    TrustState::NotInstalled
}

/// Trusts the certificate at `cert` for the current user. If it is already
/// trusted nothing is run (and the answer is `Done`); after running, the state
/// is asked again, so `Done` means the system really trusts it.
pub fn install(platform: Platform, cert: &Path, runner: &dyn Runner) -> TrustOutcome {
    if platform == Platform::Other {
        return TrustOutcome::Failed(TrustFailure::Unsupported);
    }
    if status(platform, cert, runner) == TrustState::Installed {
        return TrustOutcome::Done;
    }
    run_plan(
        platform,
        TrustAction::Install,
        cert,
        &install_plan(platform, cert),
        runner,
    )
}

/// Takes the trust in the certificate at `cert` away from the current user.
/// If it is not trusted nothing is run (and the answer is `Done`); after
/// running, the state is asked again, so `Done` means the system no longer
/// trusts it, and a certificate that is still trusted (for example, installed
/// for the whole machine by an administrator) is reported as such.
pub fn remove(platform: Platform, cert: &Path, runner: &dyn Runner) -> TrustOutcome {
    if platform == Platform::Other {
        return TrustOutcome::Failed(TrustFailure::Unsupported);
    }
    let sha1 = match fingerprint_of(cert) {
        Ok(sha1) => sha1,
        Err(reason) => {
            return TrustOutcome::Failed(TrustFailure::Refused(format!(
                "cannot read the certificate: {reason}"
            )))
        }
    };
    if status(platform, cert, runner) == TrustState::NotInstalled {
        return TrustOutcome::Done;
    }
    run_plan(
        platform,
        TrustAction::Remove,
        cert,
        &remove_plan(platform, &sha1),
        runner,
    )
}

fn fingerprint_of(cert: &Path) -> std::result::Result<String, String> {
    let pem = std::fs::read_to_string(cert).map_err(|e| e.to_string())?;
    sha1_of_pem(&pem).map_err(|e| e.to_string())
}

/// Runs the commands of a plan, stopping at the first that does not succeed,
/// and classifies the last result.
fn run_plan(
    platform: Platform,
    action: TrustAction,
    cert: &Path,
    plan: &[Cmd],
    runner: &dyn Runner,
) -> TrustOutcome {
    let mut last = None;
    for cmd in plan {
        let result = runner.run(cmd);
        let went_well = !result.timed_out && result.exit_code == Some(0);
        last = Some(result);
        if !went_well {
            break;
        }
    }
    match last {
        Some(result) => classify(platform, action, &result, || status(platform, cert, runner)),
        None => TrustOutcome::Failed(TrustFailure::Unsupported),
    }
}

/// What a command that installs or removes meant, in the order of
/// contracts/os-trust.md; the first rule that applies decides.
fn classify(
    platform: Platform,
    action: TrustAction,
    result: &RunResult,
    state_after: impl FnOnce() -> TrustState,
) -> TrustOutcome {
    if result.timed_out {
        return TrustOutcome::Failed(TrustFailure::Refused(TIMED_OUT.into()));
    }
    let Some(code) = result.exit_code else {
        return TrustOutcome::Failed(TrustFailure::ToolMissing);
    };
    if was_cancelled(platform, code, &result.output) {
        return TrustOutcome::Cancelled;
    }
    let expected = match action {
        TrustAction::Install => TrustState::Installed,
        TrustAction::Remove => TrustState::NotInstalled,
    };
    if state_after() == expected {
        return TrustOutcome::Done;
    }
    if code != 0 {
        let reason = tidy(std::slice::from_ref(&result.output));
        let reason = if reason.is_empty() {
            format!("the program exited with code {code}")
        } else {
            reason
        };
        return TrustOutcome::Failed(TrustFailure::Refused(reason));
    }
    TrustOutcome::Failed(match action {
        TrustAction::Install => TrustFailure::Refused("not trusted after installing".into()),
        TrustAction::Remove => TrustFailure::StillTrusted,
    })
}

/// Whether the user dismissed the system dialog. Windows is recognised by its
/// numeric code (the text is translated); macOS only says it in words.
fn was_cancelled(platform: Platform, code: i32, output: &str) -> bool {
    match platform {
        Platform::Windows => code == WINDOWS_CANCELLED,
        Platform::MacOs => {
            code != 0 && (output.to_lowercase().contains("cancel") || output.contains("-60006"))
        }
        Platform::Other => false,
    }
}
