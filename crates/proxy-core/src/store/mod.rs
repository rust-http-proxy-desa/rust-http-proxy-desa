//! JSON-file cache organised in named sets (see contracts/cache-format.md).

pub mod response;
pub mod sets;
pub mod targets;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

pub use response::{BodyEncoding, RequestInfo, ResponseData, StoredResponse, SCHEMA_VERSION};

use crate::error::{CoreError, Result};
use crate::key::RequestKey;

const STATE_FILE: &str = "state.json";
const SETS_DIR: &str = "sets";
const RESPONSES_DIR: &str = "responses";
const OVERRIDES_DIR: &str = "overrides";
/// Name of the set created when none exists.
pub const DEFAULT_SET: &str = "default";

/// Which of the two files of a request is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Recorded,
    Edited,
}

/// What emptying a set did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClearReport {
    /// Responses of which no file is left.
    pub removed: usize,
    /// Responses with a file that could not be removed.
    pub remaining: usize,
    /// The first error, when something remained.
    pub reason: Option<String>,
}

/// The cache on disk. Cheap to share behind an `Arc`.
#[derive(Debug)]
pub struct Store {
    root: PathBuf,
    active: RwLock<String>,
}

/// Writes `bytes` to `path` atomically: temporary file + `rename`.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| CoreError::InvalidResponse("path has no parent".to_string()))?;
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("entry")
    ));
    let mut file = fs::File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

impl Store {
    /// Opens (creating if needed) the store under `root`. `preferred_set`
    /// overrides the active set remembered in `state.json`.
    pub fn open(root: impl Into<PathBuf>, preferred_set: Option<&str>) -> Result<Self> {
        let root = root.into();
        fs::create_dir_all(root.join(SETS_DIR))?;
        let store = Self {
            root,
            active: RwLock::new(String::new()),
        };
        let remembered = store.read_state();
        let wanted = preferred_set.map(str::to_string).or(remembered);
        let active = match wanted {
            Some(name) if store.set_exists(&name) => name,
            Some(name) if preferred_set == Some(name.as_str()) => {
                store.create_set(&name)?;
                name
            }
            _ => store.first_set_or_default()?,
        };
        store.set_active(&active)?;
        Ok(store)
    }

    fn state_path(&self) -> PathBuf {
        self.root.join(STATE_FILE)
    }

    fn read_state(&self) -> Option<String> {
        let text = fs::read_to_string(self.state_path()).ok()?;
        let value: serde_json::Value = serde_json::from_str(&text).ok()?;
        value.get("active_set")?.as_str().map(str::to_string)
    }

    pub(crate) fn write_state(&self, active: &str) -> Result<()> {
        let json = serde_json::json!({ "active_set": active });
        write_atomic(&self.state_path(), json.to_string().as_bytes())
    }

    pub(crate) fn set_dir(&self, name: &str) -> PathBuf {
        self.root.join(SETS_DIR).join(name)
    }

    pub(crate) fn sets_dir(&self) -> PathBuf {
        self.root.join(SETS_DIR)
    }

    pub(crate) fn active_lock(&self) -> &RwLock<String> {
        &self.active
    }

    /// Name of the active set.
    pub fn active_set(&self) -> String {
        self.active
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn entry_path(&self, set: &str, kind: Kind, key: &RequestKey) -> PathBuf {
        let dir = match kind {
            Kind::Recorded => RESPONSES_DIR,
            Kind::Edited => OVERRIDES_DIR,
        };
        self.set_dir(set).join(dir).join(format!("{key}.json"))
    }

    /// Writes a validated entry atomically.
    pub fn write(&self, set: &str, kind: Kind, entry: &StoredResponse) -> Result<()> {
        entry.validate()?;
        let key = RequestKey::parse(&entry.key)
            .ok_or_else(|| CoreError::InvalidResponse("bad key".to_string()))?;
        if !self.set_exists(set) {
            return Err(CoreError::SetNotFound(set.to_string()));
        }
        let json = serde_json::to_vec_pretty(entry)?;
        write_atomic(&self.entry_path(set, kind, &key), &json)
    }

    /// Reads an entry. A missing file is `Ok(None)`; an unreadable or invalid
    /// one is `Err(CoreError::Corrupt)` so the caller can warn and go on.
    pub fn read(&self, set: &str, kind: Kind, key: &RequestKey) -> Result<Option<StoredResponse>> {
        let path = self.entry_path(set, kind, key);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => {
                return Err(CoreError::Corrupt {
                    path,
                    reason: e.to_string(),
                })
            }
        };
        let corrupt = |reason: String| CoreError::Corrupt {
            path: path.clone(),
            reason,
        };
        let entry: StoredResponse =
            serde_json::from_str(&text).map_err(|e| corrupt(e.to_string()))?;
        entry.validate().map_err(|e| corrupt(e.to_string()))?;
        if entry.key != key.as_str() {
            return Err(corrupt("key does not match the file name".to_string()));
        }
        Ok(Some(entry))
    }

    /// Deletes an entry; returns whether it existed.
    pub fn delete(&self, set: &str, kind: Kind, key: &RequestKey) -> Result<bool> {
        match fs::remove_file(self.entry_path(set, kind, key)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Whether `set` has an edit file for `key`, readable or not.
    pub fn has_edit(&self, set: &str, key: &RequestKey) -> bool {
        self.entry_path(set, Kind::Edited, key)
            .symlink_metadata()
            .is_ok()
    }

    /// Removes every recorded response and edit of `set`, by file name, so
    /// damaged files go too. It goes on after a file that cannot be removed.
    /// Unlike [`Store::keys`] it fails on a folder that cannot be read, or it
    /// would report an empty set as a success.
    pub fn clear_responses(&self, set: &str) -> Result<ClearReport> {
        if !self.set_exists(set) {
            return Err(CoreError::SetNotFound(set.to_string()));
        }
        let mut files = Vec::new();
        for dir in [RESPONSES_DIR, OVERRIDES_DIR] {
            let read = match fs::read_dir(self.set_dir(set).join(dir)) {
                Ok(read) => read,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            for item in read {
                let item = item?;
                let name = item.file_name();
                if let Some(key) = name
                    .to_str()
                    .and_then(|n| n.strip_suffix(".json"))
                    .and_then(RequestKey::parse)
                {
                    files.push((key.as_str().to_string(), item.path()));
                }
            }
        }
        let mut all = std::collections::BTreeSet::new();
        let mut left = std::collections::BTreeSet::new();
        let mut reason = None;
        for (key, path) in files {
            all.insert(key.clone());
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    left.insert(key);
                    reason.get_or_insert_with(|| e.to_string());
                }
            }
        }
        Ok(ClearReport {
            removed: all.len() - left.len(),
            remaining: left.len(),
            reason,
        })
    }

    /// Keys with a recorded response or an edit in `set`, sorted.
    pub fn keys(&self, set: &str) -> Result<Vec<RequestKey>> {
        let mut keys = std::collections::BTreeSet::new();
        for dir in [RESPONSES_DIR, OVERRIDES_DIR] {
            let Ok(read) = fs::read_dir(self.set_dir(set).join(dir)) else {
                continue;
            };
            for item in read.flatten() {
                let name = item.file_name();
                if let Some(key) = name
                    .to_str()
                    .and_then(|n| n.strip_suffix(".json"))
                    .and_then(RequestKey::parse)
                {
                    keys.insert(key.as_str().to_string());
                }
            }
        }
        Ok(keys
            .into_iter()
            .filter_map(|k| RequestKey::parse(&k))
            .collect())
    }
}
