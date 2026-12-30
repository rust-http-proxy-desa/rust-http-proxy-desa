//! Simulated back-end: endpoints written by hand and how a request picks one
//! (specs/012-mock-backend). Everything here is pure except the port memory.

pub mod server;

use std::fs;
use std::path::Path;

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::store::write_atomic;

/// Port offered until the user picks another.
pub const DEFAULT_MOCK_PORT: u16 = 3001;
/// Lowest port the user may pick.
pub const MIN_MOCK_PORT: u16 = 1024;
/// File of the configuration folder that remembers the port.
const PORT_FILE: &str = "mock.json";

/// Methods an endpoint can answer, in the order they are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum MockMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl MockMethod {
    /// All methods, in display order.
    pub const ALL: [MockMethod; 5] = [
        MockMethod::Get,
        MockMethod::Post,
        MockMethod::Put,
        MockMethod::Patch,
        MockMethod::Delete,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            MockMethod::Get => "GET",
            MockMethod::Post => "POST",
            MockMethod::Put => "PUT",
            MockMethod::Patch => "PATCH",
            MockMethod::Delete => "DELETE",
        }
    }

    /// The method with exactly this name, if it is one of them.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.as_str() == name)
    }
}

/// One endpoint written by the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MockEndpoint {
    pub method: MockMethod,
    pub path: String,
    pub status: u16,
    /// Sent exactly as written.
    pub body: String,
}

/// What names an endpoint inside a set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MockId {
    pub method: MockMethod,
    pub path: String,
}

/// Why a path is not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathProblem {
    NoLeadingSlash,
    /// Spaces, control characters, `?` or `#`.
    BadCharacter,
    EmptySegment,
    UnnamedParameter,
}

/// Why an endpoint was not saved or deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MockError {
    PathInvalid(PathProblem),
    StatusInvalid,
    Duplicated,
    NotFound,
}

/// Why the simulated server cannot use a port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MockPortError {
    OutOfRange,
    UsedByProxy,
    InUse,
    Bind(String),
}

/// Checks a path and drops its final slash (except for `/`).
pub fn normalize_path(path: &str) -> std::result::Result<String, PathProblem> {
    let Some(rest) = path.strip_prefix('/') else {
        return Err(PathProblem::NoLeadingSlash);
    };
    if path
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '?' || c == '#')
    {
        return Err(PathProblem::BadCharacter);
    }
    let mut segments: Vec<&str> = rest.split('/').collect();
    // The final slash leaves one empty segment, which is fine.
    if segments.last() == Some(&"") {
        segments.pop();
    }
    if segments.contains(&"") {
        return Err(PathProblem::EmptySegment);
    }
    if segments.contains(&":") {
        return Err(PathProblem::UnnamedParameter);
    }
    Ok(format!("/{}", segments.join("/")))
}

impl MockEndpoint {
    /// The endpoint with its path normalized, or why it is not valid.
    pub fn normalized(&self) -> std::result::Result<Self, MockError> {
        let path = normalize_path(&self.path).map_err(MockError::PathInvalid)?;
        if !(200..=599).contains(&self.status) {
            return Err(MockError::StatusInvalid);
        }
        Ok(Self {
            path,
            ..self.clone()
        })
    }

    pub fn id(&self) -> MockId {
        MockId {
            method: self.method,
            path: self.path.clone(),
        }
    }
}

/// The segments of a path, without the leading slash and one final slash.
fn segments(path: &str) -> Vec<&str> {
    let path = path.strip_prefix('/').unwrap_or(path);
    let path = path.strip_suffix('/').unwrap_or(path);
    path.split('/').collect()
}

/// Splitting comes before decoding, so `%2F` never adds a segment.
fn decoded(segment: &str) -> Vec<u8> {
    percent_decode_str(segment).collect()
}

/// The shape of a path: every parameter is the same wildcard.
fn shape(path: &str) -> Vec<Option<Vec<u8>>> {
    segments(path)
        .into_iter()
        .map(|s| (!s.starts_with(':')).then(|| decoded(s)))
        .collect()
}

/// What two ids of the same endpoint share, to look for repeats in a set.
pub(crate) fn identity(method: MockMethod, path: &str) -> (MockMethod, Vec<Option<Vec<u8>>>) {
    (method, shape(path))
}

/// Whether both ids name the same endpoint.
pub fn same_id(a: &MockId, b: &MockId) -> bool {
    identity(a.method, &a.path) == identity(b.method, &b.path)
}

/// Sorts by path and then by method.
pub fn sort(endpoints: &mut [MockEndpoint]) {
    endpoints.sort_by(|a, b| a.path.cmp(&b.path).then(a.method.cmp(&b.method)));
}

/// The endpoint that answers `method path`: among the ones that match, the one
/// with a fixed segment at the first position where they differ.
pub fn find<'a>(
    endpoints: &'a [MockEndpoint],
    method: &str,
    path: &str,
) -> Option<&'a MockEndpoint> {
    let method = MockMethod::parse(method)?;
    let asked = segments(path);
    endpoints
        .iter()
        .filter(|e| e.method == method)
        .filter_map(|e| {
            let shape = shape(&e.path);
            let matches = shape.len() == asked.len()
                && shape.iter().zip(&asked).all(|(expected, got)| {
                    expected
                        .as_ref()
                        .map_or(!got.is_empty(), |fixed| *fixed == decoded(got))
                });
            let fixed: Vec<bool> = shape.iter().map(Option::is_some).collect();
            matches.then_some((fixed, e))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, e)| e)
}

/// The path to offer for an endpoint created from a request: without query and
/// decoded, or as received if the decoded one would not be valid.
pub fn suggested_path(request_path: &str) -> String {
    let path = request_path.split('?').next().unwrap_or_default();
    percent_decode_str(path)
        .decode_utf8()
        .ok()
        .and_then(|text| normalize_path(&text).ok())
        .or_else(|| normalize_path(path).ok())
        .unwrap_or_else(|| path.to_string())
}

/// Whether the simulated server may use `port`, knowing the one of the proxy.
pub fn validate_port(port: u16, proxy: Option<u16>) -> std::result::Result<(), MockPortError> {
    if port < MIN_MOCK_PORT {
        Err(MockPortError::OutOfRange)
    } else if proxy == Some(port) {
        Err(MockPortError::UsedByProxy)
    } else {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct PortFile {
    port: u16,
}

/// The remembered port, or the default one if there is none that can be used.
pub fn read_port(config_dir: &Path) -> u16 {
    fs::read(config_dir.join(PORT_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<PortFile>(&bytes).ok())
        .map(|file| file.port)
        .filter(|port| *port >= MIN_MOCK_PORT)
        .unwrap_or(DEFAULT_MOCK_PORT)
}

/// Remembers `port`.
pub fn write_port(config_dir: &Path, port: u16) -> Result<()> {
    let json = serde_json::to_vec(&PortFile { port })?;
    write_atomic(&config_dir.join(PORT_FILE), &json)
}
