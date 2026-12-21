//! Outgoing HTTP client.

use bytes::Bytes;
use hyper::header::HeaderMap;
use hyper::Method;

use crate::error::{CoreError, Result};
use crate::headers;

/// A response received from the real server.
#[derive(Debug, Clone)]
pub struct UpstreamResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Bytes,
}

/// Client that forwards requests without altering them: no redirects are
/// followed and no body is decompressed, so a replayed response is identical
/// to the real one.
#[derive(Debug, Clone)]
pub struct Upstream {
    client: reqwest::Client,
    /// Same policy, but it accepts any certificate. Only used for targets the
    /// user marked as "do not verify the certificate".
    lenient: reqwest::Client,
}

fn build_client(extra_roots: &[Vec<u8>], accept_invalid_certs: bool) -> Result<reqwest::Client> {
    let mut builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
    for pem in extra_roots {
        let cert =
            reqwest::Certificate::from_pem(pem).map_err(|e| CoreError::Upstream(e.to_string()))?;
        builder = builder.add_root_certificate(cert);
    }
    if accept_invalid_certs {
        builder = builder.tls_danger_accept_invalid_certs(true);
    }
    builder
        .build()
        .map_err(|e| CoreError::Upstream(e.to_string()))
}

/// The whole chain of causes of an error, from the outermost to the root.
fn error_chain(error: &(dyn std::error::Error + 'static)) -> Vec<String> {
    let mut chain = vec![error.to_string()];
    let mut source = error.source();
    while let Some(cause) = source {
        chain.push(cause.to_string());
        source = cause.source();
    }
    chain
}

/// Turns a failed send into the right error: a rejected certificate is told
/// apart from any other network failure.
fn send_error(error: &reqwest::Error) -> CoreError {
    let chain = error_chain(error);
    let rejected = chain.iter().any(|link| {
        let link = link.to_lowercase();
        link.contains("certificate") || link.contains("unknownissuer")
    });
    if rejected {
        CoreError::UpstreamCertificate(chain.join(": "))
    } else {
        CoreError::Upstream(error.to_string())
    }
}

impl Upstream {
    /// Creates a client trusting the system roots plus `extra_roots` (PEM).
    pub fn new(extra_roots: &[Vec<u8>]) -> Result<Self> {
        Ok(Self {
            client: build_client(extra_roots, false)?,
            lenient: build_client(extra_roots, true)?,
        })
    }

    /// Sends a request and returns the full response. With `verify_tls` off
    /// the certificate of the server is not checked.
    pub async fn send(
        &self,
        method: &Method,
        url: &str,
        request_headers: &HeaderMap,
        body: Bytes,
        verify_tls: bool,
    ) -> Result<UpstreamResponse> {
        let client = if verify_tls {
            &self.client
        } else {
            &self.lenient
        };
        let mut request = client.request(method.clone(), url);
        for (name, value) in request_headers {
            if !headers::is_hop_by_hop(name.as_str()) {
                request = request.header(name, value);
            }
        }
        let response = request
            .body(body)
            .send()
            .await
            .map_err(|e| send_error(&e))?;
        let status = response.status().as_u16();
        let response_headers = response
            .headers()
            .iter()
            .filter_map(|(n, v)| Some((n.as_str().to_string(), v.to_str().ok()?.to_string())))
            .collect();
        let body = response
            .bytes()
            .await
            .map_err(|e| CoreError::Upstream(e.to_string()))?;
        Ok(UpstreamResponse {
            status,
            headers: response_headers,
            body,
        })
    }
}
