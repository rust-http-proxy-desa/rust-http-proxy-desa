//! The form that edits a request to send it again, drawn without a window and
//! driven with simulated clicks (FR-019 to FR-024).

mod common;

use bytes::Bytes;
use common::{exchange_of, Screen, KEY};
use proxy_core::api::{Command, Event};
use proxy_core::inspector::{Message, RETAINED_BODY_BYTES};
use proxy_core::resend::{ResendBody, ResendError};

/// An entry whose request has these headers and body.
fn screen_with_request(headers: &[(&str, &str)], body: &[u8]) -> Screen {
    let mut exchange = exchange_of(Some(KEY), &[], b"{}");
    exchange.method = "POST".into();
    exchange.url = "http://h/items".into();
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(n, v)| (n.to_string(), v.to_string()))
        .collect();
    exchange.request = Message::from_response(&headers, &Bytes::copy_from_slice(body));
    Screen::new(exchange)
}

fn json_request() -> Screen {
    screen_with_request(
        &[
            ("content-type", "application/json"),
            ("authorization", "Bearer topsecret"),
        ],
        br#"{"qty":1}"#,
    )
}

fn open_form(screen: &mut Screen) {
    screen.open_form_with("Editar y reenviar");
}

#[test]
fn the_button_opens_the_form_with_the_request_of_the_entry() {
    let mut screen = json_request();
    assert!(screen.text().contains("Editar y reenviar"));
    assert!(!screen.text().contains("Reenviar\n"));

    open_form(&mut screen);
    let text = screen.text();
    for expected in [
        "Método:",
        "Dirección:",
        "CABECERAS (UNA POR LÍNEA, «NOMBRE: VALOR»)",
        "CUERPO",
        "Reenviar",
        "Cancelar",
        "Se omite 1 cabecera con valor oculto por ser secreta: authorization.",
    ] {
        assert!(text.contains(expected), "{expected:?} missing in:\n{text}");
    }
    let draft = screen.drafts.request.as_ref().unwrap();
    assert_eq!(draft.method, "POST");
    assert_eq!(draft.url, "http://h/items");
    assert!(!text.contains("topsecret"));
}

#[test]
fn sending_a_valid_draft_sends_the_command_and_waits_for_the_result() {
    let mut screen = json_request();
    open_form(&mut screen);
    {
        let draft = screen.drafts.request.as_mut().unwrap();
        draft.body = r#"{"qty":2}"#.into();
        draft
            .headers
            .push_str("\nauthorization: Bearer typed-by-hand");
    }

    assert!(screen.click("Reenviar"));
    let commands = screen.take_commands();
    let [Command::Resend(request)] = commands.as_slice() else {
        panic!("expected one Resend, got {commands:?}");
    };
    assert_eq!(request.from, 7);
    assert_eq!(request.method, "POST");
    assert_eq!(request.url, "http://h/items");
    assert!(matches!(&request.body, ResendBody::Edited(text) if text == r#"{"qty":2}"#));
    assert!(request.headers.contains(&(
        "authorization".to_string(),
        "Bearer typed-by-hand".to_string()
    )));
    assert_eq!(screen.state.pending_resend, Some(7));
    assert!(
        screen.drafts.request.is_some(),
        "it stays open until the result"
    );

    screen.frame(Vec::new());
    assert!(screen.text().contains("Reenviando…"), "{}", screen.text());
    // A second click while it waits sends nothing.
    screen.click("Reenviando…");
    assert!(screen.take_commands().is_empty());
}

#[test]
fn a_malformed_header_shows_the_line_and_sends_nothing() {
    let mut screen = json_request();
    open_form(&mut screen);
    screen.drafts.request.as_mut().unwrap().headers = "x-a: 1\nbroken".into();

    assert!(screen.click("Reenviar"));
    assert!(screen.take_commands().is_empty());
    assert_eq!(screen.state.pending_resend, None);
    screen.frame(Vec::new());
    assert!(
        screen
            .text()
            .contains("Línea 2 sin «:» (usa «nombre: valor»)"),
        "{}",
        screen.text()
    );
}

#[test]
fn a_refusal_of_the_core_is_shown_in_the_open_form() {
    let mut screen = json_request();
    open_form(&mut screen);
    screen.click("Reenviar");
    screen.take_commands();

    screen.state.apply(Event::ResendRejected {
        error: ResendError::UrlNotHttp,
    });
    let events = screen.state.take_draft_events();
    let key = screen.state.inspected_key().map(str::to_string);
    let finished = screen.drafts.apply_events(events, key.as_deref());
    assert!(finished.is_empty());
    screen.frame(Vec::new());
    assert!(
        screen
            .text()
            .contains("La dirección debe empezar por http:// o https://"),
        "{}",
        screen.text()
    );
    assert!(screen.drafts.request.is_some(), "the text is kept");
    assert_eq!(screen.state.pending_resend, None, "it can be sent again");
    assert!(screen.text().contains("Reenviar"));
}

#[test]
fn cancelling_a_clean_draft_closes_it_and_a_changed_one_asks_first() {
    let mut screen = json_request();
    open_form(&mut screen);
    assert!(screen.click("Cancelar"));
    assert!(screen.drafts.request.is_none());

    open_form(&mut screen);
    screen
        .drafts
        .request
        .as_mut()
        .unwrap()
        .url
        .push_str("/more");
    assert!(screen.click("Cancelar"));
    assert!(screen.drafts.request.is_some(), "it asks first");
    assert!(screen
        .text()
        .contains("Hay cambios sin guardar. Si sigues, se perderán."));
    assert!(screen.click("Seguir editando"));
    assert!(screen.drafts.request.is_some());

    assert!(screen.click("Cancelar"));
    assert!(screen.click("Descartar y continuar"));
    assert!(screen.drafts.request.is_none());
}

#[test]
fn cancelling_while_waiting_forgets_the_result() {
    let mut screen = json_request();
    open_form(&mut screen);
    screen.click("Reenviar");
    screen.take_commands();
    assert_eq!(screen.state.pending_resend, Some(7));

    assert!(screen.click("Cancelar"));
    assert!(screen.drafts.request.is_none());
    assert_eq!(screen.state.pending_resend, None);
    // The result still arrives, only marked.
    screen.state.apply(Event::Resent { from: 7, id: 9 });
    assert!(screen.state.take_draft_events().is_empty());
    assert!(screen.state.resent.contains_key(&9));
}

#[test]
fn an_incomplete_request_cannot_be_edited_and_says_why() {
    let mut screen = screen_with_request(&[], &vec![b'x'; RETAINED_BODY_BYTES + 10]);
    let text = screen.text();
    assert!(text.contains("El cuerpo está incompleto"), "{text}");
    screen.click("Editar y reenviar");
    assert!(screen.drafts.request.is_none());
}

#[test]
fn the_result_of_a_resend_wears_a_mark() {
    let mut screen = json_request();
    assert!(!screen.text().contains("reenviada"));
    screen.state.resent.insert(7, 3);
    screen.frame(Vec::new());
    assert!(screen.text().contains("reenviada"), "{}", screen.text());
}

#[test]
fn a_body_that_cannot_be_edited_is_shown_and_sent_as_it_was() {
    let mut screen = screen_with_request(&[], &[0xff, 0xfe, 0x00]);
    open_form(&mut screen);
    assert!(screen
        .text()
        .contains("El cuerpo es binario: se conserva tal cual y no se puede editar aquí."));
    assert!(screen.click("Reenviar"));
    let commands = screen.take_commands();
    let [Command::Resend(request)] = commands.as_slice() else {
        panic!("expected one Resend, got {commands:?}");
    };
    assert!(
        matches!(&request.body, ResendBody::Original(bytes) if bytes[..] == [0xff, 0xfe, 0x00])
    );
}
