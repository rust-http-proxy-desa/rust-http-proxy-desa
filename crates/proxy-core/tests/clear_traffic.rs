//! Forgetting the traffic kept in memory.

mod common;

use common::*;
use proxy_core::api::{Command, Event};
use proxy_core::Mode;

#[tokio::test]
async fn clearing_the_traffic_forgets_the_exchanges_and_keeps_what_is_saved() {
    let proxy = TestProxy::start(Mode::Record);
    let upstream = spawn_upstream().await;
    proxy
        .client()
        .get(upstream.url("/json"))
        .send()
        .await
        .unwrap();
    let id = next_entry(&proxy).id;

    proxy.handle.send(Command::ClearTraffic).unwrap();
    proxy.wait_for(|e| matches!(e, Event::TrafficCleared));
    proxy.handle.send(Command::GetExchange(id)).unwrap();
    proxy.wait_for(|e| matches!(e, Event::ExchangeDetail { exchange: None, .. }));
    proxy.handle.send(Command::ListResponses).unwrap();
    proxy.wait_for(|e| matches!(e, Event::ResponsesListed(list) if list.len() == 1));
}
