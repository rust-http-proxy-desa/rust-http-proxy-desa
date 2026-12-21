//! `targets.json` of a cache set (spec 002, contracts/targets-format.md).

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{write_atomic, Store};
use crate::error::{CoreError, Result};
use crate::targets::{Target, TargetError};

/// Name of the file inside a set directory.
const TARGETS_FILE: &str = "targets.json";
/// Version of the file format.
const SCHEMA_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct TargetsFile {
    schema_version: u32,
    targets: Vec<Target>,
}

impl Store {
    /// Path of the targets file of `set` (it may not exist).
    pub fn targets_path(&self, set: &str) -> PathBuf {
        self.set_dir(set).join(TARGETS_FILE)
    }

    fn check_set(&self, set: &str) -> Result<()> {
        if self.set_exists(set) {
            Ok(())
        } else {
            Err(CoreError::SetNotFound(set.to_string()))
        }
    }

    /// Reads the targets of `set`, sorted by prefix.
    ///
    /// A missing file means no targets. An unreadable or invalid file is
    /// `CoreError::Corrupt`, so the caller can warn and go on without targets.
    /// The file is read on every call: edits made by hand apply at once.
    pub fn read_targets(&self, set: &str) -> Result<Vec<Target>> {
        self.check_set(set)?;
        let path = self.targets_path(set);
        let corrupt = |reason: String| CoreError::Corrupt {
            path: path.clone(),
            reason,
        };
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(corrupt(e.to_string())),
        };
        let file: TargetsFile = serde_json::from_str(&text).map_err(|e| corrupt(e.to_string()))?;
        if file.schema_version != SCHEMA_VERSION {
            return Err(corrupt(format!(
                "unsupported schema_version {}",
                file.schema_version
            )));
        }
        let mut seen = HashSet::new();
        let mut targets = Vec::with_capacity(file.targets.len());
        for raw in file.targets {
            // The proxy port is unknown here; the loop guard runs when routing.
            let target = raw
                .normalize(None)
                .map_err(|e| corrupt(format!("target `{}`: {e}", raw.prefix)))?;
            if !seen.insert(target.prefix.clone()) {
                return Err(corrupt(format!("prefix `{}` is repeated", target.prefix)));
            }
            targets.push(target);
        }
        targets.sort_by(|a, b| a.prefix.cmp(&b.prefix));
        Ok(targets)
    }

    /// Validates, normalizes and writes `targets` (sorted by prefix) atomically.
    /// On any error the previous file is left untouched.
    pub fn write_targets(&self, set: &str, targets: &[Target]) -> Result<()> {
        self.check_set(set)?;
        let mut seen = HashSet::new();
        let mut list = Vec::with_capacity(targets.len());
        for raw in targets {
            let target = raw.normalize(None)?;
            if !seen.insert(target.prefix.clone()) {
                return Err(TargetError::PrefixDuplicated(target.prefix).into());
            }
            list.push(target);
        }
        list.sort_by(|a, b| a.prefix.cmp(&b.prefix));
        let json = serde_json::to_vec_pretty(&TargetsFile {
            schema_version: SCHEMA_VERSION,
            targets: list,
        })?;
        write_atomic(&self.targets_path(set), &json)
    }
}
