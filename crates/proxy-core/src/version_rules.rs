//! Which version the app says it is: pure rules, shared with the build script
//! (`build.rs` includes this very file), so what is tested is what runs.

/// Cleans the text of a version: no blanks around it and no `v` of a release
/// tag (`v0.1.9` → `0.1.9`). Only a `v` followed by a digit is a tag's: any
/// other text is kept whole. Nothing but blanks is no version at all.
pub fn clean(raw: &str) -> Option<String> {
    let text = raw.trim();
    if text.is_empty() {
        return None;
    }
    let text = match text.strip_prefix('v') {
        Some(rest) if rest.starts_with(|c: char| c.is_ascii_digit()) => rest,
        _ => text,
    };
    Some(text.to_string())
}

/// The first source that holds a usable version, or `fallback` (the version
/// written in `Cargo.toml`) when none does.
pub fn choose(sources: &[Option<String>], fallback: &str) -> String {
    sources
        .iter()
        .flatten()
        .find_map(|source| clean(source))
        .unwrap_or_else(|| fallback.to_string())
}
