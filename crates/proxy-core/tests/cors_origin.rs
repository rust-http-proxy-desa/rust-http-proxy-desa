//! Which `Origin` counts as local (specs/002-upstream-targets, FR-014).

use hyper::header::{HeaderMap, HeaderValue};
use proxy_core::cors::LocalOrigin;

fn origin(value: &str) -> Option<String> {
    let mut headers = HeaderMap::new();
    headers.insert("origin", HeaderValue::from_str(value).unwrap());
    LocalOrigin::parse(&headers).map(|o| o.to_string())
}

#[test]
fn local_origins_are_accepted_and_serialized_canonically() {
    assert_eq!(
        origin("http://localhost:5173").as_deref(),
        Some("http://localhost:5173")
    );
    assert_eq!(
        origin("https://127.0.0.1").as_deref(),
        Some("https://127.0.0.1")
    );
    assert_eq!(
        origin("http://[::1]:3000").as_deref(),
        Some("http://[::1]:3000")
    );
    assert_eq!(
        origin("http://localhost").as_deref(),
        Some("http://localhost")
    );
}

#[test]
fn any_port_is_accepted() {
    for port in [1, 80, 5173, 8080, 65535] {
        let value = format!("http://localhost:{port}");
        let expected = if port == 80 {
            "http://localhost".to_string()
        } else {
            value.clone()
        };
        assert_eq!(origin(&value), Some(expected), "{value}");
    }
}

#[test]
fn the_case_of_the_host_does_not_matter() {
    assert_eq!(
        origin("http://LOCALHOST:5173").as_deref(),
        Some("http://localhost:5173")
    );
}

#[test]
fn origins_from_the_internet_are_rejected() {
    assert_eq!(origin("https://otro.com"), None);
    assert_eq!(origin("https://example.com:5173"), None);
}

#[test]
fn look_alike_hosts_are_rejected() {
    assert_eq!(origin("http://localhost.evil.com"), None);
    assert_eq!(origin("http://127.0.0.1.evil.com"), None);
    assert_eq!(origin("http://evil-localhost"), None);
    assert_eq!(origin("http://notlocalhost:3000"), None);
    assert_eq!(origin("http://127.0.0.2"), None);
    assert_eq!(origin("http://0.0.0.0:3000"), None);
}

#[test]
fn an_origin_with_anything_beyond_scheme_host_and_port_is_rejected() {
    assert_eq!(origin("http://localhost:5173/ruta"), None);
    assert_eq!(origin("http://localhost:5173/"), None);
    assert_eq!(origin("http://usuario@localhost"), None);
    assert_eq!(origin("http://usuario:clave@localhost:3000"), None);
    assert_eq!(origin("http://localhost:5173?x=1"), None);
    assert_eq!(origin("http://localhost:5173#top"), None);
}

#[test]
fn other_schemes_and_junk_are_rejected() {
    assert_eq!(origin("null"), None);
    assert_eq!(origin("ftp://localhost"), None);
    assert_eq!(origin("file://localhost"), None);
    assert_eq!(origin("localhost:5173"), None);
    assert_eq!(origin(""), None);
    assert_eq!(origin("not an origin"), None);
}

#[test]
fn a_missing_origin_is_not_local() {
    assert!(LocalOrigin::parse(&HeaderMap::new()).is_none());
}

#[test]
fn two_origin_headers_are_not_trusted() {
    let mut headers = HeaderMap::new();
    headers.append("origin", HeaderValue::from_static("http://localhost:5173"));
    headers.append("origin", HeaderValue::from_static("http://localhost:3000"));
    assert!(LocalOrigin::parse(&headers).is_none());
}
