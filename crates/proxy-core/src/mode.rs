//! Operating modes of the proxy.

use std::fmt;
use std::str::FromStr;

/// How the proxy treats each request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Serve what is stored; otherwise forward to the network and store the response.
    Record,
    /// Serve only from the cache; never touch the network.
    ReplayOnly,
    /// Try the network first; serve from the cache if the network fails.
    CacheFallback,
    /// Forward untouched; never read or write the cache.
    Passthrough,
}

impl Mode {
    /// All modes, in display order.
    pub const ALL: [Mode; 4] = [
        Mode::Record,
        Mode::ReplayOnly,
        Mode::CacheFallback,
        Mode::Passthrough,
    ];

    /// Short identifier used by the CLI and the logs.
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Record => "record",
            Mode::ReplayOnly => "replay",
            Mode::CacheFallback => "fallback",
            Mode::Passthrough => "passthrough",
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Mode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Mode::ALL
            .into_iter()
            .find(|m| m.as_str() == s)
            .ok_or_else(|| {
                format!("unknown mode `{s}` (use record, replay, fallback or passthrough)")
            })
    }
}
