//! The logic behind the certificate-trust card, without `egui`: which button
//! is offered, what opening, cancelling and confirming do, and what each result
//! says (contracts/ui-behavior.md).

use proxy_core::api::Command;
use proxy_core::trust::{Platform, TrustAction, TrustFailure, TrustOutcome, TrustState};
use proxy_gui::ca_trust::{
    confirm_paragraphs, confirm_title, linux_steps, manual_steps, Offer, TrustUi,
};
use proxy_gui::state::Severity;

fn ui_with(platform: Platform, state: TrustState) -> TrustUi {
    let mut ui = TrustUi::new(platform);
    ui.apply_state(state);
    ui
}

fn installable(platform: Platform) -> TrustUi {
    ui_with(platform, TrustState::NotInstalled)
}

// ---- which button ----

#[test]
fn the_install_button_is_offered_when_it_is_not_installed() {
    for platform in [Platform::MacOs, Platform::Windows] {
        assert_eq!(
            installable(platform).offered(),
            Offer::Install,
            "{platform:?}"
        );
    }
}

#[test]
fn no_button_without_a_known_state() {
    for platform in [Platform::MacOs, Platform::Windows] {
        assert_eq!(TrustUi::new(platform).offered(), Offer::Nothing);
        for state in [
            TrustState::Unknown("tool missing".into()),
            TrustState::Unsupported,
        ] {
            assert_eq!(ui_with(platform, state).offered(), Offer::Nothing);
        }
    }
}

#[test]
fn already_installed_does_not_offer_to_install() {
    for platform in [Platform::MacOs, Platform::Windows] {
        assert_ne!(
            ui_with(platform, TrustState::Installed).offered(),
            Offer::Install
        );
    }
}

#[test]
fn linux_never_offers_a_button() {
    for state in [
        TrustState::NotInstalled,
        TrustState::Installed,
        TrustState::Unsupported,
        TrustState::Unknown("x".into()),
    ] {
        assert_eq!(ui_with(Platform::Other, state).offered(), Offer::Nothing);
    }
}

// ---- confirming ----

#[test]
fn opening_the_confirmation_sends_nothing() {
    let mut ui = installable(Platform::MacOs);
    ui.request(TrustAction::Install);
    assert_eq!(ui.confirming, Some(TrustAction::Install));
    assert_eq!(ui.pending, None, "nothing was asked of the system yet");
    assert!(ui.notice.is_none());
}

#[test]
fn cancelling_leaves_no_command_and_no_message() {
    let mut ui = installable(Platform::MacOs);
    ui.request(TrustAction::Install);
    ui.cancel();
    assert_eq!(ui.confirming, None);
    assert!(ui.notice.is_none());
    assert_eq!(ui.pending, None);
}

#[test]
fn confirming_sends_one_command_and_waits() {
    let mut ui = installable(Platform::Windows);
    ui.request(TrustAction::Install);
    assert!(matches!(ui.confirm(), Some(Command::InstallCaTrust)));
    assert_eq!(ui.pending, Some(TrustAction::Install));
    assert_eq!(ui.confirming, None);
    assert!(
        ui.confirm().is_none(),
        "a second confirmation sends nothing"
    );
}

#[test]
fn a_request_is_ignored_while_one_is_pending() {
    let mut ui = installable(Platform::MacOs);
    ui.request(TrustAction::Install);
    ui.confirm();
    ui.request(TrustAction::Install);
    assert_eq!(ui.confirming, None);
    assert_eq!(
        ui.offered(),
        Offer::Nothing,
        "the button is gone while waiting"
    );
}

#[test]
fn a_request_for_a_button_that_is_not_offered_is_ignored() {
    let mut linux = installable(Platform::Other);
    linux.request(TrustAction::Install);
    assert_eq!(linux.confirming, None);
    assert!(linux.confirm().is_none());

    let mut installed = ui_with(Platform::MacOs, TrustState::Installed);
    installed.request(TrustAction::Install);
    assert_eq!(installed.confirming, None);
}

// ---- results ----

fn outcome(
    platform: Platform,
    action: TrustAction,
    outcome: TrustOutcome,
) -> (TrustUi, Severity, String) {
    let mut ui = installable(platform);
    ui.request(action);
    ui.confirm();
    let (severity, text) = ui.apply_outcome(action, outcome);
    (ui, severity, text)
}

#[test]
fn a_done_install_says_the_user_trusts_the_proxy() {
    let (ui, severity, text) = outcome(Platform::MacOs, TrustAction::Install, TrustOutcome::Done);
    assert_eq!(severity, Severity::Info);
    assert_eq!(
        text,
        "Certificado instalado: tu usuario ya confía en el proxy."
    );
    assert_eq!(ui.pending, None);
    assert_eq!(ui.confirming, None);
}

#[test]
fn a_cancelled_install_is_information_never_an_error() {
    for platform in [Platform::MacOs, Platform::Windows] {
        let (ui, severity, text) = outcome(platform, TrustAction::Install, TrustOutcome::Cancelled);
        assert_eq!(severity, Severity::Info);
        assert_eq!(text, "Cancelado: no se cambió nada.");
        assert!(!text.contains("No se pudo"));
        assert_eq!(ui.pending, None);
    }
}

#[test]
fn a_missing_tool_names_the_tool_of_the_system() {
    let (_, severity, text) = outcome(
        Platform::MacOs,
        TrustAction::Install,
        TrustOutcome::Failed(TrustFailure::ToolMissing),
    );
    assert_eq!(severity, Severity::Error);
    assert_eq!(
        text,
        "No se pudo instalar el certificado: no se encontró security en este sistema."
    );
    let (_, _, text) = outcome(
        Platform::Windows,
        TrustAction::Install,
        TrustOutcome::Failed(TrustFailure::ToolMissing),
    );
    assert!(text.contains("certutil"), "{text}");
}

#[test]
fn a_refusal_carries_the_reason() {
    let (_, severity, text) = outcome(
        Platform::MacOs,
        TrustAction::Install,
        TrustOutcome::Failed(TrustFailure::Refused("denied".into())),
    );
    assert_eq!(severity, Severity::Error);
    assert_eq!(
        text,
        "El sistema no permitió instalar el certificado: denied"
    );

    let (_, _, text) = outcome(
        Platform::MacOs,
        TrustAction::Install,
        TrustOutcome::Failed(TrustFailure::Refused(
            "timed out waiting for the system".into(),
        )),
    );
    assert!(text.ends_with("timed out waiting for the system"), "{text}");
}

#[test]
fn busy_is_only_a_warning() {
    let (_, severity, text) = outcome(
        Platform::MacOs,
        TrustAction::Install,
        TrustOutcome::Failed(TrustFailure::Busy),
    );
    assert_eq!(severity, Severity::Warning);
    assert_eq!(text, "Ya hay una operación en curso.");
}

#[test]
fn an_unsupported_system_says_so() {
    let (_, severity, text) = outcome(
        Platform::MacOs,
        TrustAction::Install,
        TrustOutcome::Failed(TrustFailure::Unsupported),
    );
    assert_eq!(severity, Severity::Error);
    assert_eq!(
        text,
        "Este sistema no permite instalar el certificado desde la aplicación."
    );
}

#[test]
fn a_failed_install_brings_the_manual_steps_of_the_system() {
    let (mac, _, _) = outcome(
        Platform::MacOs,
        TrustAction::Install,
        TrustOutcome::Failed(TrustFailure::Refused("denied".into())),
    );
    let steps = mac.notice.unwrap().manual.join(" ");
    assert!(steps.contains("Acceso a Llaveros"), "{steps}");

    let (windows, _, _) = outcome(
        Platform::Windows,
        TrustAction::Install,
        TrustOutcome::Failed(TrustFailure::ToolMissing),
    );
    let steps = windows.notice.unwrap().manual.join(" ");
    assert!(steps.contains("certmgr.msc"), "{steps}");
}

#[test]
fn a_success_or_a_cancellation_brings_no_manual_steps() {
    for result in [TrustOutcome::Done, TrustOutcome::Cancelled] {
        let (ui, _, _) = outcome(Platform::MacOs, TrustAction::Install, result);
        assert!(ui.notice.unwrap().manual.is_empty());
    }
}

#[test]
fn every_outcome_clears_the_wait_and_the_confirmation() {
    for result in [
        TrustOutcome::Done,
        TrustOutcome::Cancelled,
        TrustOutcome::Failed(TrustFailure::Busy),
        TrustOutcome::Failed(TrustFailure::Refused("x".into())),
    ] {
        let (ui, _, _) = outcome(Platform::MacOs, TrustAction::Install, result);
        assert_eq!((ui.pending, ui.confirming), (None, None));
    }
}

// ---- texts ----

#[test]
fn the_install_confirmation_is_complete_and_names_no_path() {
    assert_eq!(
        confirm_title(TrustAction::Install),
        "Instalar el certificado en el sistema"
    );
    let body = confirm_paragraphs(TrustAction::Install).join("\n");
    for expected in [
        "HTTP cache proxy local CA",
        "tu usuario",
        "otros usuarios de este equipo",
        "clave privada",
        "Quitar certificado del sistema",
    ] {
        assert!(body.contains(expected), "no {expected:?} in:\n{body}");
    }
    for forbidden in ["/", "\\", ".pem", "ca-key"] {
        assert!(!body.contains(forbidden), "{forbidden:?} in:\n{body}");
    }
}

#[test]
fn the_manual_steps_exist_for_macos_and_windows_only() {
    assert!(manual_steps(Platform::MacOs, TrustAction::Install)
        .join(" ")
        .contains("Acceso a Llaveros"));
    assert!(manual_steps(Platform::Windows, TrustAction::Install)
        .join(" ")
        .contains("certmgr.msc"));
    assert!(manual_steps(Platform::Other, TrustAction::Install).is_empty());
}

#[test]
fn linux_steps_hold_the_three_families_with_the_path_in_them() {
    let steps = linux_steps("'/home/ana/it'\\''s/ca-cert.pem'");
    let families: Vec<&str> = steps.iter().map(|s| s.family).collect();
    assert_eq!(families, ["Debian y Ubuntu", "Fedora y RHEL", "Arch"]);
    assert_eq!(
        steps[0].command,
        "sudo cp '/home/ana/it'\\''s/ca-cert.pem' /usr/local/share/ca-certificates/http-proxy-ca.crt \
         && sudo update-ca-certificates"
    );
    assert_eq!(
        steps[1].command,
        "sudo cp '/home/ana/it'\\''s/ca-cert.pem' /etc/pki/ca-trust/source/anchors/http-proxy-ca.pem \
         && sudo update-ca-trust"
    );
    assert_eq!(
        steps[2].command,
        "sudo trust anchor '/home/ana/it'\\''s/ca-cert.pem'"
    );
}

// ---- removing ----

fn removable(platform: Platform) -> TrustUi {
    ui_with(platform, TrustState::Installed)
}

#[test]
fn removing_is_offered_only_when_it_is_installed() {
    for platform in [Platform::MacOs, Platform::Windows] {
        assert_eq!(removable(platform).offered(), Offer::Remove, "{platform:?}");
        assert_eq!(installable(platform).offered(), Offer::Install);
    }
    for state in [
        TrustState::Installed,
        TrustState::NotInstalled,
        TrustState::Unsupported,
    ] {
        assert_eq!(ui_with(Platform::Other, state).offered(), Offer::Nothing);
    }
}

#[test]
fn removing_needs_the_confirmation_too() {
    let mut ui = removable(Platform::MacOs);
    ui.request(TrustAction::Remove);
    assert_eq!(ui.confirming, Some(TrustAction::Remove));
    assert_eq!(ui.pending, None, "opening it asks nothing of the system");
    assert!(matches!(ui.confirm(), Some(Command::RemoveCaTrust)));
    assert_eq!(ui.pending, Some(TrustAction::Remove));
    assert!(ui.confirm().is_none());
}

#[test]
fn a_removal_cannot_be_asked_for_when_it_is_not_installed() {
    let mut ui = installable(Platform::Windows);
    ui.request(TrustAction::Remove);
    assert_eq!(ui.confirming, None);
    let mut installed = removable(Platform::Windows);
    installed.request(TrustAction::Install);
    assert_eq!(
        installed.confirming, None,
        "nor an install when it is already there"
    );
}

#[test]
fn the_removal_confirmation_says_what_stays_and_names_no_path() {
    assert_eq!(
        confirm_title(TrustAction::Remove),
        "Quitar el certificado del sistema"
    );
    let body = confirm_paragraphs(TrustAction::Remove).join("\n");
    assert!(
        body.contains("volverán a rechazar el HTTPS del proxy"),
        "{body}"
    );
    assert!(
        body.contains("No se borra la autoridad del proxy ni sus archivos"),
        "{body}"
    );
    for forbidden in ["/", "\\", ".pem", "ca-key"] {
        assert!(!body.contains(forbidden), "{forbidden:?} in:\n{body}");
    }
}

fn removal_outcome(platform: Platform, result: TrustOutcome) -> (TrustUi, Severity, String) {
    let mut ui = removable(platform);
    ui.request(TrustAction::Remove);
    ui.confirm();
    let (severity, text) = ui.apply_outcome(TrustAction::Remove, result);
    (ui, severity, text)
}

#[test]
fn a_done_removal_says_so() {
    let (ui, severity, text) = removal_outcome(Platform::MacOs, TrustOutcome::Done);
    assert_eq!(
        (severity, text.as_str()),
        (Severity::Info, "Certificado quitado del sistema.")
    );
    assert_eq!(ui.pending, None);
}

#[test]
fn a_certificate_still_trusted_after_removing_says_to_remove_it_by_hand() {
    let (mac, severity, text) = removal_outcome(
        Platform::MacOs,
        TrustOutcome::Failed(TrustFailure::StillTrusted),
    );
    assert_eq!(severity, Severity::Error);
    assert_eq!(
        text,
        "El certificado sigue siendo de confianza: está instalado por otro medio (por ejemplo, \
         para todo el equipo). Quítalo a mano."
    );
    assert!(mac.notice.unwrap().manual.join(" ").contains("suprímelo"));

    let (windows, _, _) = removal_outcome(
        Platform::Windows,
        TrustOutcome::Failed(TrustFailure::StillTrusted),
    );
    assert!(windows.notice.unwrap().manual.join(" ").contains("borra"));
}

#[test]
fn a_refused_or_cancelled_removal_uses_the_words_of_removing() {
    let (_, severity, text) = removal_outcome(
        Platform::MacOs,
        TrustOutcome::Failed(TrustFailure::Refused("x".into())),
    );
    assert_eq!(severity, Severity::Error);
    assert_eq!(text, "El sistema no permitió quitar el certificado: x");

    let (_, severity, text) = removal_outcome(Platform::Windows, TrustOutcome::Cancelled);
    assert_eq!(
        (severity, text.as_str()),
        (Severity::Info, "Cancelado: no se cambió nada.")
    );
}
