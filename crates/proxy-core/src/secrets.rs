//! Detection of URL parameters that look like secrets (FR-017).
//!
//! These parameters are stored as part of the request identity; this module
//! only decides whether the interface must warn the user about them.

/// Parameter-name words that suggest a secret.
const SECRET_WORDS: [&str; 14] = [
    "token",
    "key",
    "secret",
    "password",
    "passwd",
    "pwd",
    "auth",
    "sig",
    "signature",
    "credential",
    "credentials",
    "apikey",
    "accesstoken",
    "authtoken",
];

fn name_looks_secret(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let compact: String = lower.chars().filter(char::is_ascii_alphanumeric).collect();
    SECRET_WORDS.contains(&compact.as_str())
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| SECRET_WORDS.contains(&word))
}

/// Names of the parameters of `url` that look like secrets (in order).
pub fn secret_parameter_names(url: &str) -> Vec<String> {
    let without_fragment = url.split('#').next().unwrap_or(url);
    let mut names = Vec::new();
    if let Some((before_query, query)) = without_fragment.split_once('?') {
        let _ = before_query;
        for pair in query.split('&') {
            let name = pair.split('=').next().unwrap_or("");
            if !name.is_empty() && name_looks_secret(name) {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// Whether the URL carries credentials in its authority (`user:pass@host`).
fn has_userinfo(url: &str) -> bool {
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.contains('@')
}

/// Whether the interface should warn about this URL.
pub fn url_looks_secret(url: &str) -> bool {
    has_userinfo(url) || !secret_parameter_names(url).is_empty()
}
