//! What the «Certificado HTTPS» card remembers between frames and what it says
//! about installing the local CA in the system: which button is offered, what
//! opening, cancelling and confirming do, and the text of every result.
//!
//! It is plain logic and plain strings, without `egui`, so a test can draw the
//! three systems from any system (contracts/ui-behavior.md).

use proxy_core::api::Command;
use proxy_core::trust::{Platform, TrustAction, TrustFailure, TrustOutcome, TrustState};

use crate::state::Severity;

/// The button the card offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// «Instalar certificado en el sistema».
    Install,
    /// «Quitar certificado del sistema».
    Remove,
    Nothing,
}

/// The last result of an action, as the card shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustNotice {
    pub text: String,
    pub severity: Severity,
    /// How to do it by hand; empty when it went well or was cancelled.
    pub manual: Vec<&'static str>,
}

/// One line for a Linux family: how to trust the certificate by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinuxStep {
    pub family: &'static str,
    pub command: String,
}

/// The state of the trust card.
#[derive(Debug)]
pub struct TrustUi {
    /// The system the card is drawn for. It is public so a test can draw the
    /// three of them from any system.
    pub platform: Platform,
    /// `None` until the core answers the first question.
    pub state: Option<TrustState>,
    /// An action is waiting for the system (and the user).
    pub pending: Option<TrustAction>,
    /// The confirmation that is open.
    pub confirming: Option<TrustAction>,
    pub notice: Option<TrustNotice>,
}

impl TrustUi {
    pub fn new(platform: Platform) -> Self {
        Self {
            platform,
            state: None,
            pending: None,
            confirming: None,
            notice: None,
        }
    }

    /// The button to draw. Linux never has one: it is installed by hand there.
    pub fn offered(&self) -> Offer {
        if self.platform == Platform::Other || self.pending.is_some() {
            return Offer::Nothing;
        }
        match self.state {
            Some(TrustState::NotInstalled) => Offer::Install,
            Some(TrustState::Installed) => Offer::Remove,
            _ => Offer::Nothing,
        }
    }

    /// The user pressed a button: opens its confirmation. Nothing is sent.
    /// A button that is not offered, or a press while waiting, is ignored.
    pub fn request(&mut self, action: TrustAction) {
        let offered = match self.offered() {
            Offer::Install => Some(TrustAction::Install),
            Offer::Remove => Some(TrustAction::Remove),
            Offer::Nothing => None,
        };
        if offered == Some(action) {
            self.confirming = Some(action);
        }
    }

    /// The user closed the confirmation (button, Escape or a click outside).
    pub fn cancel(&mut self) {
        self.confirming = None;
    }

    /// The user accepted: the one command to send, and from now on the card
    /// waits for the system. A second call sends nothing.
    pub fn confirm(&mut self) -> Option<Command> {
        let action = self.confirming.take()?;
        self.pending = Some(action);
        Some(match action {
            TrustAction::Install => Command::InstallCaTrust,
            TrustAction::Remove => Command::RemoveCaTrust,
        })
    }

    /// What the system says about the certificate now.
    pub fn apply_state(&mut self, state: TrustState) {
        self.state = Some(state);
    }

    /// How an action ended: stops waiting, keeps the result for the card and
    /// returns what the message bar shows.
    pub fn apply_outcome(
        &mut self,
        action: TrustAction,
        outcome: TrustOutcome,
    ) -> (Severity, String) {
        self.pending = None;
        self.confirming = None;
        let (severity, text, manual) = describe(self.platform, action, outcome);
        self.notice = Some(TrustNotice {
            text: text.clone(),
            severity,
            manual,
        });
        (severity, text)
    }
}

fn verb(action: TrustAction) -> &'static str {
    match action {
        TrustAction::Install => "instalar",
        TrustAction::Remove => "quitar",
    }
}

fn tool(platform: Platform) -> &'static str {
    match platform {
        Platform::MacOs => "security",
        Platform::Windows => "certutil",
        Platform::Other => "la herramienta del sistema",
    }
}

fn describe(
    platform: Platform,
    action: TrustAction,
    outcome: TrustOutcome,
) -> (Severity, String, Vec<&'static str>) {
    let verb = verb(action);
    match outcome {
        TrustOutcome::Done => {
            let text = match action {
                TrustAction::Install => "Certificado instalado: tu usuario ya confía en el proxy.",
                TrustAction::Remove => "Certificado quitado del sistema.",
            };
            (Severity::Info, text.into(), Vec::new())
        }
        TrustOutcome::Cancelled => (
            Severity::Info,
            "Cancelado: no se cambió nada.".into(),
            Vec::new(),
        ),
        TrustOutcome::Failed(TrustFailure::ToolMissing) => (
            Severity::Error,
            format!(
                "No se pudo {verb} el certificado: no se encontró {} en este sistema.",
                tool(platform)
            ),
            manual_steps(platform, action),
        ),
        TrustOutcome::Failed(TrustFailure::Refused(reason)) => (
            Severity::Error,
            format!("El sistema no permitió {verb} el certificado: {reason}"),
            manual_steps(platform, action),
        ),
        TrustOutcome::Failed(TrustFailure::StillTrusted) => (
            Severity::Error,
            "El certificado sigue siendo de confianza: está instalado por otro medio (por \
             ejemplo, para todo el equipo). Quítalo a mano."
                .into(),
            manual_steps(platform, TrustAction::Remove),
        ),
        TrustOutcome::Failed(TrustFailure::Busy) => (
            Severity::Warning,
            "Ya hay una operación en curso.".into(),
            Vec::new(),
        ),
        TrustOutcome::Failed(TrustFailure::Unsupported) => (
            Severity::Error,
            format!("Este sistema no permite {verb} el certificado desde la aplicación."),
            Vec::new(),
        ),
    }
}

/// Title of the confirmation of `action`.
pub fn confirm_title(action: TrustAction) -> &'static str {
    match action {
        TrustAction::Install => "Instalar el certificado en el sistema",
        TrustAction::Remove => "Quitar el certificado del sistema",
    }
}

/// What the confirmation of `action` says, one paragraph per item. It never
/// names a file: only what is trusted, by whom, and how to undo it.
pub fn confirm_paragraphs(action: TrustAction) -> Vec<&'static str> {
    match action {
        TrustAction::Install => vec![
            "Se va a añadir el certificado «HTTP cache proxy local CA» a las autoridades de \
             confianza de tu usuario.",
            "Desde ese momento, las aplicaciones de tu usuario que usan el almacén del sistema \
             (navegadores y apps de escritorio) confiarán en cualquier certificado firmado por \
             esta autoridad local. Las de otros usuarios de este equipo no se ven afectadas.",
            "La clave privada de esta autoridad vive solo en esta máquina y nunca sale de ella. \
             Quien pudiera leerla podría hacerse pasar por cualquier sitio web ante tus \
             aplicaciones: no la compartas.",
            "El sistema puede pedirte tu contraseña, tu huella o una confirmación. La aplicación \
             no la ve.",
            "Para deshacerlo, vuelve a esta pantalla y pulsa «Quitar certificado del sistema».",
        ],
        TrustAction::Remove => vec![
            "Se va a quitar el certificado de las autoridades de confianza de tu usuario. Tus \
             aplicaciones volverán a rechazar el HTTPS del proxy hasta que lo instales otra vez \
             o uses los fragmentos de más abajo. No se borra la autoridad del proxy ni sus \
             archivos.",
        ],
    }
}

/// How to do it by hand in `platform`; empty where the card has its own block
/// (Linux).
pub fn manual_steps(platform: Platform, action: TrustAction) -> Vec<&'static str> {
    match (platform, action) {
        (Platform::MacOs, TrustAction::Install) => vec![
            "Pulsa «Exportar certificado». Abre «Acceso a Llaveros», importa el archivo, ábrelo, \
             despliega «Confiar» y elige «Confiar siempre».",
        ],
        (Platform::MacOs, TrustAction::Remove) => {
            vec!["En «Acceso a Llaveros», busca «HTTP cache proxy local CA» y suprímelo."]
        }
        (Platform::Windows, TrustAction::Install) => vec![
            "Pulsa «Exportar certificado». Abre certmgr.msc → «Entidades de certificación raíz \
             de confianza» → «Importar».",
        ],
        (Platform::Windows, TrustAction::Remove) => vec![
            "En certmgr.msc → «Entidades de certificación raíz de confianza» → «Certificados», \
             borra «HTTP cache proxy local CA».",
        ],
        (Platform::Other, _) => Vec::new(),
    }
}

/// The three lines for Linux, with the certificate path already quoted for a
/// shell. The app does not run them: they need administrator rights.
pub fn linux_steps(quoted_path: &str) -> Vec<LinuxStep> {
    vec![
        LinuxStep {
            family: "Debian y Ubuntu",
            command: format!(
                "sudo cp {quoted_path} /usr/local/share/ca-certificates/http-proxy-ca.crt \
                 && sudo update-ca-certificates"
            ),
        },
        LinuxStep {
            family: "Fedora y RHEL",
            command: format!(
                "sudo cp {quoted_path} /etc/pki/ca-trust/source/anchors/http-proxy-ca.pem \
                 && sudo update-ca-trust"
            ),
        },
        LinuxStep {
            family: "Arch",
            command: format!("sudo trust anchor {quoted_path}"),
        },
    ]
}
