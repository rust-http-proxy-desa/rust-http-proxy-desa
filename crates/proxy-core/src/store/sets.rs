//! Named cache sets (FR-021, FR-022).

use std::fs;

use super::{Store, DEFAULT_SET, OVERRIDES_DIR, RESPONSES_DIR};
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

impl Store {
    /// Whether the set exists on disk.
    pub fn set_exists(&self, name: &str) -> bool {
        is_valid_set_name(name) && self.set_dir(name).is_dir()
    }

    /// Names of all sets, sorted.
    pub fn list_sets(&self) -> Result<Vec<String>> {
        let mut names: Vec<String> = fs::read_dir(self.sets_dir())?
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| is_valid_set_name(n))
            .collect();
        names.sort();
        Ok(names)
    }

    /// Creates an empty set.
    pub fn create_set(&self, name: &str) -> Result<()> {
        check_name(name)?;
        if self.set_exists(name) {
            return Err(CoreError::SetExists(name.to_string()));
        }
        let dir = self.set_dir(name);
        fs::create_dir_all(dir.join(RESPONSES_DIR))?;
        fs::create_dir_all(dir.join(OVERRIDES_DIR))?;
        Ok(())
    }

    /// Makes `name` the active set and remembers it in `state.json`.
    pub fn set_active(&self, name: &str) -> Result<()> {
        check_name(name)?;
        if !self.set_exists(name) {
            return Err(CoreError::SetNotFound(name.to_string()));
        }
        self.write_state(name)?;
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
        fs::rename(self.set_dir(from), self.set_dir(to))?;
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
        fs::remove_dir_all(self.set_dir(name))?;
        if self.active_set() == name {
            let next = self.first_set_or_default()?;
            self.set_active(&next)?;
        }
        Ok(())
    }

    pub(crate) fn first_set_or_default(&self) -> Result<String> {
        if let Some(first) = self.list_sets()?.into_iter().next() {
            return Ok(first);
        }
        self.create_set(DEFAULT_SET)?;
        Ok(DEFAULT_SET.to_string())
    }
}
