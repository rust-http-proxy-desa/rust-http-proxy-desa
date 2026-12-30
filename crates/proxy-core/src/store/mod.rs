//! JSON-file cache organised in named sets (see contracts/cache-format.md).

pub mod endpoints;
pub mod mock;
pub mod response;
pub mod sets;
pub mod targets;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard};

pub use response::{
    BodyEncoding, RefreshFailure, RequestInfo, ResponseData, StoredResponse, SCHEMA_VERSION,
};
use sets::{open_active, set_exists};

use crate::error::{CoreError, Result};
use crate::key::RequestKey;

pub(crate) const STATE_FILE: &str = "state.json";
pub(crate) const SETS_DIR: &str = "sets";
pub(crate) const RESPONSES_DIR: &str = "responses";
pub(crate) const OVERRIDES_DIR: &str = "overrides";
/// Name of the set created when none exists.
pub const DEFAULT_SET: &str = "default";
/// How many locks the keys are spread over.
const KEY_LOCKS: usize = 64;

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
    /// Held for reading by every operation on files while it lasts, so a
    /// change of folder never catches one half way.
    root: RwLock<PathBuf>,
    active: RwLock<String>,
    /// One writer at a time per key: the temporary file of an atomic write is
    /// named after it, and an update must see what it replaces.
    keys: [Mutex<()>; KEY_LOCKS],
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

pub(crate) fn set_dir(root: &Path, name: &str) -> PathBuf {
    root.join(SETS_DIR).join(name)
}

impl Store {
    /// Opens (creating if needed) the store under `root`. `preferred_set`
    /// overrides the active set remembered in `state.json`.
    pub fn open(root: impl Into<PathBuf>, preferred_set: Option<&str>) -> Result<Self> {
        let root: PathBuf = root.into();
        let active = open_active(&root, preferred_set)?;
        Ok(Self {
            root: RwLock::new(root),
            active: RwLock::new(active),
            keys: std::array::from_fn(|_| Mutex::new(())),
        })
    }

    /// Taken after the lock of the root, never before.
    fn lock_key(&self, key: &str) -> MutexGuard<'_, ()> {
        let index = key
            .get(..2)
            .and_then(|hex| usize::from_str_radix(hex, 16).ok())
            .unwrap_or(0);
        self.keys[index % KEY_LOCKS]
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// The lock is not reentrant: an operation that holds it calls no other
    /// operation that takes it.
    pub(crate) fn lock_root(&self) -> RwLockReadGuard<'_, PathBuf> {
        self.root.read().unwrap_or_else(|e| e.into_inner())
    }

    /// The data folder in use.
    pub fn root(&self) -> PathBuf {
        self.lock_root().clone()
    }

    /// Changes the data folder. `prepare` gets the current one and returns the
    /// new one; `commit` runs once the new one is ready to be used. While they
    /// run nothing is read or written, so nothing can end up only in the old
    /// folder. Any error leaves the store as it was.
    pub fn switch_root<E: From<CoreError>>(
        &self,
        prepare: impl FnOnce(&Path) -> std::result::Result<PathBuf, E>,
        commit: impl FnOnce(&Path) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        let mut root = self.root.write().unwrap_or_else(|e| e.into_inner());
        let new = prepare(&root)?;
        let active = open_active(&new, None)?;
        commit(&new)?;
        *root = new;
        *self.active.write().unwrap_or_else(|e| e.into_inner()) = active;
        Ok(())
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

    fn entry_path(root: &Path, set: &str, kind: Kind, key: &RequestKey) -> PathBuf {
        let dir = match kind {
            Kind::Recorded => RESPONSES_DIR,
            Kind::Edited => OVERRIDES_DIR,
        };
        set_dir(root, set).join(dir).join(format!("{key}.json"))
    }

    /// Writes a validated entry atomically.
    pub fn write(&self, set: &str, kind: Kind, entry: &StoredResponse) -> Result<()> {
        let root = self.lock_root();
        let _key = self.lock_key(&entry.key);
        Self::write_at(&root, set, kind, entry)
    }

    fn write_at(root: &Path, set: &str, kind: Kind, entry: &StoredResponse) -> Result<()> {
        entry.validate()?;
        let key = RequestKey::parse(&entry.key)
            .ok_or_else(|| CoreError::InvalidResponse("bad key".to_string()))?;
        let json = serde_json::to_vec_pretty(entry)?;
        if !set_exists(root, set) {
            return Err(CoreError::SetNotFound(set.to_string()));
        }
        write_atomic(&Self::entry_path(root, set, kind, &key), &json)
    }

    /// Reads an entry. A missing file is `Ok(None)`; an unreadable or invalid
    /// one is `Err(CoreError::Corrupt)` so the caller can warn and go on.
    pub fn read(&self, set: &str, kind: Kind, key: &RequestKey) -> Result<Option<StoredResponse>> {
        Self::read_at(&self.lock_root(), set, kind, key)
    }

    fn read_at(
        root: &Path,
        set: &str,
        kind: Kind,
        key: &RequestKey,
    ) -> Result<Option<StoredResponse>> {
        let path = Self::entry_path(root, set, kind, key);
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

    /// Reads the recording of `key` and writes what `change` returns, if
    /// anything, with no other writer of that key in between. `change` must
    /// not call the store.
    pub fn update<T>(
        &self,
        set: &str,
        key: &RequestKey,
        change: impl FnOnce(Result<Option<StoredResponse>>) -> (Option<StoredResponse>, T),
    ) -> Result<T> {
        let root = self.lock_root();
        let _key = self.lock_key(key.as_str());
        if !set_exists(&root, set) {
            return Err(CoreError::SetNotFound(set.to_string()));
        }
        let (entry, result) = change(Self::read_at(&root, set, Kind::Recorded, key));
        if let Some(entry) = entry {
            Self::write_at(&root, set, Kind::Recorded, &entry)?;
        }
        Ok(result)
    }

    /// Deletes an entry; returns whether it existed.
    pub fn delete(&self, set: &str, kind: Kind, key: &RequestKey) -> Result<bool> {
        let root = self.lock_root();
        let _key = self.lock_key(key.as_str());
        match fs::remove_file(Self::entry_path(&root, set, kind, key)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Whether `set` has an edit file for `key`, readable or not.
    pub fn has_edit(&self, set: &str, key: &RequestKey) -> bool {
        Self::entry_path(&self.lock_root(), set, Kind::Edited, key)
            .symlink_metadata()
            .is_ok()
    }

    /// Removes every recorded response and edit of `set`, by file name, so
    /// damaged files go too. It goes on after a file that cannot be removed.
    /// Unlike [`Store::keys`] it fails on a folder that cannot be read, or it
    /// would report an empty set as a success.
    pub fn clear_responses(&self, set: &str) -> Result<ClearReport> {
        let root = self.lock_root();
        if !set_exists(&root, set) {
            return Err(CoreError::SetNotFound(set.to_string()));
        }
        let mut files = Vec::new();
        for dir in [RESPONSES_DIR, OVERRIDES_DIR] {
            let read = match fs::read_dir(set_dir(&root, set).join(dir)) {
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
            let _key = self.lock_key(&key);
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
        let root = self.lock_root();
        let mut keys = std::collections::BTreeSet::new();
        for dir in [RESPONSES_DIR, OVERRIDES_DIR] {
            let Ok(read) = fs::read_dir(set_dir(&root, set).join(dir)) else {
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
