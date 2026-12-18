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
}

impl Upstream {
    /// Creates a client trusting the system roots plus `extra_roots` (PEM).
    pub fn new(extra_roots: &[Vec<u8>]) -> Result<Self> {
        let mut builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
        for pem in extra_roots {
            let cert = reqwest::Certificate::from_pem(pem)
                .map_err(|e| CoreError::Upstream(e.to_string()))?;
            builder = builder.add_root_certificate(cert);
        }
        let client = builder
            .build()
            .map_err(|e| CoreError::Upstream(e.to_string()))?;
        Ok(Self { client })
    }

    /// Sends a request and returns the full response.
    pub async fn send(
        &self,
        method: &Method,
        url: &str,
        request_headers: &HeaderMap,
        body: Bytes,
    ) -> Result<UpstreamResponse> {
        let mut request = self.client.request(method.clone(), url);
        for (name, value) in request_headers {
            if !headers::is_hop_by_hop(name.as_str()) {
                request = request.header(name, value);
            }
        }
        let response = request
            .body(body)
            .send()
            .await
            .map_err(|e| CoreError::Upstream(e.to_string()))?;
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
