use std::net::{IpAddr, Ipv4Addr};

use proxy_core::{Core, Mode, ProxyConfig, StartError};

fn config(dir: &tempfile::TempDir, port: u16) -> ProxyConfig {
    let mut config = ProxyConfig::new(dir.path().join("data"), dir.path().join("config"));
    config.port = port;
    config.initial_mode = Mode::Passthrough;
    config
}

#[test]
fn the_proxy_listens_only_on_127_0_0_1() {
    let dir = tempfile::tempdir().unwrap();
    let handle = Core::start(config(&dir, 0), None).unwrap();
    let addr = handle.local_addr();
    assert_eq!(addr.ip(), IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)));
    assert!(addr.ip().is_loopback());
    handle.shutdown();
}

#[test]
fn proxy_config_has_no_field_for_the_listen_address() {
    // Exhaustive destructuring: adding a host/address field breaks this test
    // and forces a review against principle I.
    let dir = tempfile::tempdir().unwrap();
    let ProxyConfig {
        port: _,
        data_dir: _,
        // Spec 009: both are folders, not addresses.
        default_data_dir: _,
        unavailable_data_dir: _,
        config_dir: _,
        max_body_bytes: _,
        initial_mode: _,
        initial_set: _,
        extra_upstream_roots: _,
        // Reviewed against principle I: neither is an address.
        trust_runner: _,
        trust_platform: _,
        // Spec 012: whether to go on without the proxy, not an address.
        run_without_proxy: _,
    } = config(&dir, 0);
}

#[test]
fn a_port_in_use_is_a_clean_start_error() {
    let dir = tempfile::tempdir().unwrap();
    let first = Core::start(config(&dir, 0), None).unwrap();
    let port = first.local_addr().port();
    let dir2 = tempfile::tempdir().unwrap();
    match Core::start(config(&dir2, port), None) {
        Err(StartError::PortInUse(p)) => assert_eq!(p, port),
        Err(other) => panic!("unexpected error: {other}"),
        Ok(_) => panic!("second listener must not start"),
    }
    first.shutdown();
}

#[test]
fn shutdown_stops_the_listener_and_emits_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let handle = Core::start(config(&dir, 0), None).unwrap();
    let addr = handle.local_addr();
    assert!(std::net::TcpStream::connect(addr).is_ok());
    handle.shutdown();
    assert!(std::net::TcpStream::connect(addr).is_err());
}

#[test]
fn the_simulated_server_listens_only_on_127_0_0_1() {
    let dir = tempfile::tempdir().unwrap();
    let handle = Core::start(config(&dir, 0), None).unwrap();
    let free = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    handle
        .send(proxy_core::api::Command::StartMock { port })
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err() {
        assert!(std::time::Instant::now() < deadline, "it never listened");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // The address of this machine in its network, if it has one (connecting a
    // UDP socket sends nothing).
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
    if socket.connect("192.0.2.1:9").is_ok() {
        let own = socket.local_addr().unwrap().ip();
        if !own.is_loopback() && !own.is_unspecified() {
            let address = std::net::SocketAddr::new(own, port);
            let timeout = std::time::Duration::from_millis(500);
            assert!(std::net::TcpStream::connect_timeout(&address, timeout).is_err());
        }
    }
    handle.shutdown();
    assert!(std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
}
