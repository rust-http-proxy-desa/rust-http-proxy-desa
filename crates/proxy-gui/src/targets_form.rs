//! Logic of the target form: turns what the user typed into the command that
//! saves it. It knows nothing about the window, so it can be tested without
//! a display (like [`crate::editor`]).

use proxy_core::api::Command;
use proxy_core::targets::{Target, ROOT_PREFIX};

/// Fields of the form to add or edit a target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetForm {
    pub prefix: String,
    pub address: String,
    /// `true` verifies the certificate of the server; the checkbox in the
    /// window shows the opposite ("No verificar el certificado").
    pub verify_tls: bool,
    /// Prefix of the target being edited; `None` when adding a new one.
    pub editing: Option<String>,
}

impl Default for TargetForm {
    fn default() -> Self {
        Self {
            prefix: ROOT_PREFIX.to_string(),
            address: String::new(),
            verify_tls: true,
            editing: None,
        }
    }
}

impl TargetForm {
    /// Fills the form with `target` and switches to editing it.
    pub fn load(&mut self, target: &Target) {
        self.prefix = target.prefix.clone();
        self.address = target.address.clone();
        self.verify_tls = target.verify_tls;
        self.editing = Some(target.prefix.clone());
    }

    /// Goes back to an empty form that adds a new target.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Whether the certificate option means anything: only `https` addresses
    /// have a certificate to verify.
    pub fn verify_applies(&self) -> bool {
        self.address
            .trim()
            .get(..8)
            .is_some_and(|start| start.eq_ignore_ascii_case("https://"))
    }

    /// The command that saves what the form holds. The core validates it and
    /// answers with the new list or with the reason it was refused.
    pub fn to_command(&self) -> Command {
        let prefix = self.prefix.trim();
        Command::SaveTarget {
            original_prefix: self.editing.clone(),
            target: Target {
                prefix: if prefix.is_empty() {
                    ROOT_PREFIX.to_string()
                } else {
                    prefix.to_string()
                },
                address: self.address.trim().to_string(),
                verify_tls: self.verify_tls || !self.verify_applies(),
            },
        }
    }
}
