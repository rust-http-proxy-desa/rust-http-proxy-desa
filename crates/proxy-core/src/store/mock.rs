//! `mock-endpoints.json` of a cache set: the endpoints of the simulated
//! back-end (specs/012-mock-backend, contracts/files-format.md).

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{set_dir, set_exists, write_atomic, Store};
use crate::error::{CoreError, Result};
use crate::mock::{self, MockEndpoint};

/// Name of the file inside a set directory.
pub(crate) const MOCK_FILE: &str = "mock-endpoints.json";
/// Version of the file format.
const SCHEMA_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct MockFile {
    schema_version: u32,
    endpoints: Vec<MockEndpoint>,
}

fn read(root: &Path, set: &str) -> Result<Vec<MockEndpoint>> {
    if !set_exists(root, set) {
        return Err(CoreError::SetNotFound(set.to_string()));
    }
    let path = mock_path(root, set);
    let corrupt = |reason: String| CoreError::Corrupt {
        path: path.clone(),
        reason,
    };
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(corrupt(e.to_string())),
    };
    let file: MockFile = serde_json::from_str(&text).map_err(|e| corrupt(e.to_string()))?;
    if file.schema_version != SCHEMA_VERSION {
        return Err(corrupt(format!(
            "unsupported schema_version {}",
            file.schema_version
        )));
    }
    let mut endpoints: Vec<MockEndpoint> = Vec::new();
    let mut seen = HashSet::new();
    for raw in file.endpoints {
        let named = format!("{} {}", raw.method.as_str(), raw.path);
        let endpoint = raw
            .normalized()
            .map_err(|_| corrupt(format!("invalid endpoint `{named}`")))?;
        // A set, not a search of the list: this runs on every request.
        if !seen.insert(mock::identity(endpoint.method, &endpoint.path)) {
            return Err(corrupt(format!("endpoint `{named}` is repeated")));
        }
        endpoints.push(endpoint);
    }
    mock::sort(&mut endpoints);
    Ok(endpoints)
}

fn mock_path(root: &Path, set: &str) -> PathBuf {
    set_dir(root, set).join(MOCK_FILE)
}

impl Store {
    /// The simulated endpoints of `set`, sorted. A missing file means none; an
    /// unreadable or invalid one is `CoreError::Corrupt`. The file is read on
    /// every call: edits made by hand apply at once.
    pub fn read_mock_endpoints(&self, set: &str) -> Result<Vec<MockEndpoint>> {
        read(&self.lock_root(), set)
    }

    /// Writes the simulated endpoints, sorted. A file that cannot be read is
    /// left as it is, so nothing the user wrote is lost.
    pub fn write_mock_endpoints(&self, set: &str, endpoints: &[MockEndpoint]) -> Result<()> {
        let root = self.lock_root();
        read(&root, set)?;
        let mut endpoints = endpoints.to_vec();
        mock::sort(&mut endpoints);
        let json = serde_json::to_vec_pretty(&MockFile {
            schema_version: SCHEMA_VERSION,
            endpoints,
        })?;
        write_atomic(&mock_path(&root, set), &json)
    }
}
