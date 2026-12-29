//! `endpoints.json` of a cache set: its marked endpoints
//! (specs/011-selective-cache-mode, contracts/endpoints-format.md).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{set_dir, set_exists, write_atomic, Store};
use crate::endpoints::Endpoint;
use crate::error::{CoreError, Result};

/// Name of the file inside a set directory.
const ENDPOINTS_FILE: &str = "endpoints.json";
/// Version of the file format.
const SCHEMA_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct EndpointsFile {
    schema_version: u32,
    endpoints: Vec<Endpoint>,
}

fn endpoints_path(root: &Path, set: &str) -> PathBuf {
    set_dir(root, set).join(ENDPOINTS_FILE)
}

fn read(root: &Path, set: &str) -> Result<Vec<Endpoint>> {
    if !set_exists(root, set) {
        return Err(CoreError::SetNotFound(set.to_string()));
    }
    let path = endpoints_path(root, set);
    let corrupt = |reason: String| CoreError::Corrupt {
        path: path.clone(),
        reason,
    };
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(corrupt(e.to_string())),
    };
    let file: EndpointsFile = serde_json::from_str(&text).map_err(|e| corrupt(e.to_string()))?;
    if file.schema_version != SCHEMA_VERSION {
        return Err(corrupt(format!(
            "unsupported schema_version {}",
            file.schema_version
        )));
    }
    let mut endpoints = BTreeSet::new();
    for raw in file.endpoints {
        let named = format!("{} {}{}", raw.method, raw.origin, raw.path);
        let endpoint = raw
            .normalized()
            .ok_or_else(|| corrupt(format!("invalid endpoint `{named}`")))?;
        if !endpoints.insert(endpoint) {
            return Err(corrupt(format!("endpoint `{named}` is repeated")));
        }
    }
    Ok(endpoints.into_iter().collect())
}

impl Store {
    /// Path of the marked endpoints of `set` (it may not exist).
    pub fn endpoints_path(&self, set: &str) -> PathBuf {
        endpoints_path(&self.lock_root(), set)
    }

    /// The marked endpoints of `set`, sorted. A missing file means none. An
    /// unreadable or invalid one is `CoreError::Corrupt`. The file is read on
    /// every call: edits made by hand apply at once.
    pub fn read_endpoints(&self, set: &str) -> Result<Vec<Endpoint>> {
        read(&self.lock_root(), set)
    }

    /// Writes the marked endpoints, sorted and without repeats. A file that
    /// cannot be read is left as it is, so nothing the user wrote is lost.
    pub fn write_endpoints(&self, set: &str, endpoints: &[Endpoint]) -> Result<()> {
        let root = self.lock_root();
        read(&root, set)?;
        let endpoints: BTreeSet<Endpoint> = endpoints.iter().cloned().collect();
        let json = serde_json::to_vec_pretty(&EndpointsFile {
            schema_version: SCHEMA_VERSION,
            endpoints: endpoints.into_iter().collect(),
        })?;
        write_atomic(&endpoints_path(&root, set), &json)
    }
}
