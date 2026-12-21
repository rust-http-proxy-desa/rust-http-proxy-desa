//! The form that edits the response of a traffic entry, drawn without a
//! window and driven with simulated clicks (FR-007 to FR-014).

mod common;

use common::{exchange_of, Screen, KEY};
use proxy_core::api::{Command, Event};
use proxy_core::store::{ResponseData, StoredResponse};

fn open_form(screen: &mut Screen) {
    screen.open_form_with("Editar respuesta");
}

fn editable() -> Screen {
    Screen::new(exchange_of(
        Some(KEY),
        &[("content-type", "application/json")],
        br#"{"a":1}"#,
    ))
}

fn edition(screen: &Screen, status: u16) -> StoredResponse {
    let Some(proxy_gui::state::Inspected::Ready(view)) = Some(&screen.state.inspected) else {
        panic!("not loaded");
    };
    view.exchange
        .to_stored(ResponseData::from_parts(status, vec![], b"x"))
        .unwrap()
}

#[test]
fn the_button_opens_the_form_and_asks_for_the_stored_edition() {
    let mut screen = editable();
    assert!(screen.text().contains("Editar respuesta"));
    assert!(!screen.text().contains("Guardar edición"));

    assert!(screen.click("Editar respuesta"));
    let commands = screen.take_commands();
    assert!(
        matches!(commands.as_slice(), [Command::GetResponse(key)] if key == KEY),
        "{commands:?}"
    );
    assert!(screen.drafts.response.is_some());
    screen.frame(Vec::new());
    let text = screen.text();
    for expected in [
        "Estado HTTP:",
        // The captions of the screen are drawn in capitals.
        "CABECERAS (UNA POR LÍNEA, «NOMBRE: VALOR»)",
        "CUERPO",
        "Guardar edición",
        "Cancelar",
    ] {
        assert!(text.contains(expected), "{expected:?} missing in:\n{text}");
    }
    assert!(
        !text.contains("Descartar edición vigente"),
        "there is no edition to discard"
    );
}

#[test]
fn an_answer_the_proxy_gave_alone_cannot_be_edited_and_says_why() {
    let mut screen = Screen::new(exchange_of(None, &[], b"no target"));
    let text = screen.text();
    assert!(
        text.contains("Esta respuesta la dio el proxy sin procesar la petición"),
        "{text}"
    );
    screen.click("Editar respuesta");
    assert!(screen.take_commands().is_empty(), "the button is disabled");
    assert!(screen.drafts.response.is_none());
}

#[test]
fn saving_a_valid_draft_sends_the_edition_and_keeps_the_form_until_the_core_answers() {
    let mut screen = editable();
    open_form(&mut screen);
    screen.drafts.response.as_mut().unwrap().status = "201".into();

    assert!(screen.click("Guardar edición"));
    let commands = screen.take_commands();
    let [Command::SaveOverride { key, response }] = commands.as_slice() else {
        panic!("expected one SaveOverride, got {commands:?}");
    };
    assert_eq!(key, KEY);
    assert_eq!(response.response.status, 201);
    assert!(
        screen.drafts.response.is_some(),
        "closed only on confirmation"
    );
}

#[test]
fn saving_an_invalid_draft_shows_why_and_sends_nothing() {
    let mut screen = editable();
    open_form(&mut screen);
    screen.drafts.response.as_mut().unwrap().status = "700".into();

    assert!(screen.click("Guardar edición"));
    assert!(screen.take_commands().is_empty());
    screen.frame(Vec::new());
    assert!(
        screen
            .text()
            .contains("El estado debe ser un número entre 100 y 599"),
        "{}",
        screen.text()
    );
    assert_eq!(screen.drafts.response.as_ref().unwrap().status, "700");
}

#[test]
fn cancelling_a_clean_draft_closes_it_and_a_changed_one_asks_first() {
    let mut screen = editable();
    open_form(&mut screen);
    assert!(screen.click("Cancelar"));
    assert!(screen.drafts.response.is_none());

    open_form(&mut screen);
    screen.drafts.response.as_mut().unwrap().body.push(' ');
    assert!(screen.click("Cancelar"));
    assert!(screen.drafts.response.is_some(), "it asks first");
    assert!(
        screen
            .text()
            .contains("Hay cambios sin guardar. Si sigues, se perderán."),
        "{}",
        screen.text()
    );

    assert!(screen.click("Seguir editando"));
    assert!(screen.drafts.response.is_some());
    assert!(!screen.drafts.response.as_ref().unwrap().confirm_cancel);

    assert!(screen.click("Cancelar"));
    assert!(screen.click("Descartar y continuar"));
    assert!(screen.drafts.response.is_none());
}

#[test]
fn the_edition_in_force_can_be_discarded_from_the_form() {
    let mut screen = editable();
    let saved = edition(&screen, 418);
    screen.state.apply(Event::ResponseDetail {
        key: KEY.into(),
        recorded: None,
        edited: Some(Box::new(saved)),
    });
    open_form(&mut screen);
    let draft = screen.drafts.response.as_ref().unwrap();
    assert_eq!(draft.status, "418", "it starts from the edition");
    assert!(screen.text().contains("ya tiene una edición guardada"));

    assert!(screen.click("Descartar edición vigente"));
    let commands = screen.take_commands();
    assert!(
        matches!(commands.as_slice(), [Command::DiscardOverride(key)] if key == KEY),
        "{commands:?}"
    );
    assert!(screen.drafts.response.is_none());
}

#[test]
fn a_body_that_cannot_be_edited_is_shown_and_says_so() {
    let mut screen = Screen::new(exchange_of(Some(KEY), &[], &[0xff, 0xfe, 0x00]));
    open_form(&mut screen);
    assert!(
        screen
            .text()
            .contains("El cuerpo es binario: se conserva tal cual y no se puede editar aquí."),
        "{}",
        screen.text()
    );
}

#[test]
fn the_omitted_headers_are_announced_in_the_form() {
    let mut screen = Screen::new(exchange_of(
        Some(KEY),
        &[("content-type", "text/plain"), ("set-cookie", "sid=SECRET")],
        b"hi",
    ));
    open_form(&mut screen);
    let text = screen.text();
    assert!(
        text.contains("Se omite 1 cabecera que no se puede editar: set-cookie."),
        "{text}"
    );
}

// --- the JSON tools next to the body (FR-004, FR-005) ---

#[test]
fn the_json_tools_are_next_to_the_body_and_never_stop_saving() {
    let mut screen = editable();
    open_form(&mut screen);
    screen.frame(Vec::new());
    let text = screen.text();
    for expected in ["Dar formato", "Compactar", "JSON válido"] {
        assert!(text.contains(expected), "{expected:?} missing in:\n{text}");
    }

    // A comma that was lost: the notice says where, and saving still works.
    screen.drafts.response.as_mut().unwrap().body = "{\n  \"a\": 1\n  \"b\": 2\n}".into();
    screen.frame(Vec::new());
    assert!(
        screen.text().contains("JSON no válido: línea 3"),
        "{}",
        screen.text()
    );
    assert!(screen.click("Guardar edición"));
    let commands = screen.take_commands();
    assert!(
        matches!(commands.as_slice(), [Command::SaveOverride { .. }]),
        "{commands:?}"
    );
}

#[test]
fn compacting_and_formatting_rewrite_the_body_of_the_draft() {
    let mut screen = editable();
    open_form(&mut screen);
    screen.drafts.response.as_mut().unwrap().body = "{\n    \"a\":   [1,\n 2]\n}".into();
    screen.frame(Vec::new());

    assert!(screen.click("Compactar"));
    assert_eq!(
        screen.drafts.response.as_ref().unwrap().body,
        r#"{"a":[1,2]}"#
    );
    assert!(screen.click("Dar formato"));
    assert_eq!(
        screen.drafts.response.as_ref().unwrap().body,
        "{\n  \"a\": [\n    1,\n    2\n  ]\n}"
    );
}

#[test]
fn a_body_that_is_not_json_has_no_tools() {
    let mut screen = Screen::new(exchange_of(
        Some(KEY),
        &[("content-type", "text/plain")],
        b"hello",
    ));
    open_form(&mut screen);
    screen.frame(Vec::new());
    let text = screen.text();
    assert!(!text.contains("Dar formato"), "{text}");
    assert!(!text.contains("JSON válido"), "{text}");
}

#[test]
fn a_json_too_deep_to_indent_says_so_instead_of_doing_nothing() {
    let deep = format!("{}1{}", "[".repeat(8_000), "]".repeat(8_000));
    let mut screen = editable();
    open_form(&mut screen);
    screen.drafts.response.as_mut().unwrap().body = deep.clone();
    screen.frame(Vec::new());
    assert!(screen.text().contains("JSON válido"), "it is valid");
    assert!(!screen.text().contains("demasiado anidado"));

    assert!(screen.click("Dar formato"));
    assert_eq!(
        screen.drafts.response.as_ref().unwrap().body,
        deep,
        "the text is left as it was"
    );
    screen.frame(Vec::new());
    assert!(
        screen
            .text()
            .contains("No se puede dar sangría: el JSON está demasiado anidado"),
        "{}",
        &screen.text()[..screen.text().len().min(600)]
    );

    // Compacting has nothing to change here, so the notice stays; typing
    // makes it another text and the notice goes.
    assert!(screen.click("Compactar"));
    screen.frame(Vec::new());
    assert!(screen.text().contains("demasiado anidado"));
    screen.drafts.response.as_mut().unwrap().body = "[[1]]".into();
    screen.frame(Vec::new());
    assert!(!screen.text().contains("demasiado anidado"));
    assert!(screen.click("Dar formato"));
    assert_eq!(
        screen.drafts.response.as_ref().unwrap().body,
        "[\n  [\n    1\n  ]\n]"
    );
}
