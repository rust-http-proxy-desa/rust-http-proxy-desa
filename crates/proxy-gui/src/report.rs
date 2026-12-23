//! Errors that end the app, made visible.
//!
//! A windowed release build on Windows has no console, so an error printed to
//! stderr is lost and the app just seems to do nothing. Every panic is
//! appended to a log file next to the executable, and an error that ends the
//! app is also shown to the user: in a native dialog on Windows, on stderr
//! elsewhere.

use std::any::Any;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

/// File name of the error log.
pub const LOG_FILE: &str = "proxy-gui.log";

/// Title of the error dialog.
pub const DIALOG_TITLE: &str = "HTTP cache proxy";

/// A failure that ends the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fatal {
    /// The window or its graphics context could not be created.
    Window(String),
    /// The app panicked on the main thread.
    Panic(String),
}

/// Path of the error log for `config_dir`.
pub fn log_path(config_dir: &Path) -> PathBuf {
    config_dir.join(LOG_FILE)
}

/// Path of the error log: next to the executable `exe`, so it is easy to
/// find. Falls back to `config_dir` when the executable's folder is unknown.
pub fn log_path_beside(exe: Option<&Path>, config_dir: &Path) -> PathBuf {
    match exe.and_then(Path::parent) {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(LOG_FILE),
        _ => log_path(config_dir),
    }
}

/// Text of the entry written when the app starts. Together with the later
/// milestones and the `exit` entry written on a clean close, it shows how far
/// a run that left no error behind got. It also records where the app looks
/// for its files (`home`) and the graphics backend forced from outside.
pub fn start_entry(exe: Option<&Path>, home: &Path) -> String {
    let exe = exe.map_or_else(|| "unknown".to_string(), |p| p.display().to_string());
    let backend = std::env::var("WGPU_BACKEND").unwrap_or_else(|_| "not set".to_string());
    format!(
        "proxy-gui {} started, pid {}, exe {exe}, home {}, WGPU_BACKEND {backend}",
        crate::VERSION,
        std::process::id(),
        home.display()
    )
}

static LOG: OnceLock<PathBuf> = OnceLock::new();
static FIRST_FRAME: AtomicBool = AtomicBool::new(false);

/// Sets the log that [`note`] writes to. Only the first call has an effect.
pub fn set_log(path: PathBuf) {
    let _ = LOG.set(path);
}

/// Appends a milestone to the log set with [`set_log`]. Best effort: a run
/// that cannot write its log must not stop because of it.
pub fn note(kind: &str, message: &str) {
    if let Some(log) = LOG.get() {
        let _ = append(log, kind, message);
    }
}

/// Records that the window drew its first frame; only the first call writes.
pub fn first_frame() {
    if !FIRST_FRAME.swap(true, Ordering::Relaxed) {
        note("ready", "first frame drawn");
    }
}

/// Starts a thread that, if no frame was drawn after `after`, notes it. That
/// tells a run that is stuck (still alive, nothing shown) from one that died.
pub fn watch_for_stall(after: Duration) {
    let spawned = std::thread::Builder::new()
        .name("stall-watch".to_string())
        .spawn(move || {
            std::thread::sleep(after);
            if !FIRST_FRAME.load(Ordering::Relaxed) {
                note(
                    "stall",
                    &format!(
                        "no frame drawn after {} s: the app is still running but shows nothing",
                        after.as_secs()
                    ),
                );
            }
        });
    // Without the watcher the app still works; there is nowhere to report it.
    drop(spawned);
}

/// Appends one timestamped entry to the log, creating the file and its
/// directory when they do not exist yet.
pub fn append(log: &Path, kind: &str, message: &str) -> io::Result<()> {
    if let Some(dir) = log.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut file = fs::OpenOptions::new().create(true).append(true).open(log)?;
    writeln!(file, "{} [{kind}] {message}", timestamp())
}

fn timestamp() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "unknown time".to_string())
}

/// Text of a panic payload: `panic!` produces a `&str` or a `String`.
pub fn payload_text(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "unknown panic".to_string()
    }
}

/// Installs a panic hook that appends every panic, on any thread, to `log`
/// with its thread and location; the previous hook still runs afterwards.
pub fn install_panic_hook(log: PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let location = info
            .location()
            .map(|l| format!(" at {}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let message = format!(
            "thread '{}' panicked{location}: {}",
            thread.name().unwrap_or("unnamed"),
            payload_text(info.payload())
        );
        // A panic hook has nowhere left to report a failure to write the log.
        let _ = append(&log, "panic", &message);
        previous(info);
    }));
}

/// Whether there is a graphical session to open a window in. Only Linux can
/// lack one (a server or a container): macOS and Windows always have it.
/// `get` reads an environment variable, so a test can say what it is.
pub fn has_display(linux: bool, get: impl Fn(&str) -> Option<OsString>) -> bool {
    let set = |name: &str| get(name).is_some_and(|value| !value.is_empty());
    !linux || set("DISPLAY") || set("WAYLAND_DISPLAY")
}

/// What the error dialog says about `fatal`; `logged` is the outcome of
/// writing it to `log`, and `has_display` whether the system has a graphical
/// session (see [`has_display`]).
pub fn dialog_text(
    fatal: &Fatal,
    log: &Path,
    logged: Result<(), &io::Error>,
    has_display: bool,
) -> String {
    let mut text = match fatal {
        Fatal::Window(error) => format!(
            "No se pudo abrir la ventana: {error}\n\n\
             Suele pasar cuando no hay una tarjeta gráfica compatible, por ejemplo en \
             una máquina virtual sin aceleración 3D o por Escritorio remoto. Puedes \
             probar a definir la variable de entorno WGPU_BACKEND con otro backend: \
             dx12 (el de Windows por defecto), vulkan u opengl."
        ),
        Fatal::Panic(error) => {
            format!("La aplicación se cerró por un error interno: {error}")
        }
    };
    if matches!(fatal, Fatal::Window(_)) && !has_display {
        text.push_str(
            "\n\nNo hay una sesión gráfica (faltan DISPLAY y WAYLAND_DISPLAY). \
             En un servidor o un contenedor usa proxy-cli.",
        );
    }
    match logged {
        Ok(()) => text.push_str(&format!(
            "\n\nEl detalle quedó guardado en:\n{}",
            log.display()
        )),
        Err(e) => text.push_str(&format!(
            "\n\nNo se pudo guardar el detalle en {}: {e}",
            log.display()
        )),
    }
    text
}

/// Logs `fatal` and shows it to the user.
pub fn report(fatal: &Fatal, log: &Path) {
    let entry = match fatal {
        Fatal::Window(error) => format!("could not open the window: {error}"),
        Fatal::Panic(error) => format!("the app stopped after a panic: {error}"),
    };
    let logged = append(log, "fatal", &entry);
    let display = has_display(cfg!(target_os = "linux"), |name| std::env::var_os(name));
    show(&dialog_text(fatal, log, logged.as_ref().copied(), display));
}

#[cfg(windows)]
fn show(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }
    let (text, title) = (wide(text), wide(DIALOG_TITLE));
    // SAFETY: both strings are NUL-terminated UTF-16 buffers that outlive the
    // call, and a null owner window is allowed.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

#[cfg(not(windows))]
fn show(text: &str) {
    eprintln!("{text}");
}
