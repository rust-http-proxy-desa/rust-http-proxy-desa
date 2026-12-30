//! Where the data folder is (spec 009): the remembered choice, what choosing
//! another one would do, and the copy of everything saved.
//!
//! The choice is kept in the configuration folder, which never moves.

use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::key::RequestKey;
use crate::store::sets::is_valid_set_name;
use crate::store::{write_atomic, OVERRIDES_DIR, RESPONSES_DIR, SETS_DIR, STATE_FILE};

/// File of the configuration folder that remembers the choice.
pub const SETTINGS_FILE: &str = "settings.json";
/// Where a copy is prepared inside the destination, before it counts.
const STAGING_DIR: &str = ".http-proxy-copy";
const TARGETS_FILE: &str = "targets.json";
const ENDPOINTS_FILE: &str = "endpoints.json";
use crate::store::mock::MOCK_FILE;

#[derive(Serialize, Deserialize)]
struct Settings {
    data_dir: PathBuf,
}

/// The folder to use at startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub dir: PathBuf,
    /// The remembered folder that could not be used, if any.
    pub unavailable: Option<PathBuf>,
}

/// Why a folder cannot be chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The path is empty, relative or goes through `..`.
    NotAbsolute,
    /// It contains the folder in use or is inside it.
    Nested,
    /// It would mix the data with the private key of the certificate.
    Config,
    /// It has a `sets` or a `state.json` of something else.
    Foreign,
    /// It cannot be created or written (the reason).
    NotWritable(String),
}

/// What choosing a folder would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// It is the folder in use.
    Same,
    Refused(Refusal),
    /// It already has data, which is used as it is.
    UseExisting,
    /// Everything saved is copied into it.
    Copy,
}

/// The remembered folder if it can be used, `default_dir` otherwise. It
/// creates nothing: an unplugged disk must not look like an empty cache.
pub fn resolve(config_dir: &Path, default_dir: &Path) -> Resolved {
    let remembered = fs::read(config_dir.join(SETTINGS_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Settings>(&bytes).ok())
        .map(|settings| settings.data_dir)
        .filter(|dir| dir.is_absolute());
    match remembered {
        Some(dir) if dir.is_dir() && has_data(&dir) && writable(&dir).is_ok() => Resolved {
            dir,
            unavailable: None,
        },
        unavailable => Resolved {
            dir: default_dir.to_path_buf(),
            unavailable,
        },
    }
}

/// Remembers `dir`; `None` forgets the choice, which means the default.
pub fn save_preference(config_dir: &Path, dir: Option<&Path>) -> Result<()> {
    let path = config_dir.join(SETTINGS_FILE);
    match dir {
        Some(dir) => {
            let settings = Settings {
                data_dir: dir.to_path_buf(),
            };
            write_atomic(&path, &serde_json::to_vec_pretty(&settings)?)
        }
        None => match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        },
    }
}

/// What choosing `candidate` would do while `current` is in use. It leaves
/// nothing behind.
pub fn inspect(candidate: &Path, current: &Path, config_dir: &Path) -> Plan {
    let refused = Plan::Refused;
    if !candidate.is_absolute() || candidate.components().any(|c| c == Component::ParentDir) {
        return refused(Refusal::NotAbsolute);
    }
    let candidate = real_path(candidate);
    let inside_current = within(&candidate, current);
    let around_current = within(current, &candidate);
    if inside_current && around_current {
        return Plan::Same;
    }
    if inside_current || around_current {
        return refused(Refusal::Nested);
    }
    if within(&candidate, config_dir) || within(config_dir, &candidate) {
        return refused(Refusal::Config);
    }
    let data = has_data(&candidate);
    let taken = [STATE_FILE, SETS_DIR]
        .iter()
        .any(|name| candidate.join(name).symlink_metadata().is_ok());
    if !data && taken {
        return refused(Refusal::Foreign);
    }
    if let Err(e) = writable(&candidate) {
        return refused(Refusal::NotWritable(e.to_string()));
    }
    if data {
        Plan::UseExisting
    } else {
        Plan::Copy
    }
}

/// Whether `dir` holds data of the app. Neither sign is enough by itself: a
/// shared repository may lack `state.json` or the empty folders.
fn has_data(dir: &Path) -> bool {
    let state = fs::read(dir.join(STATE_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|value| value.get("active_set").is_some_and(|set| set.is_string()));
    state
        || fs::read_dir(dir.join(SETS_DIR)).is_ok_and(|sets| {
            sets.flatten().any(|set| {
                [
                    RESPONSES_DIR,
                    OVERRIDES_DIR,
                    TARGETS_FILE,
                    ENDPOINTS_FILE,
                    MOCK_FILE,
                ]
                .iter()
                .any(|name| set.path().join(name).exists())
            })
        })
}

/// `path` with its existing part resolved (links, and `.`).
fn real_path(path: &Path) -> PathBuf {
    for ancestor in path.ancestors() {
        if let (Ok(real), Ok(rest)) = (ancestor.canonicalize(), path.strip_prefix(ancestor)) {
            return if rest.as_os_str().is_empty() {
                real
            } else {
                real.join(rest)
            };
        }
    }
    path.to_path_buf()
}

fn probe_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        ".http-proxy-probe-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Creates a file in `dir` and leaves it there for the caller to remove.
fn create_probe(dir: &Path) -> io::Result<PathBuf> {
    let path = dir.join(probe_name());
    fs::File::options()
        .write(true)
        .create_new(true)
        .open(&path)?
        .write_all(b"probe")?;
    Ok(path)
}

/// Whether `inner` is `outer` or is inside it. A probe file answers it even
/// when the two are written differently (letter case, links).
fn within(inner: &Path, outer: &Path) -> bool {
    let inner = real_path(inner);
    if !outer.is_dir() {
        return inner.starts_with(real_path(outer));
    }
    let Ok(probe) = create_probe(outer) else {
        return inner.starts_with(real_path(outer));
    };
    let found = probe
        .file_name()
        .is_some_and(|name| inner.ancestors().any(|dir| dir.join(name).exists()));
    // Nothing to do if it cannot be removed: it is empty of meaning.
    let _ = fs::remove_file(probe);
    found
}

/// Whether files can be written in `dir`, or in the folder it would be created
/// in when it does not exist yet.
fn writable(dir: &Path) -> io::Result<()> {
    let existing = dir
        .ancestors()
        .find(|ancestor| ancestor.symlink_metadata().is_ok())
        .unwrap_or(dir);
    if !existing.is_dir() {
        return Err(io::Error::other("not a folder"));
    }
    fs::remove_file(create_probe(existing)?)
}

/// Copies everything saved in `from` into `to`, which must have no data. The
/// copy is prepared apart and appears complete or not at all; `from` is not
/// changed.
pub fn copy_data(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    let staging = to.join(STAGING_DIR);
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    let result = prepare(from, &staging).and_then(|()| publish(from, &staging, to));
    // What is left after a failure is not data; a retry removes it too.
    let _ = fs::remove_dir_all(&staging);
    result
}

fn publish(from: &Path, staging: &Path, to: &Path) -> Result<()> {
    let sets = to.join(SETS_DIR);
    fs::rename(staging.join(SETS_DIR), &sets)?;
    let state = fs::read(from.join(STATE_FILE))
        .map_err(Into::into)
        .and_then(|bytes| write_atomic(&to.join(STATE_FILE), &bytes));
    if state.is_err() {
        // It was not there before the rename, so nothing of the user is lost.
        let _ = fs::remove_dir_all(sets);
    }
    state
}

fn prepare(from: &Path, staging: &Path) -> Result<()> {
    let sets = staging.join(SETS_DIR);
    fs::create_dir_all(&sets)?;
    for set in fs::read_dir(from.join(SETS_DIR))? {
        let set = set?;
        let name = set.file_name();
        if !set.file_type()?.is_dir() || !name.to_str().is_some_and(is_valid_set_name) {
            continue;
        }
        let target = sets.join(&name);
        fs::create_dir_all(&target)?;
        copy_file(&set.path().join(TARGETS_FILE), &target.join(TARGETS_FILE))?;
        copy_file(
            &set.path().join(ENDPOINTS_FILE),
            &target.join(ENDPOINTS_FILE),
        )?;
        copy_file(&set.path().join(MOCK_FILE), &target.join(MOCK_FILE))?;
        for dir in [RESPONSES_DIR, OVERRIDES_DIR] {
            fs::create_dir_all(target.join(dir))?;
            let entries = match fs::read_dir(set.path().join(dir)) {
                Ok(entries) => entries,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            for entry in entries {
                let entry = entry?;
                let file = entry.file_name();
                let ours = file
                    .to_str()
                    .and_then(|n| n.strip_suffix(".json"))
                    .and_then(RequestKey::parse)
                    .is_some();
                if ours {
                    copy_file(&entry.path(), &target.join(dir).join(&file))?;
                }
            }
        }
    }
    Ok(())
}

/// Copies a regular file; links and missing files are skipped.
fn copy_file(from: &Path, to: &Path) -> Result<()> {
    match from.symlink_metadata() {
        Ok(data) if data.is_file() => {
            fs::copy(from, to)?;
            Ok(())
        }
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}
