//! Identity of an endpoint: what the user marks so that the selective mode
//! answers it from the cache (specs/011-selective-cache-mode).

use serde::{Deserialize, Serialize};
use url::Url;

/// A method and a route of one server. Query, body and headers do not count.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Endpoint {
    /// HTTP method, upper case.
    pub method: String,
    /// `http://` or `https://`, lower-case host and the port only if unusual.
    pub origin: String,
    /// Starts with `/`; no query and no fragment.
    pub path: String,
}

impl Endpoint {
    /// The endpoint a request belongs to. `None` if the method is not a token
    /// or the address is not an `http`/`https` one with a host.
    pub fn of(method: &str, url: &str) -> Option<Self> {
        let is_token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
        if method.is_empty() || !method.chars().all(is_token) {
            return None;
        }
        let url = Url::parse(url).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let host = url.host_str()?;
        let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
        Some(Self {
            method: method.to_ascii_uppercase(),
            origin: format!("{}://{host}{port}", url.scheme()),
            path: url.path().to_string(),
        })
    }

    /// The canonical form of an endpoint that was written by hand or built by
    /// a caller; `None` if a field holds more than it should.
    pub fn normalized(&self) -> Option<Self> {
        let origin = Url::parse(&self.origin).ok()?;
        let bare = origin.path() == "/"
            && origin.query().is_none()
            && origin.fragment().is_none()
            && origin.username().is_empty()
            && origin.password().is_none();
        if !bare || !self.path.starts_with('/') || self.path.contains(['?', '#']) {
            return None;
        }
        let origin = self.origin.trim_end_matches('/');
        Self::of(&self.method, &format!("{origin}{}", self.path))
    }
}

/// Listed by server, then route, then method.
impl Ord for Endpoint {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (&self.origin, &self.path, &self.method).cmp(&(&other.origin, &other.path, &other.method))
    }
}

impl PartialOrd for Endpoint {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::Endpoint;

    fn of(url: &str) -> Endpoint {
        Endpoint::of("get", url).unwrap()
    }

    #[test]
    fn query_fragment_and_credentials_are_dropped() {
        let endpoint = of("http://user:secret@host/a?token=1#part");
        assert_eq!(endpoint.method, "GET");
        assert_eq!(endpoint.origin, "http://host");
        assert_eq!(endpoint.path, "/a");
    }

    #[test]
    fn two_ways_of_writing_an_address_are_the_same_endpoint() {
        assert_eq!(of("HTTP://Host:80/a"), of("http://host/a"));
        assert_eq!(of("https://host:443"), of("https://host/"));
    }

    #[test]
    fn route_port_and_scheme_tell_endpoints_apart() {
        assert_ne!(of("http://host/a"), of("http://host/a/"));
        assert_ne!(of("http://host/a"), of("http://host:8080/a"));
        assert_ne!(of("http://host/a"), of("https://host/a"));
        assert_ne!(of("http://host/users/1"), of("http://host/users/2"));
    }

    #[test]
    fn what_is_not_a_web_address_is_no_endpoint() {
        for url in ["ftp://host/a", "/relative", "host:443", ""] {
            assert_eq!(Endpoint::of("GET", url), None, "{url}");
        }
        assert_eq!(Endpoint::of("", "http://host/"), None);
        assert_eq!(Endpoint::of("GE T", "http://host/"), None);
    }
}
