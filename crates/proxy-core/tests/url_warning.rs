use proxy_core::secrets::url_looks_secret;

#[test]
fn secret_looking_parameters_are_detected() {
    for url in [
        "http://h/a?api_key=abc123",
        "http://h/a?token=1",
        "http://h/a?ACCESS_TOKEN=x",
        "http://h/a?apiKey=1",
        "http://h/a?page=1&password=2",
        "http://h/a?secret=s",
        "http://h/a?key=k",
        "http://h/a?auth=1",
        "http://h/a?X-Amz-Signature=abc",
        "http://h/a?sig=abc",
        "http://h/a?client_secret=abc",
        "http://user:pass@h/a",
    ] {
        assert!(url_looks_secret(url), "{url} should be flagged");
    }
}

#[test]
fn ordinary_parameters_are_not_flagged() {
    for url in [
        "http://h/a",
        "http://h/a?page=2&q=rust",
        "http://h/a?monkey=1",
        "http://h/a?keyword=1",
        "http://h/a?author=ann",
        "http://h/token?page=1",
        "http://h/a#token=1",
        "http://h/a?sort=desc&limit=10",
    ] {
        assert!(!url_looks_secret(url), "{url} should not be flagged");
    }
}
