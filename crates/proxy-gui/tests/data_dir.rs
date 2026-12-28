//! The data folder in the interface (spec 009, contracts/ui-behavior.md).

mod common;

use std::path::PathBuf;

use common::ListScreen;
use proxy_core::api::{Command, Event};
use proxy_core::location::{Plan, Refusal};
use proxy_core::Mode;
use proxy_gui::state::{AppState, Screen};

const WARNING: &str = "Las direcciones guardadas pueden incluir claves o tokens. Tenlo en \
                       cuenta si la carpeta se comparte, se sincroniza o se versiona.";

fn state_with(path: &str, is_default: bool, unavailable: Option<&str>) -> AppState {
    let mut state = AppState::new(Mode::Passthrough);
    state.data.default_dir = Some("/home/u/data".into());
    state.apply(Event::DataDir {
        path: path.into(),
        is_default,
        unavailable: unavailable.map(PathBuf::from),
    });
    state
}

fn planned(state: &mut AppState, path: &str, plan: Plan) -> Vec<Command> {
    state.apply(Event::DataDirPlan {
        path: path.into(),
        plan,
    })
}

/// The text of a frame without the line breaks that wrapping adds.
fn flat(screen: &ListScreen) -> String {
    screen
        .text()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn the_card_shows_the_folder_the_buttons_and_the_warning() {
    let screen = ListScreen::data_dir_card(state_with("/home/u/data", true, None));
    let text = flat(&screen);
    for expected in [
        "/home/u/data",
        "predeterminada",
        "Examinar…",
        "Usar esta carpeta",
        "Volver a la predeterminada",
        WARNING,
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    let screen = ListScreen::data_dir_card(state_with("/mnt/mine", false, None));
    assert!(flat(&screen).contains("/mnt/mine"));
    assert!(
        screen.position_of("predeterminada").is_some(),
        "in the button"
    );
    assert!(!screen.text().lines().any(|line| line == "predeterminada"));
}

#[test]
fn using_a_typed_folder_only_asks_what_would_happen() {
    let mut state = state_with("/home/u/data", true, None);
    state.data.typed = "  /mnt/mine ".into();
    let mut screen = ListScreen::data_dir_card(state);
    assert!(screen.click_exact("Usar esta carpeta"));
    assert!(matches!(
        screen.commands.as_slice(),
        [Command::InspectDataDir { path }] if path == &PathBuf::from("/mnt/mine")
    ));
}

#[test]
fn going_back_to_the_default_is_off_when_already_there() {
    let mut screen = ListScreen::data_dir_card(state_with("/home/u/data", true, None));
    screen.click_exact("Volver a la predeterminada");
    assert!(screen.commands.is_empty());

    let mut screen = ListScreen::data_dir_card(state_with("/mnt/mine", false, None));
    screen.click_exact("Volver a la predeterminada");
    assert!(matches!(
        screen.commands.as_slice(),
        [Command::InspectDataDir { path }] if path == &PathBuf::from("/home/u/data")
    ));
}

#[test]
fn each_refusal_has_its_own_text() {
    for (refusal, text) in [
        (
            Refusal::NotAbsolute,
            "Escribe la ruta completa de la carpeta.",
        ),
        (
            Refusal::Nested,
            "No puede ser una carpeta que contenga a la actual ni estar dentro de ella.",
        ),
        (
            Refusal::Config,
            "Esa carpeta se mezcla con la del certificado y expondría su clave privada.",
        ),
        (
            Refusal::Foreign,
            "La carpeta ya tiene un «sets» o un «state.json» que no son de esta aplicación.",
        ),
        (
            Refusal::NotWritable("no".into()),
            "No se puede escribir en la carpeta: no.",
        ),
    ] {
        let mut state = state_with("/home/u/data", true, None);
        assert!(planned(&mut state, "/x", Plan::Refused(refusal)).is_empty());
        assert_eq!(state.data.confirm, None);
        let screen = ListScreen::data_dir_card(state);
        assert!(flat(&screen).contains(text), "{text}: {}", screen.text());
    }
    let mut state = state_with("/home/u/data", true, None);
    state.apply(Event::DataDirRefused {
        reason: "disk full".into(),
    });
    assert_eq!(
        state.data.refusal.as_deref(),
        Some("No se cambió de carpeta: disk full. Se sigue usando «/home/u/data».")
    );
}

#[test]
fn each_plan_is_confirmed_with_its_own_text_and_button() {
    for (plan, text, button) in [
        (
            Plan::Copy,
            "Se copiará todo lo guardado en «/mnt/mine» y se usará desde ahora. La carpeta \
             actual queda como está.",
            "Copiar y usar",
        ),
        (
            Plan::UseExisting,
            "La carpeta «/mnt/mine» ya tiene datos: se usarán tal como están y no se copiará \
             nada. Lo de la carpeta actual queda como está.",
            "Usar esos datos",
        ),
    ] {
        let mut state = state_with("/home/u/data", true, None);
        planned(&mut state, "/mnt/mine", plan.clone());
        let mut screen = ListScreen::data_dir_confirm(state);
        assert!(flat(&screen).contains(text), "{}", screen.text());

        assert!(screen.click_exact("Cancelar"));
        assert!(screen.commands.is_empty());
        assert_eq!(screen.state.data.confirm, None);

        planned(&mut screen.state, "/mnt/mine", plan.clone());
        screen.frames(3);
        assert!(screen.click_exact(button));
        assert!(matches!(
            screen.commands.as_slice(),
            [Command::ChangeDataDir { plan: sent, .. }] if *sent == plan
        ));
        // While it runs there is nothing to press.
        screen.frames(3);
        assert!(screen.text().contains("Cambiando de carpeta…"));
        assert!(screen.position_of("Cancelar").is_none());
        assert!(screen.position_of(button).is_none());
    }
}

#[test]
fn the_folder_in_use_asks_for_no_confirmation() {
    let mut state = state_with("/home/u/data", true, None);
    assert!(planned(&mut state, "/home/u/data", Plan::Same).is_empty());
    assert_eq!(state.data.confirm, None);
}

#[test]
fn after_a_change_nothing_open_or_filtered_remains() {
    let mut state = state_with("/home/u/data", true, None);
    state.selected = Some("k".into());
    state.responses_filter = "x".into();
    state.data.typed = "/mnt/mine".into();
    state.data.changing = true;
    state.apply(Event::DataDirChanged);
    assert_eq!(state.selected, None);
    assert!(state.responses_filter.is_empty());
    assert!(state.data.typed.is_empty());
    assert!(!state.data.changing);
}

#[test]
fn a_missing_folder_is_warned_about_on_every_screen_until_another_is_chosen() {
    let warning = "No se encuentra la carpeta de datos «/mnt/gone». En esta sesión se usa \
                   «/home/u/data».";
    let mut state = state_with("/home/u/data", true, Some("/mnt/gone"));
    for screen in [Screen::Main, Screen::Settings] {
        state.screen = screen;
        let banner = ListScreen::data_dir_banner(std::mem::replace(
            &mut state,
            AppState::new(Mode::Passthrough),
        ));
        assert!(flat(&banner).contains(warning), "{}", banner.text());
        state = banner.state;
    }
    // The folder in use, chosen again, forgets the missing one.
    let commands = planned(&mut state, "/home/u/data", Plan::Same);
    assert!(matches!(
        commands.as_slice(),
        [Command::ChangeDataDir {
            plan: Plan::Same,
            ..
        }]
    ));
    state.apply(Event::DataDir {
        path: "/home/u/data".into(),
        is_default: true,
        unavailable: None,
    });
    let banner = ListScreen::data_dir_banner(state);
    assert!(!banner.text().contains("No se encuentra"));
}
