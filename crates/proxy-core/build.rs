//! Works out the version the app reports and hands it to the compiler as
//! `APP_VERSION`, so a release says the version of its tag instead of the one
//! written in `Cargo.toml` (which nobody bumps on each release).
//!
//! In order of preference:
//! 1. `APP_VERSION` in the environment, to force one.
//! 2. The tag being built in CI (`GITHUB_REF=refs/tags/v0.1.9`).
//! 3. `git describe` (`v0.1.9`, or `v0.1.9-3-g565e087` three commits later).
//! 4. The version of `Cargo.toml`, when there is no tag nor git.

use std::path::Path;
use std::process::Command;

#[path = "src/version_rules.rs"]
mod version_rules;

fn main() {
    println!("cargo:rerun-if-env-changed=APP_VERSION");
    println!("cargo:rerun-if-env-changed=GITHUB_REF");
    watch_git();

    let forced = std::env::var("APP_VERSION").ok();
    let tag = std::env::var("GITHUB_REF")
        .ok()
        .and_then(|reference| reference.strip_prefix("refs/tags/").map(str::to_string));
    let described = git(&["describe", "--tags", "--match", "v[0-9]*"]);
    let cargo = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();

    let version = version_rules::choose(&[forced, tag, described], &cargo);
    println!("cargo:rustc-env=APP_VERSION={version}");
}

/// Runs `git` here; `None` if it is not installed, this is no repository or
/// the command fails (for example, there is no tag yet).
fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Builds again when the checkout moves: a new commit or a new tag.
fn watch_git() {
    let places = [
        ("--git-dir", "HEAD"),
        ("--git-common-dir", "refs"),
        ("--git-common-dir", "packed-refs"),
    ];
    for (flag, name) in places {
        if let Some(dir) = git(&["rev-parse", flag]) {
            let path = Path::new(&dir).join(name);
            // A path that does not exist counts as changed on every build.
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
}
