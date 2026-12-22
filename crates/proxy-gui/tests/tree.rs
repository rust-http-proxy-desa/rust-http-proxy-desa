//! How the lists group what they show by destination.

use proxy_gui::tree::{group_by_destination, group_title, split_address};

#[test]
fn an_address_splits_into_its_destination_and_its_route() {
    assert_eq!(
        split_address("http://127.0.0.1:19000/session"),
        ("http://127.0.0.1:19000", "/session")
    );
    assert_eq!(
        split_address("https://api.example.com/v1/users?page=2&sort=name"),
        ("https://api.example.com", "/v1/users?page=2&sort=name"),
        "the query is part of the route"
    );
}

#[test]
fn an_address_with_no_path_is_the_root_route() {
    assert_eq!(
        split_address("https://api.example.com"),
        ("https://api.example.com", "/")
    );
    assert_eq!(split_address("http://h:8080/"), ("http://h:8080", "/"));
}

#[test]
fn a_query_right_after_the_host_is_kept_as_the_route() {
    assert_eq!(split_address("http://h?x=1"), ("http://h", "?x=1"));
}

#[test]
fn text_that_is_not_an_address_is_its_own_destination() {
    assert_eq!(split_address("example.com:443"), ("example.com:443", "/"));
    assert_eq!(split_address(""), ("", "/"));
}

#[test]
fn the_same_server_on_another_port_or_scheme_is_another_destination() {
    let (a, _) = split_address("http://h/x");
    let (b, _) = split_address("http://h:81/x");
    let (c, _) = split_address("https://h/x");
    assert!(a != b && a != c && b != c, "{a} {b} {c}");
}

#[test]
fn groups_come_in_the_order_each_destination_first_appeared() {
    let items = [
        ("http://a/session", 1),
        ("http://b/users", 2),
        ("http://a/message", 3),
        ("http://c/", 4),
        ("http://b/orders", 5),
    ];
    let groups = group_by_destination(items);

    let shape: Vec<(&str, Vec<(&str, i32)>)> = groups
        .iter()
        .map(|g| (g.destination, g.items.clone()))
        .collect();
    assert_eq!(
        shape,
        vec![
            ("http://a", vec![("/session", 1), ("/message", 3)]),
            ("http://b", vec![("/users", 2), ("/orders", 5)]),
            ("http://c", vec![("/", 4)]),
        ]
    );
}

#[test]
fn nothing_to_group_is_no_group() {
    let groups = group_by_destination(Vec::<(&str, u8)>::new());
    assert!(groups.is_empty());
}

#[test]
fn a_relative_address_has_no_destination() {
    // What the proxy answers by itself, with no target for the path.
    assert_eq!(split_address("/nowhere?x=1"), ("", "/nowhere?x=1"));
    assert_eq!(group_title("", 3), "sin destino (3)");
    assert_eq!(group_title("http://a:9000", 2), "http://a:9000 (2)");
}
