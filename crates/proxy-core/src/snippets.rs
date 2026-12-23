//! Copy-ready configuration for the tools that do not read the system trust
//! store (Node, `curl`, Python): the variables and flags that make them send
//! their traffic through the proxy and trust its local CA.
//!
//! Everything here is pure text. Nothing is written to a profile, the
//! registry or the environment: the user pastes what they need. The only host
//! that ever appears is the loopback one (principle I), and neither the private
//! key nor its path is ever mentioned (principle II).

use std::path::Path;

/// The only address a snippet points at: the proxy listens on loopback only.
const HOST: &str = "127.0.0.1";

/// Hosts that must never go through the proxy.
const NO_PROXY: &str = "localhost,127.0.0.1,::1";

/// The syntax the snippets are written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    /// `bash` and `zsh` (macOS and Linux).
    Posix,
    /// Windows PowerShell.
    PowerShell,
}

impl Shell {
    /// The usual shell of the system this runs on.
    pub fn current() -> Self {
        if cfg!(windows) {
            Shell::PowerShell
        } else {
            Shell::Posix
        }
    }
}

/// What a snippet configures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Node,
    Curl,
    Python,
    /// Only the proxy variables, for any tool that honors them.
    ProxyVariables,
}

/// Something the user should know before pasting a snippet. The presenters
/// own the wording; the core only says which ones apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caveat {
    /// Older Node versions ignore the proxy variables and go direct.
    NodeVersion,
    /// The tool trusts only the given certificate, not the system list.
    ReplacesTrustList,
    /// Revocation checking is skipped for the call (Windows `curl`).
    NoRevokeCheck,
}

/// One block of text to paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    pub tool: Tool,
    /// The lines to paste, separated by `\n`, without a trailing newline.
    pub text: String,
    pub caveats: Vec<Caveat>,
}

/// Why no snippet could be produced.
#[derive(Debug, thiserror::Error)]
pub enum SnippetError {
    /// The path is not valid UTF-8 or has a control character, so it cannot be
    /// quoted for a shell with certainty.
    #[error("the certificate path cannot be pasted safely in a shell")]
    UnsupportedPath,
}

/// `text` as one POSIX word: inside `'…'`, with every `'` written as `'\''`.
pub fn quote_posix(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// `text` as one PowerShell string: inside `'…'`, with every kind of single
/// quote doubled (PowerShell also treats `‘`, `’`, `‚` and `‛` as quotes).
pub fn quote_powershell(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    for c in text.chars() {
        quoted.push(c);
        if matches!(c, '\'' | '‘' | '’' | '‚' | '‛') {
            quoted.push(c);
        }
    }
    quoted.push('\'');
    quoted
}

/// The four snippets, in the order the user sees them (Node, `curl`, Python,
/// proxy variables), for a proxy on `port` and the certificate at `cert_path`.
pub fn generate(shell: Shell, cert_path: &Path, port: u16) -> Result<Vec<Snippet>, SnippetError> {
    let cert = cert_path.to_str().ok_or(SnippetError::UnsupportedPath)?;
    if cert.chars().any(|c| c < ' ' || c == '\u{7f}') {
        return Err(SnippetError::UnsupportedPath);
    }
    let proxy = format!("http://{HOST}:{port}");
    let proxy_variables = [
        ("HTTPS_PROXY", Value::Plain(&proxy)),
        ("HTTP_PROXY", Value::Plain(&proxy)),
        ("NO_PROXY", Value::Plain(NO_PROXY)),
    ];

    let node = [
        ("NODE_EXTRA_CA_CERTS", Value::Path(cert)),
        ("NODE_USE_ENV_PROXY", Value::Plain("1")),
    ];
    let python = [("REQUESTS_CA_BUNDLE", Value::Path(cert))];

    let curl_caveats = match shell {
        Shell::Posix => vec![Caveat::ReplacesTrustList],
        Shell::PowerShell => vec![Caveat::ReplacesTrustList, Caveat::NoRevokeCheck],
    };
    let curl = match shell {
        Shell::Posix => format!(
            "curl --proxy {proxy} --cacert {} https://example.com/",
            quote_posix(cert)
        ),
        Shell::PowerShell => format!(
            "curl.exe --proxy {proxy} --cacert {} --ssl-no-revoke https://example.com/",
            quote_powershell(cert)
        ),
    };

    Ok(vec![
        Snippet {
            tool: Tool::Node,
            text: assignments(shell, node.iter().chain(&proxy_variables)),
            caveats: vec![Caveat::NodeVersion],
        },
        Snippet {
            tool: Tool::Curl,
            text: curl,
            caveats: curl_caveats,
        },
        Snippet {
            tool: Tool::Python,
            text: assignments(shell, python.iter().chain(&proxy_variables)),
            caveats: vec![Caveat::ReplacesTrustList],
        },
        Snippet {
            tool: Tool::ProxyVariables,
            text: assignments(shell, proxy_variables.iter()),
            caveats: Vec::new(),
        },
    ])
}

/// A value to assign to a variable.
#[derive(Debug, Clone, Copy)]
enum Value<'a> {
    /// Made of characters no shell interprets (URLs, `1`, host lists).
    Plain(&'a str),
    /// A file path: it may hold spaces and quotes.
    Path(&'a str),
}

/// One line per variable, in the syntax of `shell`.
fn assignments<'a>(
    shell: Shell,
    variables: impl Iterator<Item = &'a (&'a str, Value<'a>)>,
) -> String {
    variables
        .map(|(name, value)| match (shell, value) {
            (Shell::Posix, Value::Plain(text)) => format!("export {name}={text}"),
            (Shell::Posix, Value::Path(path)) => format!("export {name}={}", quote_posix(path)),
            // In PowerShell every value is quoted, so none is ever interpreted.
            (Shell::PowerShell, Value::Plain(text) | Value::Path(text)) => {
                format!("$env:{name} = {}", quote_powershell(text))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
