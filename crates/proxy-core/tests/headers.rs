use hyper::header::{HeaderMap, HeaderValue};
use proxy_core::headers::{filter_response_headers, is_forbidden, request_has_credentials};

fn pairs(names: &[&str]) -> Vec<(String, String)> {
    names
        .iter()
        .map(|n| (n.to_string(), "v".to_string()))
        .collect()
}

#[test]
fn forbidden_headers_are_removed_case_insensitively() {
    let input = pairs(&[
        "Set-Cookie",
        "set-cookie2",
        "COOKIE",
        "Authorization",
        "Proxy-Authorization",
        "Content-Type",
    ]);
    let kept = filter_response_headers(input);
    assert_eq!(kept, vec![("Content-Type".to_string(), "v".to_string())]);
}

#[test]
fn hop_by_hop_headers_and_content_length_are_removed() {
    let input = pairs(&[
        "Connection",
        "Keep-Alive",
        "Transfer-Encoding",
        "Upgrade",
        "Content-Length",
        "X-Custom",
    ]);
    let kept = filter_response_headers(input);
    assert_eq!(kept, vec![("X-Custom".to_string(), "v".to_string())]);
}

#[test]
fn is_forbidden_matches_exactly_the_session_secrets() {
    assert!(is_forbidden("cookie"));
    assert!(is_forbidden("Set-Cookie"));
    assert!(is_forbidden("AUTHORIZATION"));
    assert!(is_forbidden("proxy-authorization"));
    assert!(!is_forbidden("content-type"));
    assert!(!is_forbidden("x-api-key-id"));
}

#[test]
fn request_credentials_are_detected() {
    let mut headers = HeaderMap::new();
    assert!(!request_has_credentials(&headers));
    headers.insert("accept", HeaderValue::from_static("*/*"));
    assert!(!request_has_credentials(&headers));
    headers.insert("authorization", HeaderValue::from_static("Bearer x"));
    assert!(request_has_credentials(&headers));

    let mut cookies = HeaderMap::new();
    cookies.insert("cookie", HeaderValue::from_static("a=b"));
    assert!(request_has_credentials(&cookies));
}
