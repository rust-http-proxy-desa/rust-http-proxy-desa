//! Configuration of the proxy.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use crate::mode::Mode;
use crate::trust::{Platform, Runner};

/// Default listening port.
pub const DEFAULT_PORT: u16 = 8080;
/// Default maximum size of a body that will be stored (50 MiB).
pub const DEFAULT_MAX_BODY_BYTES: usize = 50 * 1024 * 1024;

/// Configuration of the proxy.
///
/// There is deliberately no field for the listening address: the proxy always
/// listens on `127.0.0.1` (constitution, principle I).
#[derive(Debug, Clone)]
pub struct ProxyConfig {
    /// TCP port to listen on; `0` picks a free port.
    pub port: u16,
    /// Directory holding the cache sets and the active-set state.
    pub data_dir: PathBuf,
    /// The data directory used when the user has not chosen one.
    pub default_data_dir: PathBuf,
    /// The chosen data directory that could not be used at startup, so that
    /// `data_dir` is the default one instead.
    pub unavailable_data_dir: Option<PathBuf>,
    /// Directory holding the local CA (kept apart from the cached responses).
    pub config_dir: PathBuf,
    /// Largest response body that will be stored.
    pub max_body_bytes: usize,
    /// Mode in effect when the proxy starts.
    pub initial_mode: Mode,
    /// Set to activate at startup; `None` keeps the previously active one.
    pub initial_set: Option<String>,
    /// Extra root certificates (PEM) trusted when talking to real servers,
    /// for private networks and tests. Empty by default.
    pub extra_upstream_roots: Vec<Vec<u8>>,
    /// None: the real system tools and the real platform; only tests set them.
    pub trust_runner: Option<Arc<dyn Runner>>,
    /// None: the platform this runs on; only tests set it (on a Linux machine
    /// `Platform::current()` is `Other`, which would hide the macOS and Windows
    /// logic from the tests that use a fake runner).
    pub trust_platform: Option<Platform>,
    /// Keep running when the proxy port cannot be opened, so the simulated
    /// server still works; `StartProxy` tries again.
    pub run_without_proxy: bool,
}

impl ProxyConfig {
    /// Builds a configuration with the default port, limits and mode.
    pub fn new(data_dir: impl Into<PathBuf>, config_dir: impl Into<PathBuf>) -> Self {
        let data_dir = data_dir.into();
        Self {
            port: DEFAULT_PORT,
            default_data_dir: data_dir.clone(),
            unavailable_data_dir: None,
            data_dir,
            config_dir: config_dir.into(),
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            initial_mode: Mode::Passthrough,
            initial_set: None,
            extra_upstream_roots: Vec::new(),
            trust_runner: None,
            trust_platform: None,
            run_without_proxy: false,
        }
    }
}

/// Home directory of the user, looked up with `get` (an environment lookup):
/// `HOME` on macOS and Linux, `USERPROFILE` on Windows. Falls back to `.`.
pub fn home_dir_with(get: impl Fn(&str) -> Option<OsString>) -> PathBuf {
    ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(get)
        .find(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

/// Home directory of the user, read from the real environment.
pub fn home_dir() -> PathBuf {
    home_dir_with(|name| std::env::var_os(name))
}

/// Default directory for the cache sets: `<home>/.http-proxy/data`.
pub fn default_data_dir() -> PathBuf {
    home_dir().join(".http-proxy").join("data")
}

/// Default directory for the local CA: `<home>/.http-proxy/config`.
pub fn default_config_dir() -> PathBuf {
    home_dir().join(".http-proxy").join("config")
}
