use hyper::header::{HeaderMap, HeaderValue};
use proxy_core::headers::{
    filter_response_headers, is_forbidden, is_internal, request_has_credentials, without_encoding,
};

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

#[test]
fn the_cache_marker_is_internal_to_the_proxy() {
    assert!(is_internal("X-Proxy-Cache"));
    assert!(is_internal("x-proxy-cache"));
    assert!(!is_internal("x-proxy-cache-extra"));
    assert!(!is_internal("etag"));
}

#[test]
fn without_encoding_drops_only_the_content_encoding() {
    let input = vec![
        ("Content-Type".to_string(), "application/json".to_string()),
        ("Content-ENCODING".to_string(), "gzip".to_string()),
        ("Content-Length".to_string(), "10".to_string()),
        ("content-encoding".to_string(), "br".to_string()),
        ("ETag".to_string(), "\"x\"".to_string()),
    ];
    assert_eq!(
        without_encoding(input),
        vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Content-Length".to_string(), "10".to_string()),
            ("ETag".to_string(), "\"x\"".to_string()),
        ]
    );
    assert!(without_encoding(Vec::<(String, String)>::new()).is_empty());
}
