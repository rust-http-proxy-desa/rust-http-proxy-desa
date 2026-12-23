//! The configuration snippets: exact text, structure and what they never say
//! (contracts/snippets.md).

use std::path::Path;

use proxy_core::snippets::{generate, Caveat, Shell, Snippet, Tool};
use proxy_core::tls::LocalCa;

const POSIX_PATH: &str = "/home/ana/it's mine/ca-cert.pem";
const WINDOWS_PATH: &str = r"C:\Users\Ana B\it's\ca-cert.pem";

fn texts(snippets: &[Snippet]) -> Vec<(Tool, &str, &[Caveat])> {
    snippets
        .iter()
        .map(|s| (s.tool, s.text.as_str(), s.caveats.as_slice()))
        .collect()
}

#[test]
fn posix_snippets_are_exactly_the_ones_of_the_contract() {
    let snippets = generate(Shell::Posix, Path::new(POSIX_PATH), 8080).unwrap();

    let node = "\
export NODE_EXTRA_CA_CERTS='/home/ana/it'\\''s mine/ca-cert.pem'
export NODE_USE_ENV_PROXY=1
export HTTPS_PROXY=http://127.0.0.1:8080
export HTTP_PROXY=http://127.0.0.1:8080
export NO_PROXY=localhost,127.0.0.1,::1";
    let curl = "curl --proxy http://127.0.0.1:8080 --cacert '/home/ana/it'\\''s mine/ca-cert.pem' https://example.com/";
    let python = "\
export REQUESTS_CA_BUNDLE='/home/ana/it'\\''s mine/ca-cert.pem'
export HTTPS_PROXY=http://127.0.0.1:8080
export HTTP_PROXY=http://127.0.0.1:8080
export NO_PROXY=localhost,127.0.0.1,::1";
    let variables = "\
export HTTPS_PROXY=http://127.0.0.1:8080
export HTTP_PROXY=http://127.0.0.1:8080
export NO_PROXY=localhost,127.0.0.1,::1";

    assert_eq!(
        texts(&snippets),
        vec![
            (Tool::Node, node, &[Caveat::NodeVersion][..]),
            (Tool::Curl, curl, &[Caveat::ReplacesTrustList][..]),
            (Tool::Python, python, &[Caveat::ReplacesTrustList][..]),
            (Tool::ProxyVariables, variables, &[][..]),
        ]
    );
}

#[test]
fn powershell_snippets_are_exactly_the_ones_of_the_contract() {
    let snippets = generate(Shell::PowerShell, Path::new(WINDOWS_PATH), 8080).unwrap();

    let node = "\
$env:NODE_EXTRA_CA_CERTS = 'C:\\Users\\Ana B\\it''s\\ca-cert.pem'
$env:NODE_USE_ENV_PROXY = '1'
$env:HTTPS_PROXY = 'http://127.0.0.1:8080'
$env:HTTP_PROXY = 'http://127.0.0.1:8080'
$env:NO_PROXY = 'localhost,127.0.0.1,::1'";
    let curl = "curl.exe --proxy http://127.0.0.1:8080 --cacert 'C:\\Users\\Ana B\\it''s\\ca-cert.pem' --ssl-no-revoke https://example.com/";
    let python = "\
$env:REQUESTS_CA_BUNDLE = 'C:\\Users\\Ana B\\it''s\\ca-cert.pem'
$env:HTTPS_PROXY = 'http://127.0.0.1:8080'
$env:HTTP_PROXY = 'http://127.0.0.1:8080'
$env:NO_PROXY = 'localhost,127.0.0.1,::1'";
    let variables = "\
$env:HTTPS_PROXY = 'http://127.0.0.1:8080'
$env:HTTP_PROXY = 'http://127.0.0.1:8080'
$env:NO_PROXY = 'localhost,127.0.0.1,::1'";

    assert_eq!(
        texts(&snippets),
        vec![
            (Tool::Node, node, &[Caveat::NodeVersion][..]),
            (
                Tool::Curl,
                curl,
                &[Caveat::ReplacesTrustList, Caveat::NoRevokeCheck][..]
            ),
            (Tool::Python, python, &[Caveat::ReplacesTrustList][..]),
            (Tool::ProxyVariables, variables, &[][..]),
        ]
    );
}

#[test]
fn the_port_and_the_path_are_the_ones_given() {
    let snippets = generate(Shell::Posix, Path::new("/srv/ca/ca-cert.pem"), 18443).unwrap();
    for snippet in &snippets {
        assert!(
            !snippet.text.contains("8080"),
            "a snippet kept the default port:\n{}",
            snippet.text
        );
    }
    let all: String = snippets.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(all.matches("127.0.0.1:18443").count(), 2 + 1 + 2 + 2);
    assert_eq!(all.matches("/srv/ca/ca-cert.pem").count(), 3);
}

#[test]
fn there_are_no_placeholders() {
    for shell in [Shell::Posix, Shell::PowerShell] {
        for snippet in generate(shell, Path::new("/srv/ca/ca-cert.pem"), 8080).unwrap() {
            for forbidden in ["<", ">", "YOUR_", "PORT", "PATH", "TODO"] {
                assert!(
                    !snippet.text.contains(forbidden),
                    "{forbidden:?} in the {:?} snippet:\n{}",
                    snippet.tool,
                    snippet.text
                );
            }
        }
    }
}

#[test]
fn the_host_is_always_loopback() {
    for shell in [Shell::Posix, Shell::PowerShell] {
        for snippet in generate(shell, Path::new("/srv/ca/ca-cert.pem"), 9000).unwrap() {
            for (at, _) in snippet.text.match_indices("http://") {
                assert!(
                    snippet.text[at + "http://".len()..].starts_with("127.0.0.1:"),
                    "a proxy address that is not loopback:\n{}",
                    snippet.text
                );
            }
        }
    }
}

#[test]
fn no_proxy_is_always_there() {
    for shell in [Shell::Posix, Shell::PowerShell] {
        for snippet in generate(shell, Path::new("/srv/ca/ca-cert.pem"), 8080).unwrap() {
            let needs_it = matches!(
                snippet.tool,
                Tool::Node | Tool::Python | Tool::ProxyVariables
            );
            assert_eq!(
                snippet.text.contains("localhost,127.0.0.1,::1"),
                needs_it,
                "{:?} on {shell:?}",
                snippet.tool
            );
        }
    }
}

#[test]
fn the_private_key_is_never_mentioned() {
    let dir = tempfile::tempdir().unwrap();
    let ca = LocalCa::load_or_create(dir.path()).unwrap();
    let key = std::fs::read_to_string(dir.path().join("ca").join("ca-key.pem")).unwrap();
    assert!(key.contains("PRIVATE KEY"), "the fixture really has a key");

    for shell in [Shell::Posix, Shell::PowerShell] {
        for snippet in generate(shell, ca.cert_path(), 8080).unwrap() {
            assert!(!snippet.text.contains("ca-key"), "{}", snippet.text);
            assert!(!snippet.text.contains("PRIVATE KEY"), "{}", snippet.text);
            assert!(!snippet.text.contains(key.trim()), "{}", snippet.text);
        }
    }
}
