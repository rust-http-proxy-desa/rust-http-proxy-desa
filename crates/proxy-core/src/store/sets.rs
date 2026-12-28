//! Named cache sets (FR-021, FR-022).

use std::fs;
use std::path::Path;

use super::{
    set_dir, write_atomic, Store, DEFAULT_SET, OVERRIDES_DIR, RESPONSES_DIR, SETS_DIR, STATE_FILE,
};
use crate::error::{CoreError, Result};

/// Whether `name` is a valid set name: 1-64 characters from `[A-Za-z0-9._-]`.
pub fn is_valid_set_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn check_name(name: &str) -> Result<()> {
    if is_valid_set_name(name) {
        Ok(())
    } else {
        Err(CoreError::InvalidSetName(name.to_string()))
    }
}

// The functions below take the root instead of the lock, so an operation that
// already holds it can use them.

pub(super) fn set_exists(root: &Path, name: &str) -> bool {
    is_valid_set_name(name) && set_dir(root, name).is_dir()
}

fn list_sets(root: &Path) -> Result<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(root.join(SETS_DIR))?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_valid_set_name(n))
        .collect();
    names.sort();
    Ok(names)
}

fn create_set(root: &Path, name: &str) -> Result<()> {
    check_name(name)?;
    if set_exists(root, name) {
        return Err(CoreError::SetExists(name.to_string()));
    }
    let dir = set_dir(root, name);
    fs::create_dir_all(dir.join(RESPONSES_DIR))?;
    fs::create_dir_all(dir.join(OVERRIDES_DIR))?;
    Ok(())
}

fn write_state(root: &Path, active: &str) -> Result<()> {
    let json = serde_json::json!({ "active_set": active });
    write_atomic(&root.join(STATE_FILE), json.to_string().as_bytes())
}

fn read_state(root: &Path) -> Option<String> {
    let text = fs::read_to_string(root.join(STATE_FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("active_set")?.as_str().map(str::to_string)
}

fn first_set_or_default(root: &Path) -> Result<String> {
    if let Some(first) = list_sets(root)?.into_iter().next() {
        return Ok(first);
    }
    create_set(root, DEFAULT_SET)?;
    Ok(DEFAULT_SET.to_string())
}

/// Prepares `root` (creating what is missing) and returns the set that must be
/// active in it: `preferred_set`, the remembered one or the first.
pub(super) fn open_active(root: &Path, preferred_set: Option<&str>) -> Result<String> {
    fs::create_dir_all(root.join(SETS_DIR))?;
    let wanted = preferred_set
        .map(str::to_string)
        .or_else(|| read_state(root));
    let active = match wanted {
        Some(name) if set_exists(root, &name) => name,
        Some(name) if preferred_set == Some(name.as_str()) => {
            create_set(root, &name)?;
            name
        }
        _ => first_set_or_default(root)?,
    };
    write_state(root, &active)?;
    Ok(active)
}

impl Store {
    /// Whether the set exists on disk.
    pub fn set_exists(&self, name: &str) -> bool {
        set_exists(&self.lock_root(), name)
    }

    /// Names of all sets, sorted.
    pub fn list_sets(&self) -> Result<Vec<String>> {
        list_sets(&self.lock_root())
    }

    /// Creates an empty set.
    pub fn create_set(&self, name: &str) -> Result<()> {
        create_set(&self.lock_root(), name)
    }

    /// Makes `name` the active set and remembers it in `state.json`.
    pub fn set_active(&self, name: &str) -> Result<()> {
        check_name(name)?;
        let root = self.lock_root();
        if !set_exists(&root, name) {
            return Err(CoreError::SetNotFound(name.to_string()));
        }
        write_state(&root, name)?;
        *self
            .active_lock()
            .write()
            .unwrap_or_else(|e| e.into_inner()) = name.to_string();
        Ok(())
    }

    /// Renames a set; the active set follows the rename.
    pub fn rename_set(&self, from: &str, to: &str) -> Result<()> {
        check_name(from)?;
        check_name(to)?;
        if !self.set_exists(from) {
            return Err(CoreError::SetNotFound(from.to_string()));
        }
        if self.set_exists(to) {
            return Err(CoreError::SetExists(to.to_string()));
        }
        let root = self.root();
        fs::rename(set_dir(&root, from), set_dir(&root, to))?;
        if self.active_set() == from {
            self.set_active(to)?;
        }
        Ok(())
    }

    /// Deletes a set. If it was the active one, another set (or a fresh
    /// `default`) becomes active so there is always exactly one.
    pub fn delete_set(&self, name: &str) -> Result<()> {
        check_name(name)?;
        if !self.set_exists(name) {
            return Err(CoreError::SetNotFound(name.to_string()));
        }
        fs::remove_dir_all(set_dir(&self.root(), name))?;
        if self.active_set() == name {
            let next = first_set_or_default(&self.root())?;
            self.set_active(&next)?;
        }
        Ok(())
    }
}
