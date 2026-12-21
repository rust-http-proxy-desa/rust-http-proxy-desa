use proxy_core::key::RequestKey;

#[test]
fn same_input_gives_same_key() {
    let a = RequestKey::compute("GET", "http://example.com/a?x=1", b"");
    let b = RequestKey::compute("GET", "http://example.com/a?x=1", b"");
    assert_eq!(a, b);
    assert_eq!(a.as_str().len(), 64);
}

#[test]
fn method_url_or_body_change_the_key() {
    let base = RequestKey::compute("GET", "http://example.com/a?x=1", b"");
    assert_ne!(
        base,
        RequestKey::compute("POST", "http://example.com/a?x=1", b"")
    );
    assert_ne!(
        base,
        RequestKey::compute("GET", "http://example.com/a?x=2", b"")
    );
    assert_ne!(
        base,
        RequestKey::compute("GET", "http://example.com/b?x=1", b"")
    );
    assert_ne!(
        base,
        RequestKey::compute("GET", "http://example.com/a?x=1", b"body")
    );
}

#[test]
fn scheme_and_host_are_case_insensitive_but_path_is_not() {
    let a = RequestKey::compute("GET", "HTTP://Example.COM/Path", b"");
    let b = RequestKey::compute("GET", "http://example.com/Path", b"");
    let c = RequestKey::compute("GET", "http://example.com/path", b"");
    assert_eq!(a, b);
    assert_ne!(b, c);
}

#[test]
fn query_parameter_order_matters() {
    let a = RequestKey::compute("GET", "http://example.com/?a=1&b=2", b"");
    let b = RequestKey::compute("GET", "http://example.com/?b=2&a=1", b"");
    assert_ne!(a, b);
}

#[test]
fn parse_accepts_only_64_lowercase_hex_characters() {
    let key = RequestKey::compute("GET", "http://example.com/", b"");
    assert_eq!(RequestKey::parse(key.as_str()), Some(key));
    assert!(RequestKey::parse("abc").is_none());
    assert!(RequestKey::parse(&"G".repeat(64)).is_none());
    assert!(RequestKey::parse(&"A".repeat(64)).is_none());
    assert!(RequestKey::parse("../../etc/passwd").is_none());
}

#[test]
fn a_key_from_the_body_hash_is_the_same_as_computing_it() {
    use proxy_core::key::sha256_hex;
    for (method, url, body) in [
        ("GET", "http://example.com/a?x=1", &b""[..]),
        ("POST", "http://example.com/a", &b"{\"qty\":1}"[..]),
        ("post", "http://Example.COM/a", &b"x"[..]),
    ] {
        assert_eq!(
            RequestKey::from_body_hash(method, url, &sha256_hex(body)),
            RequestKey::compute(method, url, body),
            "{method} {url}"
        );
    }
}
