//! Simulated network problems per target: latency and faults (spec 007).
//!
//! Everything lives in memory: nothing here is ever written to disk, so a
//! simulation cannot outlive the session.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

/// Longest latency that can be asked for.
pub const MAX_LATENCY_MS: u32 = 60_000;
/// Shortest wait of a simulated timeout.
pub const MIN_TIMEOUT_SECS: u16 = 1;
/// Longest wait of a simulated timeout.
pub const MAX_TIMEOUT_SECS: u16 = 300;

/// What goes wrong with the requests of a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Answer with a `500` of the proxy.
    ServerError,
    /// Say nothing for `wait_secs` and then drop the connection.
    Timeout { wait_secs: u16 },
    /// Drop the connection at once.
    NoNetwork,
}

/// What is simulated for one target.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Simulation {
    /// Added before answering; `0` means none.
    pub latency_ms: u32,
    pub fault: Option<Fault>,
}

impl Simulation {
    /// Whether it changes anything.
    pub fn is_active(&self) -> bool {
        self.latency_ms > 0 || self.fault.is_some()
    }

    /// Checks the limits of the values.
    pub fn validate(&self) -> Result<(), SimulationError> {
        if self.latency_ms > MAX_LATENCY_MS {
            return Err(SimulationError::LatencyTooLong);
        }
        match self.fault {
            Some(Fault::Timeout { wait_secs })
                if !(MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS).contains(&wait_secs) =>
            {
                Err(SimulationError::TimeoutOutOfRange)
            }
            _ => Ok(()),
        }
    }
}

/// One target of one set.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TargetRef {
    pub set: String,
    pub prefix: String,
}

impl TargetRef {
    pub fn new(set: impl Into<String>, prefix: impl Into<String>) -> Self {
        Self {
            set: set.into(),
            prefix: prefix.into(),
        }
    }
}

/// Why a simulation was refused. Nothing changes.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SimulationError {
    #[error("the latency must be between 0 and 60000 ms")]
    LatencyTooLong,
    #[error("the timeout must be between 1 and 300 seconds")]
    TimeoutOutOfRange,
    #[error("there is no target with the prefix `{0}`")]
    TargetNotFound(String),
}

/// What was applied to one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Simulated {
    pub simulation: Simulation,
    /// The app gave up before the proxy finished.
    pub cancelled: bool,
}

/// The simulations in force, by target.
#[derive(Debug, Default)]
pub struct Simulations {
    map: Mutex<BTreeMap<TargetRef, Simulation>>,
}

impl Simulations {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<TargetRef, Simulation>> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The simulation of `target`, if it has one.
    pub fn get(&self, target: &TargetRef) -> Option<Simulation> {
        self.lock().get(target).copied()
    }

    /// Sets the simulation of `target`; an inactive one removes it.
    pub fn set(&self, target: TargetRef, simulation: Simulation) {
        let mut map = self.lock();
        if simulation.is_active() {
            map.insert(target, simulation);
        } else {
            map.remove(&target);
        }
    }

    /// Turns every simulation off, in every set.
    pub fn clear(&self) {
        self.lock().clear();
    }

    /// The target changed its prefix.
    pub fn move_target(&self, from: &TargetRef, to: TargetRef) {
        let mut map = self.lock();
        if let Some(simulation) = map.remove(from) {
            map.insert(to, simulation);
        }
    }

    /// The target is gone.
    pub fn remove_target(&self, target: &TargetRef) {
        self.lock().remove(target);
    }

    /// The set changed its name.
    pub fn rename_set(&self, from: &str, to: &str) {
        let mut map = self.lock();
        let moved: Vec<TargetRef> = map.keys().filter(|t| t.set == from).cloned().collect();
        for target in moved {
            if let Some(simulation) = map.remove(&target) {
                map.insert(TargetRef::new(to, target.prefix), simulation);
            }
        }
    }

    /// The set is gone.
    pub fn remove_set(&self, set: &str) {
        self.lock().retain(|target, _| target.set != set);
    }

    /// `(prefix, simulation)` of `set`, sorted by prefix.
    pub fn list(&self, set: &str) -> Vec<(String, Simulation)> {
        self.lock()
            .iter()
            .filter(|(target, _)| target.set == set)
            .map(|(target, simulation)| (target.prefix.clone(), *simulation))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latency(latency_ms: u32) -> Simulation {
        Simulation {
            latency_ms,
            fault: None,
        }
    }

    fn timeout(wait_secs: u16) -> Simulation {
        Simulation {
            latency_ms: 0,
            fault: Some(Fault::Timeout { wait_secs }),
        }
    }

    #[test]
    fn the_limits_are_checked() {
        assert_eq!(latency(60_000).validate(), Ok(()));
        assert_eq!(
            latency(60_001).validate(),
            Err(SimulationError::LatencyTooLong)
        );
        assert_eq!(timeout(1).validate(), Ok(()));
        assert_eq!(timeout(300).validate(), Ok(()));
        for wait in [0, 301] {
            assert_eq!(
                timeout(wait).validate(),
                Err(SimulationError::TimeoutOutOfRange)
            );
        }
    }

    #[test]
    fn an_inactive_simulation_is_not_kept() {
        let all = Simulations::default();
        let target = TargetRef::new("s", "/");
        all.set(target.clone(), latency(5));
        assert_eq!(all.get(&target), Some(latency(5)));
        all.set(target.clone(), Simulation::default());
        assert_eq!(all.get(&target), None);
    }

    #[test]
    fn it_follows_targets_and_sets() {
        let all = Simulations::default();
        all.set(TargetRef::new("a", "/x"), latency(1));
        all.set(TargetRef::new("a", "/b"), latency(2));
        all.set(TargetRef::new("c", "/"), latency(3));
        all.move_target(&TargetRef::new("a", "/x"), TargetRef::new("a", "/y"));
        all.rename_set("a", "z");
        assert_eq!(
            all.list("z"),
            vec![
                ("/b".to_string(), latency(2)),
                ("/y".to_string(), latency(1))
            ]
        );
        assert!(all.list("a").is_empty());
        all.remove_target(&TargetRef::new("z", "/b"));
        all.remove_set("z");
        assert!(all.list("z").is_empty());
        assert_eq!(all.list("c").len(), 1);
        all.clear();
        assert!(all.list("c").is_empty());
    }
}
