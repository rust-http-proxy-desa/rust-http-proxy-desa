//! Several targets in the same set: each request goes to the target of its
//! prefix, and the longest prefix wins
//! (specs/002-upstream-targets, user story 2).

mod common;

use common::{spawn_upstream, targets_json, TestProxy};
use proxy_core::Mode;

#[tokio::test(flavor = "multi_thread")]
async fn each_prefix_reaches_its_own_server() {
    let a = spawn_upstream().await;
    let b = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets(
        "default",
        &targets_json(&[
            ("/api", &format!("http://{}", a.addr)),
            ("/auth", &format!("http://{}/v2", b.addr)),
        ]),
    );
    let client = proxy.plain_client();

    client
        .get(format!("{}/api/users", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(*a.last_uri.lock().unwrap(), "/users");
    assert_eq!((a.hits(), b.hits()), (1, 0));

    client
        .get(format!("{}/auth/login", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(*b.last_uri.lock().unwrap(), "/v2/login");
    assert_eq!((a.hits(), b.hits()), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_more_specific_prefix_takes_its_requests() {
    let general = spawn_upstream().await;
    let specific = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Passthrough);
    proxy.write_targets(
        "default",
        &targets_json(&[
            ("/api", &format!("http://{}", general.addr)),
            ("/api/v2", &format!("http://{}", specific.addr)),
        ]),
    );
    let client = proxy.plain_client();

    client
        .get(format!("{}/api/v2/items", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!(*specific.last_uri.lock().unwrap(), "/items");
    assert_eq!((general.hits(), specific.hits()), (0, 1));

    client
        .get(format!("{}/api/users", proxy.base_url()))
        .send()
        .await
        .unwrap();
    assert_eq!((general.hits(), specific.hits()), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_no_target_covers_gets_404_without_touching_the_network() {
    let a = spawn_upstream().await;
    let proxy = TestProxy::start(Mode::Record);
    proxy.write_targets(
        "default",
        &targets_json(&[("/api", &format!("http://{}", a.addr))]),
    );
    let client = proxy.plain_client();

    for path in ["/other", "/apiv2/items", "/"] {
        let response = client
            .get(format!("{}{path}", proxy.base_url()))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404, "{path}");
        assert_eq!(response.headers()["x-proxy-cache"], "NO-TARGET", "{path}");
    }
    assert_eq!(a.hits(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_relative_path_under_two_targets_is_stored_separately() {
    let a = spawn_upstream().await;
    let b = spawn_upstream().await;
    let mut a_up = a;
    let mut b_up = b;
    let proxy = TestProxy::start(Mode::Record);
    proxy.write_targets(
        "default",
        &targets_json(&[
            ("/one", &format!("http://{}", a_up.addr)),
            ("/two", &format!("http://{}", b_up.addr)),
        ]),
    );
    let client = proxy.plain_client();

    client
        .get(format!("{}/one/json", proxy.base_url()))
        .send()
        .await
        .unwrap();
    client
        .get(format!("{}/two/json", proxy.base_url()))
        .send()
        .await
        .unwrap();

    let stored: Vec<String> = proxy
        .stored_files()
        .into_iter()
        .filter(|(path, _)| path.components().any(|c| c.as_os_str() == "responses"))
        .map(|(_, text)| text)
        .collect();
    assert_eq!(stored.len(), 2, "two files, not one");
    let mut urls: Vec<String> = stored
        .iter()
        .map(|text| {
            let json: serde_json::Value = serde_json::from_str(text).unwrap();
            json["request"]["url"].as_str().unwrap().to_string()
        })
        .collect();
    urls.sort();
    let mut expected = vec![a_up.url("/json"), b_up.url("/json")];
    expected.sort();
    assert_eq!(urls, expected);

    // Replay serves each one from its own entry.
    a_up.stop().await;
    b_up.stop().await;
    proxy.set_mode(Mode::ReplayOnly);
    for path in ["/one/json", "/two/json"] {
        let replayed = client
            .get(format!("{}{path}", proxy.base_url()))
            .send()
            .await
            .unwrap();
        assert_eq!(replayed.status(), 200, "{path}");
        assert_eq!(replayed.headers()["x-proxy-cache"], "HIT", "{path}");
    }
}
