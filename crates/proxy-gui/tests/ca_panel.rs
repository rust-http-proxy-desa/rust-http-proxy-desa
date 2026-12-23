//! The «Certificado HTTPS» card: the snippets with the real port and path,
//! their copy buttons, their notes and the limits (contracts/ui-behavior.md).

mod common;

use std::path::PathBuf;

use common::SettingsScreen;
use proxy_core::api::{Command, Event};
use proxy_core::snippets::{generate, quote_posix, Shell};
use proxy_core::trust::{Platform, TrustAction, TrustFailure, TrustOutcome, TrustState};
use proxy_core::Mode;
use proxy_gui::state::AppState;

fn cert_in(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("ca-cert.pem")
}

fn state(port: u16, cert: PathBuf) -> AppState {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::Started { port });
    state.ca_cert_path = Some(cert);
    // macOS has no block of manual steps before the snippets, so the n-th
    // «Copiar» is the n-th snippet whatever system the test runs on.
    state.trust.platform = Platform::MacOs;
    state
}

fn screen(port: u16, cert: PathBuf, width: f32) -> SettingsScreen {
    let mut screen = SettingsScreen::with_height(state(port, cert), width, 4000.0);
    // The tests do not depend on the system they run on.
    screen.panels.ca.shell = Shell::Posix;
    screen.frames(3);
    screen
}

#[test]
fn the_card_shows_the_four_snippets_with_the_real_port_and_path() {
    let dir = tempfile::tempdir().unwrap();
    let cert = cert_in(&dir);
    let screen = screen(9191, cert.clone(), 1100.0);
    let text = screen.text();
    for expected in [
        "NODE_EXTRA_CA_CERTS",
        "curl",
        "REQUESTS_CA_BUNDLE",
        "HTTPS_PROXY",
        "127.0.0.1:9191",
        cert.to_str().unwrap(),
    ] {
        assert!(text.contains(expected), "no {expected:?} in:\n{text}");
    }
    assert!(!text.contains("ca-key"), "{text}");
}

#[test]
fn each_snippet_has_a_copy_button_that_copies_exactly_its_text() {
    let dir = tempfile::tempdir().unwrap();
    let cert = cert_in(&dir);
    let expected = generate(Shell::Posix, &cert, 9191).unwrap();
    let mut screen = screen(9191, cert, 1100.0);
    for (i, snippet) in expected.iter().enumerate() {
        assert!(
            screen.click_nth("Copiar", i),
            "no copy button #{i}:\n{}",
            screen.text()
        );
        assert_eq!(screen.copied.last(), Some(&snippet.text), "button #{i}");
    }
    assert_eq!(screen.copied.len(), 4);
}

#[test]
fn a_different_port_changes_every_snippet() {
    let dir = tempfile::tempdir().unwrap();
    let screen = screen(8080, cert_in(&dir), 1100.0);
    let text = screen.text();
    assert!(text.contains("127.0.0.1:8080"), "{text}");
    assert!(!text.contains("9191"), "{text}");
}

#[test]
fn without_a_port_the_card_says_the_proxy_is_not_running() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = AppState::new(Mode::Record);
    state.ca_cert_path = Some(cert_in(&dir));
    let mut screen = SettingsScreen::new(state, 1100.0);
    screen.panels.ca.shell = Shell::Posix;
    screen.frames(3);
    let text = screen.text();
    assert!(text.contains("El proxy no está en marcha"), "{text}");
    assert!(!text.contains("NODE_EXTRA_CA_CERTS"), "{text}");

    // The same when the port is known but the certificate path is not.
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::Started { port: 9191 });
    let mut screen = SettingsScreen::new(state, 1100.0);
    screen.frames(3);
    assert!(screen.text().contains("El proxy no está en marcha"));
}

#[test]
fn every_snippet_says_what_it_affects() {
    let dir = tempfile::tempdir().unwrap();
    let screen = screen(9191, cert_in(&dir), 1100.0);
    assert_eq!(screen.count("Solo afecta a esta terminal"), 4);
}

#[test]
fn the_node_snippet_warns_about_the_version() {
    let dir = tempfile::tempdir().unwrap();
    let screen = screen(9191, cert_in(&dir), 1100.0);
    assert_eq!(screen.count("22.21"), 1);
}

#[test]
fn curl_and_python_say_they_replace_the_trust_list() {
    let dir = tempfile::tempdir().unwrap();
    let screen = screen(9191, cert_in(&dir), 1100.0);
    assert_eq!(screen.count("Sustituye"), 2);
}

#[test]
fn powershell_changes_the_syntax_and_the_interpreter_line() {
    let dir = tempfile::tempdir().unwrap();
    let mut screen = screen(9191, cert_in(&dir), 1100.0);
    screen.panels.ca.shell = Shell::PowerShell;
    screen.frames(3);
    let text = screen.text();
    for expected in [
        "$env:NODE_EXTRA_CA_CERTS",
        "curl.exe",
        "--ssl-no-revoke",
        "Escritos para PowerShell",
        "revocación",
    ] {
        assert!(text.contains(expected), "no {expected:?} in:\n{text}");
    }
    assert!(!text.contains("export "), "{text}");
}

#[test]
fn posix_names_bash_and_zsh() {
    let dir = tempfile::tempdir().unwrap();
    let screen = screen(9191, cert_in(&dir), 1100.0);
    let text = screen.text();
    assert!(text.contains("Escritos para bash o zsh"), "{text}");
    assert!(text.contains("export NODE_EXTRA_CA_CERTS"), "{text}");
    assert!(!text.contains("revocación"), "{text}");
}

#[test]
fn an_unsupported_path_shows_a_message_instead_of_snippets() {
    let dir = tempfile::tempdir().unwrap();
    let cert = dir.path().join("two\nlines").join("ca-cert.pem");
    let screen = screen(9191, cert, 1100.0);
    let text = screen.text();
    assert!(text.contains("caracteres que no se pueden pegar"), "{text}");
    assert!(!text.contains("NODE_EXTRA_CA_CERTS"), "{text}");
}

#[test]
fn the_export_form_is_still_there() {
    let dir = tempfile::tempdir().unwrap();
    let screen = screen(9191, cert_in(&dir), 1100.0);
    assert!(screen.text().contains("Exportar certificado"));
}

#[test]
fn the_limits_are_stated() {
    let dir = tempfile::tempdir().unwrap();
    let screen = screen(9191, cert_in(&dir), 1100.0);
    let text = screen.text();
    for expected in [
        "Firefox",
        "Java",
        "Node, Python y curl no usan el almacén del sistema",
    ] {
        assert!(text.contains(expected), "no {expected:?} in:\n{text}");
    }
}

#[test]
fn the_snippets_fit_in_a_narrow_window() {
    let dir = tempfile::tempdir().unwrap();
    let screen = screen(9191, cert_in(&dir), 860.0);
    assert!(
        screen.right_edge() <= 860.0,
        "something is painted past the window: {}",
        screen.right_edge()
    );
}

// ---- the snippets do not depend on the system ----

#[test]
fn the_snippets_are_the_same_on_every_platform() {
    let dir = tempfile::tempdir().unwrap();
    for platform in [Platform::MacOs, Platform::Windows, Platform::Other] {
        let mut app = state(9191, cert_in(&dir));
        app.trust.platform = platform;
        let mut screen = SettingsScreen::with_height(app, 1100.0, 4000.0);
        screen.panels.ca.shell = Shell::Posix;
        screen.frames(3);
        assert_eq!(
            screen.count("Solo afecta a esta terminal"),
            4,
            "{platform:?}"
        );
        assert!(
            screen.text().contains("NODE_EXTRA_CA_CERTS"),
            "{platform:?}"
        );
    }
}

// ---- trusting the certificate in the system ----

const CERT: &str = "/home/ana/.http-proxy/config/ca/ca-cert.pem";

fn trust_screen(platform: Platform, known: Option<TrustState>) -> SettingsScreen {
    let mut app = state(9191, PathBuf::from(CERT));
    app.trust.platform = platform;
    if let Some(known) = known {
        app.apply(Event::CaTrust(known));
    }
    let mut screen = SettingsScreen::with_height(app, 1100.0, 4000.0);
    screen.panels.ca.shell = Shell::Posix;
    screen.frames(3);
    screen
}

const INSTALL_BUTTON: &str = "Instalar certificado en el sistema";
const CONFIRM_TITLE: &str = "Instalar el certificado en el sistema";

fn installs(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|c| matches!(c, Command::InstallCaTrust))
        .count()
}

/// Everything painted from the title of the confirmation on: the page is
/// painted first and the confirmation, on top of it, after.
fn confirmation_text(screen: &SettingsScreen) -> String {
    let text = screen.text();
    let from = text.find(CONFIRM_TITLE).expect("the confirmation is open");
    text[from..].to_string()
}

#[test]
fn macos_says_what_the_state_is_and_offers_to_install() {
    let waiting = trust_screen(Platform::MacOs, None);
    assert!(waiting.text().contains("Comprobando…"));
    assert!(!waiting.text().contains(INSTALL_BUTTON));

    let clean = trust_screen(Platform::MacOs, Some(TrustState::NotInstalled));
    assert!(clean.text().contains("No instalado"), "{}", clean.text());
    assert!(clean.text().contains(INSTALL_BUTTON));

    let unknown = trust_screen(Platform::MacOs, Some(TrustState::Unknown("x".into())));
    let text = unknown.text();
    assert!(text.contains("No se pudo comprobar: x"), "{text}");
    assert!(!text.contains(INSTALL_BUTTON));
    assert!(
        text.contains("Acceso a Llaveros"),
        "the manual steps are there: {text}"
    );
}

#[test]
fn windows_is_like_macos_with_its_own_manual_steps() {
    let clean = trust_screen(Platform::Windows, Some(TrustState::NotInstalled));
    assert!(clean.text().contains(INSTALL_BUTTON));
    let unknown = trust_screen(Platform::Windows, Some(TrustState::Unknown("x".into())));
    assert!(unknown.text().contains("certmgr.msc"), "{}", unknown.text());
    assert!(!unknown.text().contains(INSTALL_BUTTON));
}

#[test]
fn clicking_install_opens_the_confirmation_and_sends_nothing() {
    let mut screen = trust_screen(Platform::MacOs, Some(TrustState::NotInstalled));
    assert!(screen.click_exact(INSTALL_BUTTON));
    assert!(screen.text().contains(CONFIRM_TITLE), "{}", screen.text());
    assert_eq!(installs(&screen.take_commands()), 0);
}

#[test]
fn cancel_closes_it_and_sends_nothing() {
    let mut screen = trust_screen(Platform::MacOs, Some(TrustState::NotInstalled));
    screen.click_exact(INSTALL_BUTTON);
    assert!(screen.click_exact("Cancelar"), "{}", screen.text());
    assert!(!screen.text().contains(CONFIRM_TITLE));
    assert_eq!(installs(&screen.take_commands()), 0);
    assert!(
        screen.state.trust.notice.is_none(),
        "cancelling leaves no message"
    );
}

#[test]
fn escape_closes_the_confirmation() {
    let mut screen = trust_screen(Platform::Windows, Some(TrustState::NotInstalled));
    screen.click_exact(INSTALL_BUTTON);
    assert!(screen.text().contains(CONFIRM_TITLE));
    screen.press_escape();
    assert!(!screen.text().contains(CONFIRM_TITLE), "{}", screen.text());
    assert_eq!(installs(&screen.take_commands()), 0);
}

#[test]
fn confirming_sends_exactly_one_install_and_shows_the_wait() {
    let mut screen = trust_screen(Platform::MacOs, Some(TrustState::NotInstalled));
    screen.click_exact(INSTALL_BUTTON);
    assert!(screen.click_exact("Instalar"), "{}", screen.text());
    assert_eq!(installs(&screen.take_commands()), 1);
    let text = screen.text();
    assert!(
        text.contains("Esperando la autorización del sistema…"),
        "{text}"
    );
    assert!(!text.contains(INSTALL_BUTTON), "no button while waiting");
    assert!(!text.contains(CONFIRM_TITLE));
    assert_eq!(screen.state.trust.pending, Some(TrustAction::Install));
}

#[test]
fn the_confirmation_names_no_path_and_no_key() {
    let mut screen = trust_screen(Platform::MacOs, Some(TrustState::NotInstalled));
    screen.click_exact(INSTALL_BUTTON);
    let text = confirmation_text(&screen);
    for expected in ["HTTP cache proxy local CA", "tu usuario", "clave privada"] {
        assert!(text.contains(expected), "no {expected:?} in:\n{text}");
    }
    for forbidden in ["ca-key", ".pem", CERT, "/home"] {
        assert!(!text.contains(forbidden), "{forbidden:?} in:\n{text}");
    }
}

#[test]
fn a_refused_install_shows_the_reason_and_the_manual_steps() {
    let mut screen = trust_screen(Platform::MacOs, Some(TrustState::NotInstalled));
    screen.state.apply(Event::CaTrustOutcome {
        action: TrustAction::Install,
        outcome: TrustOutcome::Failed(TrustFailure::Refused("denied".into())),
    });
    screen.frames(3);
    let text = screen.text();
    assert!(
        text.contains("El sistema no permitió instalar el certificado: denied"),
        "{text}"
    );
    assert!(text.contains("Acceso a Llaveros"), "{text}");
}

#[test]
fn a_cancelled_install_says_so_and_is_not_an_error() {
    let mut screen = trust_screen(Platform::Windows, Some(TrustState::NotInstalled));
    screen.state.apply(Event::CaTrustOutcome {
        action: TrustAction::Install,
        outcome: TrustOutcome::Cancelled,
    });
    screen.frames(3);
    let text = screen.text();
    assert!(text.contains("Cancelado: no se cambió nada."), "{text}");
    assert!(!text.contains("No se pudo"), "{text}");
}

#[test]
fn after_installing_the_card_shows_the_verified_state() {
    let mut screen = trust_screen(Platform::MacOs, Some(TrustState::NotInstalled));
    screen.state.apply(Event::CaTrustOutcome {
        action: TrustAction::Install,
        outcome: TrustOutcome::Done,
    });
    screen.state.apply(Event::CaTrust(TrustState::Installed));
    screen.frames(3);
    let text = screen.text();
    assert!(text.contains("Instalado y de confianza"), "{text}");
    assert!(text.contains("Certificado instalado"), "{text}");
    assert!(!text.contains(INSTALL_BUTTON), "nothing left to install");
}

// ---- taking the certificate out of the system ----

const REMOVE_BUTTON: &str = "Quitar certificado del sistema";
const REMOVE_TITLE: &str = "Quitar el certificado del sistema";

fn removals(commands: &[Command]) -> usize {
    commands
        .iter()
        .filter(|c| matches!(c, Command::RemoveCaTrust))
        .count()
}

#[test]
fn when_it_is_installed_the_card_offers_to_remove_and_not_to_install() {
    for platform in [Platform::MacOs, Platform::Windows] {
        let screen = trust_screen(platform, Some(TrustState::Installed));
        let text = screen.text();
        assert!(
            text.contains("Instalado y de confianza en este sistema"),
            "{platform:?}: {text}"
        );
        assert!(text.contains(REMOVE_BUTTON), "{platform:?}: {text}");
        assert!(!text.contains(INSTALL_BUTTON), "{platform:?}: {text}");
    }
}

#[test]
fn clicking_remove_opens_the_confirmation_and_sends_nothing() {
    let mut screen = trust_screen(Platform::MacOs, Some(TrustState::Installed));
    assert!(screen.click_exact(REMOVE_BUTTON));
    assert!(screen.text().contains(REMOVE_TITLE), "{}", screen.text());
    assert!(screen.text().contains("No se borra la autoridad del proxy"));
    assert_eq!(removals(&screen.take_commands()), 0);
}

#[test]
fn cancel_and_escape_close_the_removal_without_a_command() {
    let mut screen = trust_screen(Platform::Windows, Some(TrustState::Installed));
    screen.click_exact(REMOVE_BUTTON);
    assert!(screen.click_exact("Cancelar"));
    assert!(!screen.text().contains(REMOVE_TITLE));
    assert_eq!(removals(&screen.take_commands()), 0);

    screen.click_exact(REMOVE_BUTTON);
    screen.press_escape();
    assert!(!screen.text().contains(REMOVE_TITLE));
    assert_eq!(removals(&screen.take_commands()), 0);
    assert!(screen.state.trust.notice.is_none());
}

#[test]
fn confirming_sends_exactly_one_removal_and_shows_the_wait() {
    let mut screen = trust_screen(Platform::MacOs, Some(TrustState::Installed));
    screen.click_exact(REMOVE_BUTTON);
    assert!(screen.click_exact("Quitar"), "{}", screen.text());
    assert_eq!(removals(&screen.take_commands()), 1);
    let text = screen.text();
    assert!(
        text.contains("Esperando la autorización del sistema…"),
        "{text}"
    );
    assert!(!text.contains(REMOVE_BUTTON));
}

#[test]
fn after_removing_the_install_button_comes_back() {
    let mut screen = trust_screen(Platform::MacOs, Some(TrustState::Installed));
    screen.state.apply(Event::CaTrustOutcome {
        action: TrustAction::Remove,
        outcome: TrustOutcome::Done,
    });
    screen.state.apply(Event::CaTrust(TrustState::NotInstalled));
    screen.frames(3);
    let text = screen.text();
    assert!(text.contains(INSTALL_BUTTON), "{text}");
    assert!(!text.contains(REMOVE_BUTTON), "{text}");
    assert!(text.contains("Certificado quitado del sistema."), "{text}");
}

#[test]
fn there_is_no_remove_button_when_it_is_not_installed_or_on_linux() {
    let clean = trust_screen(Platform::MacOs, Some(TrustState::NotInstalled));
    assert!(!clean.text().contains(REMOVE_BUTTON));
    for state in [
        TrustState::Installed,
        TrustState::NotInstalled,
        TrustState::Unsupported,
    ] {
        let linux = trust_screen(Platform::Other, Some(state));
        assert!(!linux.text().contains(REMOVE_BUTTON), "{}", linux.text());
    }
}

// ---- Linux: by hand ----

#[test]
fn linux_has_no_button_and_shows_the_manual_lines() {
    let screen = trust_screen(Platform::Other, Some(TrustState::Unsupported));
    let text = screen.text();
    assert!(!text.contains(INSTALL_BUTTON), "{text}");
    assert!(!text.contains("Comprobando…"), "no state line on Linux");
    for expected in [
        "En Linux el certificado se instala a mano.",
        "Debian y Ubuntu",
        "sudo update-ca-certificates",
        "Fedora y RHEL",
        "sudo update-ca-trust",
        "Arch",
        "sudo trust anchor",
        "pueden no leer ese almacén",
    ] {
        assert!(text.contains(expected), "no {expected:?} in:\n{text}");
    }
    assert!(
        text.contains(&quote_posix(CERT)),
        "the real path, quoted: {text}"
    );
}

#[test]
fn each_linux_line_has_a_copy_button_and_the_snippets_come_after() {
    let mut screen = trust_screen(Platform::Other, Some(TrustState::Unsupported));
    let lines = proxy_gui::ca_trust::linux_steps(&quote_posix(CERT));
    for (i, step) in lines.iter().enumerate() {
        assert!(screen.click_nth("Copiar", i), "no copy button #{i}");
        assert_eq!(screen.copied.last(), Some(&step.command), "line #{i}");
    }
    // The fourth button is already the first snippet (Node).
    assert!(screen.click_nth("Copiar", 3));
    assert!(screen
        .copied
        .last()
        .unwrap()
        .contains("NODE_EXTRA_CA_CERTS"));
}
