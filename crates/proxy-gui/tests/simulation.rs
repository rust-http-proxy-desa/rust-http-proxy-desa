//! Simulating the network from the window (spec 007).

mod common;

use common::{exchange_of, traffic_text, ListScreen};
use eframe::egui;
use proxy_core::api::{Command, Event, SaveOutcome, Source, TrafficEntry};
use proxy_core::simulation::Simulated;
use proxy_core::simulation::{Fault, Simulation};
use proxy_core::Mode;
use proxy_gui::simulation_form::{label, FaultChoice, SimulationForm};
use proxy_gui::state::{AppState, Screen};

fn simulation(latency_ms: u32, fault: Option<Fault>) -> Simulation {
    Simulation { latency_ms, fault }
}

fn typed(text: &str, current: Simulation) -> (SimulationForm, Option<Command>) {
    let mut form = SimulationForm::default();
    form.sync(current);
    form.latency = text.into();
    let command = form.apply_latency("/", current);
    (form, command)
}

fn sent(command: Option<Command>) -> Simulation {
    match command {
        Some(Command::SetSimulation { prefix, simulation }) => {
            assert_eq!(prefix, "/");
            simulation
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_valid_latency_is_sent_and_keeps_the_fault() {
    let current = simulation(5, Some(Fault::NoNetwork));
    let (form, command) = typed(" 2000 ", current);
    assert_eq!(form.error, None);
    assert_eq!(sent(command), simulation(2000, Some(Fault::NoNetwork)));
    let (_, command) = typed("", current);
    assert_eq!(sent(command).latency_ms, 0);
    // Writing what is already in force sends nothing.
    assert!(typed("5", current).1.is_none());
}

#[test]
fn an_invalid_latency_says_why_and_sends_nothing() {
    for text in ["abc", "-1", "60001", "1.5"] {
        let (form, command) = typed(text, simulation(0, None));
        assert!(command.is_none(), "{text}");
        assert!(form.error.unwrap().contains("60000"), "{text}");
    }
}

#[test]
fn a_new_list_does_not_change_the_field_being_edited() {
    let mut editing = SimulationForm::default();
    let mut idle = SimulationForm::default();
    for form in [&mut editing, &mut idle] {
        form.sync(simulation(10, None));
    }
    editing.editing = true;
    editing.latency = "12".into();
    for form in [&mut editing, &mut idle] {
        form.sync(simulation(30, None));
    }
    assert_eq!(editing.latency, "12");
    assert_eq!(idle.latency, "30");
}

#[test]
fn a_refused_value_stays_until_the_simulation_changes() {
    let current = simulation(10, None);
    let (mut form, _) = typed("abc", current);
    form.sync(current);
    assert_eq!(form.latency, "abc");
    assert!(form.error.is_some());
    form.sync(simulation(0, None));
    assert_eq!(form.latency, "");
    assert_eq!(form.error, None);
}

#[test]
fn the_label_sums_up_what_is_on() {
    assert_eq!(label(simulation(0, None)), None);
    assert_eq!(
        label(simulation(2000, None)).unwrap(),
        "simulando: +2000 ms"
    );
}

#[test]
fn the_list_of_the_active_set_is_kept_and_forgotten_with_it() {
    let mut state = AppState::new(Mode::Record);
    let sets = |active: &str| Event::SetsListed {
        sets: vec!["default".into(), "other".into()],
        active: active.into(),
    };
    let listed = |set: &str| Event::SimulationsListed {
        set: set.into(),
        simulations: vec![("/".into(), simulation(5, None))],
    };
    state.apply(sets("default"));
    state.apply(listed("other"));
    assert!(state.simulations.is_empty());
    state.apply(listed("default"));
    assert_eq!(state.simulations.len(), 1);
    state.apply(sets("other"));
    assert!(state.simulations.is_empty());
}

#[test]
fn choosing_a_fault_sends_it_and_keeps_the_latency() {
    let current = simulation(100, None);
    for (choice, fault) in [
        (FaultChoice::ServerError, Some(Fault::ServerError)),
        (FaultChoice::Timeout, Some(Fault::Timeout { wait_secs: 30 })),
        (FaultChoice::NoNetwork, Some(Fault::NoNetwork)),
    ] {
        let mut form = SimulationForm::default();
        form.sync(current);
        assert_eq!(form.wait, "30");
        let command = form.apply_fault("/", current, choice);
        assert_eq!(sent(command), simulation(100, fault));
    }
    let on = simulation(100, Some(Fault::NoNetwork));
    let mut form = SimulationForm::default();
    let command = form.apply_fault("/", on, FaultChoice::Off);
    assert_eq!(sent(command), simulation(100, None));
    assert!(form.apply_fault("/", on, FaultChoice::NoNetwork).is_none());
}

#[test]
fn an_invalid_wait_says_why_and_sends_nothing() {
    let current = simulation(0, Some(Fault::Timeout { wait_secs: 5 }));
    let mut form = SimulationForm::default();
    form.sync(current);
    assert_eq!(form.wait, "5");
    for text in ["0", "301", "abc", ""] {
        form.wait = text.into();
        assert!(form.apply_wait("/", current).is_none(), "{text}");
        assert!(form.error.as_deref().unwrap().contains("300"), "{text}");
    }
    form.wait = "12".into();
    let command = form.apply_wait("/", current);
    assert_eq!(
        sent(command),
        simulation(0, Some(Fault::Timeout { wait_secs: 12 }))
    );
    assert_eq!(form.error, None);
}

#[test]
fn the_label_names_the_fault() {
    for (fault, words) in [
        (Fault::ServerError, "error 500"),
        (Fault::Timeout { wait_secs: 7 }, "timeout 7 s"),
        (Fault::NoNetwork, "sin red"),
    ] {
        assert_eq!(
            label(simulation(2000, Some(fault))).unwrap(),
            format!("simulando: +2000 ms · {words}")
        );
        assert_eq!(
            label(simulation(0, Some(fault))).unwrap(),
            format!("simulando: {words}")
        );
    }
}

const OFF: &str = "Apagar todas";
const HELP: &str = "Apaga las simulaciones de todos los conjuntos";

fn simulating(count: usize) -> AppState {
    let mut state = AppState::new(Mode::Record);
    state.active_set = "default".into();
    state.apply(Event::SimulationsListed {
        set: "default".into(),
        simulations: (0..count)
            .map(|n| (format!("/{n}"), simulation(5, None)))
            .collect(),
    });
    state
}

#[test]
fn the_banner_shows_on_both_screens_and_turns_everything_off() {
    assert!(ListScreen::simulation_banner(simulating(0))
        .text()
        .is_empty());
    for screen in [Screen::Main, Screen::Settings] {
        let mut state = simulating(2);
        state.screen = screen;
        let text = ListScreen::simulation_banner(state).text();
        assert!(
            text.contains("⚠ Simulando la red en 2 destino(s)"),
            "{text}"
        );
    }
    let mut banner = ListScreen::simulation_banner(simulating(1));
    let pos = banner.position_of(OFF).unwrap();
    banner.frame(vec![egui::Event::PointerMoved(pos)]);
    banner.frames(90);
    assert!(banner.text().contains(HELP), "{}", banner.text());
    assert!(banner.click(OFF));
    assert!(matches!(
        banner.commands.as_slice(),
        [Command::ClearSimulations]
    ));
}

fn entry(id: u64, status: Option<u16>, simulated: Option<Simulated>) -> TrafficEntry {
    TrafficEntry {
        id,
        method: "GET".into(),
        url: "http://h/items".into(),
        status,
        source: Source::Error,
        mode: Mode::Record,
        key: None,
        url_warning: false,
        at: "2026-12-28T10:00:00Z".into(),
        save: SaveOutcome::NotRecording,
        simulated,
    }
}

fn simulated(latency_ms: u32, fault: Option<Fault>, cancelled: bool) -> Option<Simulated> {
    Some(Simulated {
        simulation: simulation(latency_ms, fault),
        cancelled,
    })
}

#[test]
fn the_traffic_list_marks_the_simulated_entries() {
    let mut state = AppState::new(Mode::Record);
    state.apply(Event::Traffic(entry(1, Some(200), None)));
    let text = traffic_text(&mut state);
    assert!(!text.contains("simulada"), "{text}");
    assert!(!text.contains("Sin respuesta"), "{text}");

    state.apply(Event::Traffic(entry(2, None, simulated(2000, None, true))));
    let text = traffic_text(&mut state);
    assert!(
        text.contains("simulada: +2000 ms · cancelada por la app"),
        "{text}"
    );
    assert!(text.contains("Sin respuesta"), "{text}");

    // With a timeout the latency was not applied.
    let timeout = Some(Fault::Timeout { wait_secs: 3 });
    state.apply(Event::Traffic(entry(
        3,
        None,
        simulated(2000, timeout, false),
    )));
    let text = traffic_text(&mut state);
    assert!(text.contains("simulada: timeout 3 s"), "{text}");
}

#[test]
fn the_detail_says_it_too() {
    let mut state = AppState::new(Mode::Record);
    state.inspect(7);
    let mut exchange = exchange_of(None, &[], b"");
    exchange.status = None;
    exchange.simulated = simulated(0, Some(Fault::NoNetwork), false);
    state.apply(Event::ExchangeDetail {
        id: 7,
        exchange: Some(Box::new(exchange)),
    });
    let text = ListScreen::exchange_detail(state).text();
    assert!(text.contains("simulada: sin red"), "{text}");
    assert!(text.contains("Sin respuesta"), "{text}");
}

#[test]
fn simulated_faults_add_no_messages() {
    let mut state = AppState::new(Mode::Record);
    let fault = Some(Fault::ServerError);
    for id in 0..10 {
        state.apply(Event::Traffic(entry(
            id,
            Some(500),
            simulated(0, fault, false),
        )));
    }
    state.apply(Event::Traffic(entry(11, None, simulated(5, None, true))));
    assert!(state.messages.is_empty(), "{:?}", state.messages);
    // A real failure is still told, also on a target with latency.
    state.apply(Event::Traffic(entry(
        12,
        Some(502),
        simulated(5, None, false),
    )));
    assert_eq!(state.messages.len(), 1);
}
