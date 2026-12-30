//! Rules of the simulated endpoints (specs/012-mock-backend, data-model.md).

use proxy_core::mock::{
    find, normalize_path, same_id, sort, suggested_path, validate_port, MockEndpoint, MockError,
    MockId, MockMethod, MockPortError, PathProblem,
};

fn endpoint(method: MockMethod, path: &str) -> MockEndpoint {
    MockEndpoint {
        method,
        path: path.to_string(),
        status: 200,
        body: path.to_string(),
    }
}

fn get(path: &str) -> MockEndpoint {
    endpoint(MockMethod::Get, path)
}

fn found<'a>(list: &'a [MockEndpoint], method: &str, path: &str) -> Option<&'a str> {
    find(list, method, path).map(|e| e.path.as_str())
}

#[test]
fn a_path_must_be_well_formed() {
    for (path, problem) in [
        ("", PathProblem::NoLeadingSlash),
        ("usuarios", PathProblem::NoLeadingSlash),
        ("/con espacio", PathProblem::BadCharacter),
        ("/a\tb", PathProblem::BadCharacter),
        ("/a?b=1", PathProblem::BadCharacter),
        ("/a#b", PathProblem::BadCharacter),
        ("//a", PathProblem::EmptySegment),
        ("/a//b", PathProblem::EmptySegment),
        ("/a//", PathProblem::EmptySegment),
        ("/a/:", PathProblem::UnnamedParameter),
    ] {
        assert_eq!(normalize_path(path), Err(problem), "{path:?}");
    }
    assert_eq!(normalize_path("/a/").as_deref(), Ok("/a"));
    assert_eq!(normalize_path("/").as_deref(), Ok("/"));
    assert_eq!(normalize_path("/u/:id").as_deref(), Ok("/u/:id"));
}

#[test]
fn the_status_is_between_200_and_599() {
    for (status, ok) in [(199, false), (200, true), (599, true), (600, false)] {
        let mut e = get("/a");
        e.status = status;
        assert_eq!(e.normalized().is_ok(), ok, "{status}");
    }
    let mut e = get("/a");
    e.status = 100;
    assert_eq!(e.normalized(), Err(MockError::StatusInvalid));
}

fn id(method: MockMethod, path: &str) -> MockId {
    MockId {
        method,
        path: path.to_string(),
    }
}

#[test]
fn the_identity_is_the_method_and_the_shape_of_the_path() {
    let get = MockMethod::Get;
    assert!(same_id(&id(get, "/u/:id"), &id(get, "/u/:nombre")));
    assert!(!same_id(&id(get, "/Usuarios"), &id(get, "/usuarios")));
    assert!(!same_id(&id(get, "/a"), &id(MockMethod::Post, "/a")));
}

#[test]
fn the_list_is_sorted_by_path_and_then_by_method() {
    let mut list = vec![
        endpoint(MockMethod::Delete, "/b"),
        endpoint(MockMethod::Patch, "/a"),
        endpoint(MockMethod::Put, "/a"),
        endpoint(MockMethod::Post, "/a"),
        get("/a"),
    ];
    sort(&mut list);
    let shown: Vec<_> = list
        .iter()
        .map(|e| format!("{} {}", e.method.as_str(), e.path))
        .collect();
    assert_eq!(
        shown,
        ["GET /a", "POST /a", "PUT /a", "PATCH /a", "DELETE /b"]
    );
}

#[test]
fn a_request_finds_the_endpoint_of_its_method_and_path() {
    let list = [get("/usuarios"), get("/años"), get("/")];
    assert_eq!(found(&list, "GET", "/usuarios/"), Some("/usuarios"));
    assert_eq!(found(&list, "GET", "/a%C3%B1os"), Some("/años"));
    assert_eq!(found(&list, "GET", "/"), Some("/"));
    assert_eq!(found(&list, "GET", "/Usuarios"), None);
    assert_eq!(found(&list, "POST", "/usuarios"), None);
    assert_eq!(found(&list, "HEAD", "/usuarios"), None);
    assert_eq!(found(&list, "GET", "//usuarios"), None);
}

#[test]
fn a_parameter_takes_exactly_one_segment() {
    let list = [get("/usuarios/:id"), get("/a/:x/b/:y")];
    for path in ["/usuarios/1", "/usuarios/abc", "/usuarios/a%2Fb"] {
        assert_eq!(found(&list, "GET", path), Some("/usuarios/:id"), "{path}");
    }
    for path in ["/usuarios", "/usuarios/", "/usuarios/1/pedidos"] {
        assert_eq!(found(&list, "GET", path), None, "{path}");
    }
    assert_eq!(found(&list, "GET", "/a/1/b/2"), Some("/a/:x/b/:y"));
}

#[test]
fn the_first_fixed_segment_wins_whatever_the_order() {
    let mut list = vec![get("/a/:x/c"), get("/a/b/:y")];
    assert_eq!(found(&list, "GET", "/a/b/c"), Some("/a/b/:y"));
    list.reverse();
    assert_eq!(found(&list, "GET", "/a/b/c"), Some("/a/b/:y"));
}

#[test]
fn a_port_must_be_in_range_and_not_the_proxys() {
    assert_eq!(validate_port(1023, None), Err(MockPortError::OutOfRange));
    assert_eq!(validate_port(1024, None), Ok(()));
    assert_eq!(validate_port(65535, None), Ok(()));
    assert_eq!(
        validate_port(8080, Some(8080)),
        Err(MockPortError::UsedByProxy)
    );
}

#[test]
fn the_path_suggested_from_a_request_is_decoded_and_has_no_query() {
    assert_eq!(suggested_path("/a%C3%B1os?x=1"), "/años");
    assert_eq!(suggested_path("/a%20b"), "/a%20b");
    assert_eq!(suggested_path("/a/"), "/a");
}
