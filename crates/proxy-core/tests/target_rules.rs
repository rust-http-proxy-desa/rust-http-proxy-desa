//! Rules of a target: normalization, validation and resolution
//! (specs/002-upstream-targets, data-model.md and contracts/proxy-behavior.md).

use proxy_core::targets::{points_to_own_proxy, resolve, Target, TargetError};

fn target(prefix: &str, address: &str) -> Target {
    Target {
        prefix: prefix.to_string(),
        address: address.to_string(),
        verify_tls: true,
    }
}

fn normalized(prefix: &str, address: &str) -> Target {
    target(prefix, address)
        .normalize(None)
        .unwrap_or_else(|e| panic!("`{prefix}` -> `{address}` should be valid: {e}"))
}

fn rejected(prefix: &str, address: &str) -> TargetError {
    target(prefix, address)
        .normalize(None)
        .expect_err("should be rejected")
}

// ---- normalization -------------------------------------------------------

#[test]
fn the_scheme_and_host_of_an_address_are_lower_cased() {
    assert_eq!(
        normalized("/", "HTTPS://API.Ejemplo.COM/Users").address,
        "https://api.ejemplo.com/Users"
    );
}

#[test]
fn the_default_port_of_each_scheme_is_removed() {
    assert_eq!(
        normalized("/", "https://api.ejemplo.com:443").address,
        "https://api.ejemplo.com"
    );
    assert_eq!(normalized("/", "http://host:80/a").address, "http://host/a");
}

#[test]
fn a_port_that_is_not_the_default_is_kept() {
    assert_eq!(
        normalized("/", "http://host:8080").address,
        "http://host:8080"
    );
    assert_eq!(
        normalized("/", "https://host:80").address,
        "https://host:80"
    );
}

#[test]
fn the_trailing_slash_of_an_address_is_removed() {
    assert_eq!(normalized("/", "https://host/").address, "https://host");
    assert_eq!(
        normalized("/", "https://host/api/v2/").address,
        "https://host/api/v2"
    );
}

#[test]
fn an_ipv6_address_keeps_its_brackets() {
    assert_eq!(
        normalized("/", "http://[::1]:5000/").address,
        "http://[::1]:5000"
    );
}

#[test]
fn the_trailing_slash_of_a_prefix_is_removed_except_for_the_root() {
    assert_eq!(normalized("/api/", "https://h").prefix, "/api");
    assert_eq!(normalized("/api/v2/", "https://h").prefix, "/api/v2");
    assert_eq!(normalized("/", "https://h").prefix, "/");
}

#[test]
fn verify_tls_is_forced_to_true_for_http_addresses() {
    let mut t = target("/", "http://host");
    t.verify_tls = false;
    assert!(t.normalize(None).unwrap().verify_tls);
}

#[test]
fn verify_tls_false_is_kept_for_https_addresses() {
    let mut t = target("/", "https://host");
    t.verify_tls = false;
    assert!(!t.normalize(None).unwrap().verify_tls);
}

#[test]
fn normalizing_twice_changes_nothing() {
    let once = normalized("/api/", "HTTPS://Host:443/a/");
    assert_eq!(once.normalize(None).unwrap(), once);
}

#[test]
fn a_target_deserializes_with_the_safe_defaults() {
    let t: Target = serde_json::from_str(r#"{"address":"https://h"}"#).unwrap();
    assert_eq!(t.prefix, "/");
    assert!(t.verify_tls);
}

// ---- validation: address -------------------------------------------------

#[test]
fn an_address_that_cannot_be_read_is_invalid() {
    assert_eq!(rejected("/", "not an address"), TargetError::AddressInvalid);
    assert_eq!(rejected("/", "/just/a/path"), TargetError::AddressInvalid);
    assert_eq!(rejected("/", ""), TargetError::AddressInvalid);
}

#[test]
fn only_http_and_https_are_accepted() {
    assert_eq!(rejected("/", "ftp://host"), TargetError::AddressNotHttp);
    assert_eq!(
        rejected("/", "file:///etc/passwd"),
        TargetError::AddressNotHttp
    );
    // A common slip: forgetting the scheme turns `localhost` into the scheme.
    assert_eq!(rejected("/", "localhost:5001"), TargetError::AddressNotHttp);
}

#[test]
fn an_address_without_a_host_is_rejected() {
    assert_eq!(rejected("/", "http://"), TargetError::AddressNoHost);
    assert_eq!(rejected("/", "https://:8080"), TargetError::AddressNoHost);
}

#[test]
fn an_address_with_a_user_or_password_is_rejected() {
    assert_eq!(
        rejected("/", "https://user:secret@host"),
        TargetError::AddressHasCredentials
    );
    assert_eq!(
        rejected("/", "https://user@host"),
        TargetError::AddressHasCredentials
    );
}

#[test]
fn an_address_with_a_query_or_a_fragment_is_rejected() {
    assert_eq!(
        rejected("/", "https://host?a=1"),
        TargetError::AddressHasQueryOrFragment
    );
    assert_eq!(
        rejected("/", "https://host/api?"),
        TargetError::AddressHasQueryOrFragment
    );
    assert_eq!(
        rejected("/", "https://host/api#top"),
        TargetError::AddressHasQueryOrFragment
    );
}

// ---- validation: the address must not point to the proxy itself ---------

fn points_to_proxy(address: &str, own_port: u16) -> bool {
    matches!(
        target("/", address).normalize(Some(own_port)),
        Err(TargetError::AddressPointsToProxy)
    )
}

#[test]
fn loopback_hosts_on_the_listening_port_are_rejected() {
    assert!(points_to_proxy("http://127.0.0.1:8080", 8080));
    assert!(points_to_proxy("http://localhost:8080/api", 8080));
    assert!(points_to_proxy("http://LOCALHOST:8080", 8080));
    assert!(points_to_proxy("http://[::1]:8080", 8080));
    assert!(points_to_proxy("http://127.0.0.2:8080", 8080));
}

#[test]
fn the_unspecified_address_counts_as_the_proxy_itself() {
    assert!(points_to_proxy("http://0.0.0.0:8080", 8080));
}

#[test]
fn the_scheme_does_not_change_which_port_is_meant() {
    assert!(points_to_proxy("https://127.0.0.1:8080", 8080));
}

#[test]
fn the_default_port_of_the_scheme_is_the_effective_port() {
    assert!(points_to_proxy("http://127.0.0.1", 80));
    assert!(points_to_proxy("https://localhost", 443));
    assert!(!points_to_proxy("http://127.0.0.1", 8080));
}

#[test]
fn a_loopback_host_on_another_port_is_a_valid_target() {
    assert!(!points_to_proxy("http://127.0.0.1:9000", 8080));
    assert!(!points_to_proxy("https://localhost:5001", 8080));
}

#[test]
fn a_remote_host_on_the_listening_port_is_a_valid_target() {
    assert!(!points_to_proxy("https://api.ejemplo.com:8080", 8080));
}

#[test]
fn the_self_check_is_skipped_when_the_port_is_unknown() {
    assert!(target("/", "http://127.0.0.1:8080").normalize(None).is_ok());
}

#[test]
fn points_to_own_proxy_reads_a_composed_url() {
    assert!(points_to_own_proxy("http://127.0.0.1:8080/users?x=1", 8080));
    assert!(points_to_own_proxy("http://localhost:8080/", 8080));
    assert!(!points_to_own_proxy("http://127.0.0.1:9000/users", 8080));
    assert!(!points_to_own_proxy("https://api.ejemplo.com/users", 8080));
    assert!(!points_to_own_proxy("not a url", 8080));
}

// ---- validation: prefix --------------------------------------------------

#[test]
fn a_prefix_must_start_with_a_slash() {
    assert_eq!(rejected("api", "https://h"), TargetError::PrefixInvalid);
    assert_eq!(rejected("", "https://h"), TargetError::PrefixInvalid);
}

#[test]
fn a_prefix_cannot_contain_spaces_query_fragment_or_double_slashes() {
    assert_eq!(rejected("/a b", "https://h"), TargetError::PrefixInvalid);
    assert_eq!(rejected("/a?x=1", "https://h"), TargetError::PrefixInvalid);
    assert_eq!(rejected("/a#x", "https://h"), TargetError::PrefixInvalid);
    assert_eq!(rejected("/a//b", "https://h"), TargetError::PrefixInvalid);
    assert_eq!(rejected("//", "https://h"), TargetError::PrefixInvalid);
    assert_eq!(rejected("/a\tb", "https://h"), TargetError::PrefixInvalid);
}

#[test]
fn an_invalid_address_is_reported_before_an_invalid_prefix() {
    assert_eq!(rejected("api", "ftp://h"), TargetError::AddressNotHttp);
}

#[test]
fn errors_have_a_readable_english_message() {
    for error in [
        TargetError::AddressInvalid,
        TargetError::AddressNotHttp,
        TargetError::AddressNoHost,
        TargetError::AddressHasCredentials,
        TargetError::AddressHasQueryOrFragment,
        TargetError::AddressPointsToProxy,
        TargetError::PrefixInvalid,
        TargetError::PrefixDuplicated("/api".to_string()),
        TargetError::NotFound("/api".to_string()),
    ] {
        assert!(!error.to_string().is_empty(), "{error:?}");
    }
}

// ---- resolution (US1): composing the real address ------------------------

/// A target already in canonical form.
fn canonical(prefix: &str, address: &str) -> Target {
    normalized(prefix, address)
}

fn url_for(targets: &[Target], path_and_query: &str) -> Option<String> {
    resolve(targets, path_and_query).map(|r| r.url)
}

#[test]
fn the_prefix_is_replaced_by_the_address_of_the_target() {
    let targets = [canonical("/api", "https://api.ejemplo.com")];
    assert_eq!(
        url_for(&targets, "/api/users?page=2").as_deref(),
        Some("https://api.ejemplo.com/users?page=2")
    );
}

#[test]
fn a_path_equal_to_the_prefix_gets_a_root_path() {
    let targets = [canonical("/api", "https://api.ejemplo.com")];
    assert_eq!(
        url_for(&targets, "/api").as_deref(),
        Some("https://api.ejemplo.com/")
    );
    assert_eq!(
        url_for(&targets, "/api/").as_deref(),
        Some("https://api.ejemplo.com/")
    );
}

#[test]
fn the_base_path_of_the_address_goes_before_the_rest_of_the_path() {
    let targets = [canonical("/", "https://ejemplo.com/api/v2")];
    assert_eq!(
        url_for(&targets, "/users").as_deref(),
        Some("https://ejemplo.com/api/v2/users")
    );
    assert_eq!(
        url_for(&targets, "/").as_deref(),
        Some("https://ejemplo.com/api/v2/")
    );
}

#[test]
fn a_path_equal_to_the_prefix_keeps_the_base_path_as_is() {
    let targets = [canonical("/auth", "https://auth.ejemplo.com/v2")];
    assert_eq!(
        url_for(&targets, "/auth?x=1").as_deref(),
        Some("https://auth.ejemplo.com/v2?x=1")
    );
}

#[test]
fn the_query_is_appended_exactly_as_received() {
    let targets = [canonical("/", "https://h.example")];
    assert_eq!(
        url_for(&targets, "/x?b=2&a=1&a=%20z").as_deref(),
        Some("https://h.example/x?b=2&a=1&a=%20z")
    );
    assert_eq!(
        url_for(&targets, "/x?").as_deref(),
        Some("https://h.example/x?")
    );
}

#[test]
fn a_query_on_an_empty_path_follows_the_root_slash() {
    let targets = [canonical("/api", "https://api.ejemplo.com")];
    assert_eq!(
        url_for(&targets, "/api?x=1").as_deref(),
        Some("https://api.ejemplo.com/?x=1")
    );
}

#[test]
fn the_composed_address_never_has_a_doubled_or_missing_slash() {
    for address in ["https://h.example/base", "https://h.example/base/"] {
        for prefix in ["/", "/p", "/p/"] {
            let targets = [canonical(prefix, address)];
            let path = if prefix == "/" { "/x" } else { "/p/x" };
            assert_eq!(
                url_for(&targets, path).as_deref(),
                Some("https://h.example/base/x"),
                "{prefix} -> {address}"
            );
        }
    }
}

#[test]
fn a_prefix_only_matches_whole_path_segments() {
    let only_api = [canonical("/api", "https://api.ejemplo.com")];
    assert_eq!(url_for(&only_api, "/apiv2/x"), None);
    assert_eq!(url_for(&only_api, "/ap"), None);
    let with_root = [
        canonical("/", "https://ejemplo.com/api/v2"),
        canonical("/api", "https://api.ejemplo.com"),
    ];
    assert_eq!(
        url_for(&with_root, "/apiv2/x").as_deref(),
        Some("https://ejemplo.com/api/v2/apiv2/x")
    );
}

#[test]
fn prefixes_distinguish_upper_and_lower_case() {
    let targets = [canonical("/api", "https://api.ejemplo.com")];
    assert_eq!(url_for(&targets, "/API/users"), None);
}

#[test]
fn the_path_is_not_normalized() {
    let targets = [canonical("/api", "https://api.ejemplo.com")];
    assert_eq!(
        url_for(&targets, "/api/../admin").as_deref(),
        Some("https://api.ejemplo.com/../admin")
    );
}

#[test]
fn no_target_means_no_resolution() {
    assert_eq!(url_for(&[], "/anything"), None);
}

#[test]
fn the_certificate_option_of_the_target_is_carried_over() {
    let mut insecure = target("/", "https://localhost:5001");
    insecure.verify_tls = false;
    let insecure = insecure.normalize(None).unwrap();
    assert!(!resolve(&[insecure], "/x").unwrap().verify_tls);
    let secure = canonical("/", "https://localhost:5001");
    assert!(resolve(&[secure], "/x").unwrap().verify_tls);
}

// ---- several targets (US2): the longest prefix wins ------------------------

fn several() -> Vec<Target> {
    vec![
        canonical("/", "https://root.example"),
        canonical("/api", "https://api.example"),
        canonical("/api/v2", "https://v2.example"),
    ]
}

#[test]
fn the_longest_matching_prefix_wins() {
    let targets = several();
    assert_eq!(
        url_for(&targets, "/api/v2/items").as_deref(),
        Some("https://v2.example/items")
    );
    assert_eq!(
        url_for(&targets, "/api/users").as_deref(),
        Some("https://api.example/users")
    );
}

#[test]
fn the_root_target_is_a_catch_all_with_the_lowest_priority() {
    let targets = several();
    assert_eq!(
        url_for(&targets, "/other/page").as_deref(),
        Some("https://root.example/other/page")
    );
    assert_eq!(
        url_for(&targets, "/apiv2/items").as_deref(),
        Some("https://root.example/apiv2/items")
    );
}

#[test]
fn without_a_root_target_an_uncovered_path_has_no_target() {
    let targets = [
        canonical("/api", "https://api.example"),
        canonical("/auth", "https://auth.example/v2"),
    ];
    assert_eq!(url_for(&targets, "/apiv2/items"), None);
    assert_eq!(url_for(&targets, "/authors"), None);
    assert_eq!(url_for(&targets, "/"), None);
    assert_eq!(
        url_for(&targets, "/auth/login").as_deref(),
        Some("https://auth.example/v2/login")
    );
}

#[test]
fn the_order_of_the_list_does_not_change_the_result() {
    let mut targets = several();
    let paths = ["/api/v2/items", "/api/users", "/api", "/api/v2", "/x", "/"];
    let expected: Vec<Option<String>> = paths.iter().map(|p| url_for(&targets, p)).collect();
    for _ in 0..targets.len() {
        targets.rotate_left(1);
        let got: Vec<Option<String>> = paths.iter().map(|p| url_for(&targets, p)).collect();
        assert_eq!(got, expected);
    }
    targets.reverse();
    let got: Vec<Option<String>> = paths.iter().map(|p| url_for(&targets, p)).collect();
    assert_eq!(got, expected);
}

#[test]
fn the_certificate_option_belongs_to_the_target_that_won() {
    let mut loose = target("/dev", "https://localhost:5001");
    loose.verify_tls = false;
    let targets = [
        canonical("/", "https://secure.example"),
        loose.normalize(None).unwrap(),
    ];
    assert!(!resolve(&targets, "/dev/x").unwrap().verify_tls);
    assert!(resolve(&targets, "/x").unwrap().verify_tls);
}

#[test]
fn a_longer_prefix_is_not_confused_by_a_different_case() {
    let targets = [
        canonical("/", "https://root.example"),
        canonical("/api", "https://api.example"),
    ];
    assert_eq!(
        url_for(&targets, "/API/x").as_deref(),
        Some("https://root.example/API/x")
    );
}
