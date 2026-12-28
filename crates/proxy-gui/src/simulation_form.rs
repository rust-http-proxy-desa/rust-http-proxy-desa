//! Logic of the simulation controls of a target (spec 007). It knows nothing
//! about the window, so it can be tested without a display.

use proxy_core::api::Command;
use proxy_core::simulation::{
    Fault, Simulated, Simulation, MAX_LATENCY_MS, MAX_TIMEOUT_SECS, MIN_TIMEOUT_SECS,
};

/// Wait proposed when a timeout is chosen.
pub const DEFAULT_TIMEOUT_SECS: u16 = 30;

/// The entries of the fault selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultChoice {
    Off,
    ServerError,
    Timeout,
    NoNetwork,
}

impl FaultChoice {
    pub const ALL: [FaultChoice; 4] = [
        FaultChoice::Off,
        FaultChoice::ServerError,
        FaultChoice::Timeout,
        FaultChoice::NoNetwork,
    ];

    pub fn of(simulation: Simulation) -> Self {
        match simulation.fault {
            None => FaultChoice::Off,
            Some(Fault::ServerError) => FaultChoice::ServerError,
            Some(Fault::Timeout { .. }) => FaultChoice::Timeout,
            Some(Fault::NoNetwork) => FaultChoice::NoNetwork,
        }
    }

    /// As the selector shows it.
    pub fn label(self) -> &'static str {
        match self {
            FaultChoice::Off => "Ninguno",
            FaultChoice::ServerError => "Error 500",
            FaultChoice::Timeout => "Timeout",
            FaultChoice::NoNetwork => "Sin red",
        }
    }
}

/// The text of the wait of a timeout, or the proposed one.
fn wait_text(simulation: Simulation) -> String {
    match simulation.fault {
        Some(Fault::Timeout { wait_secs }) => wait_secs.to_string(),
        _ => DEFAULT_TIMEOUT_SECS.to_string(),
    }
}

/// The text of a latency: none is an empty field.
fn latency_text(latency_ms: u32) -> String {
    if latency_ms == 0 {
        String::new()
    } else {
        latency_ms.to_string()
    }
}

/// What the user has typed for one target.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SimulationForm {
    pub latency: String,
    /// Seconds of a timeout.
    pub wait: String,
    /// Why what was typed was not sent.
    pub error: Option<String>,
    /// The latency field has the focus: what arrives does not replace it.
    pub editing: bool,
    /// Same, for the wait field.
    pub editing_wait: bool,
    /// The simulation the fields were last filled from.
    shown: Option<Simulation>,
}

impl SimulationForm {
    /// Takes the simulation in force. Only a change of it replaces the text,
    /// so a refused value stays in sight to be corrected.
    pub fn sync(&mut self, current: Simulation) {
        if self.shown == Some(current) {
            return;
        }
        if !self.editing {
            self.latency = latency_text(current.latency_ms);
        }
        if !self.editing_wait {
            self.wait = wait_text(current);
        }
        if !self.editing && !self.editing_wait {
            self.error = None;
            self.shown = Some(current);
        }
    }

    /// The command for the wait typed, if the timeout is on.
    pub fn apply_wait(&mut self, prefix: &str, current: Simulation) -> Option<Command> {
        let Some(Fault::Timeout { wait_secs: before }) = current.fault else {
            return None;
        };
        let range = MIN_TIMEOUT_SECS..=MAX_TIMEOUT_SECS;
        let parsed = self.wait.trim().parse().ok().filter(|s| range.contains(s));
        let Some(wait_secs) = parsed else {
            self.error = Some(format!(
                "La espera debe ser un número de segundos entre {MIN_TIMEOUT_SECS} y {MAX_TIMEOUT_SECS}"
            ));
            return None;
        };
        self.error = None;
        (wait_secs != before).then(|| Command::SetSimulation {
            prefix: prefix.to_string(),
            simulation: Simulation {
                fault: Some(Fault::Timeout { wait_secs }),
                ..current
            },
        })
    }

    /// The command for the entry chosen in the fault selector.
    pub fn apply_fault(
        &mut self,
        prefix: &str,
        current: Simulation,
        choice: FaultChoice,
    ) -> Option<Command> {
        if choice == FaultChoice::of(current) {
            return None;
        }
        let fault = match choice {
            FaultChoice::Off => None,
            FaultChoice::ServerError => Some(Fault::ServerError),
            FaultChoice::Timeout => Some(Fault::Timeout {
                wait_secs: DEFAULT_TIMEOUT_SECS,
            }),
            FaultChoice::NoNetwork => Some(Fault::NoNetwork),
        };
        Some(Command::SetSimulation {
            prefix: prefix.to_string(),
            simulation: Simulation { fault, ..current },
        })
    }

    /// The command for the latency typed, if it is valid and changes something.
    pub fn apply_latency(&mut self, prefix: &str, current: Simulation) -> Option<Command> {
        let typed = self.latency.trim();
        let parsed = if typed.is_empty() {
            Some(0)
        } else {
            typed.parse().ok().filter(|ms| *ms <= MAX_LATENCY_MS)
        };
        let Some(latency_ms) = parsed else {
            self.error = Some(format!(
                "La latencia debe ser un número de milisegundos entre 0 y {MAX_LATENCY_MS}"
            ));
            return None;
        };
        self.error = None;
        (latency_ms != current.latency_ms).then(|| Command::SetSimulation {
            prefix: prefix.to_string(),
            simulation: Simulation {
                latency_ms,
                ..current
            },
        })
    }
}

/// What a target is simulating, in a few words; `None` when nothing.
pub fn label(simulation: Simulation) -> Option<String> {
    summary(simulation).map(|words| format!("simulando: {words}"))
}

/// What was done to one request.
pub fn describe(simulated: Simulated) -> String {
    let mut applied = simulated.simulation;
    // A timeout only counts its own wait.
    if matches!(applied.fault, Some(Fault::Timeout { .. })) {
        applied.latency_ms = 0;
    }
    let mut text = format!("simulada: {}", summary(applied).unwrap_or_default());
    if simulated.cancelled {
        text.push_str(" · cancelada por la app");
    }
    text
}

fn summary(simulation: Simulation) -> Option<String> {
    let latency = (simulation.latency_ms > 0).then(|| format!("+{} ms", simulation.latency_ms));
    let fault = simulation.fault.map(|fault| match fault {
        Fault::ServerError => "error 500".to_string(),
        Fault::Timeout { wait_secs } => format!("timeout {wait_secs} s"),
        Fault::NoNetwork => "sin red".to_string(),
    });
    let parts: Vec<String> = latency.into_iter().chain(fault).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}
