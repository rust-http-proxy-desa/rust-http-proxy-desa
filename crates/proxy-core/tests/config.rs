use std::ffi::OsString;
use std::path::PathBuf;

use proxy_core::config::home_dir_with;

fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<OsString> + 'a {
    move |name| {
        pairs
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| OsString::from(v))
    }
}

#[test]
fn macos_and_linux_use_home() {
    assert_eq!(
        home_dir_with(env(&[("HOME", "/Users/ana")])),
        PathBuf::from("/Users/ana")
    );
}

#[test]
fn windows_falls_back_to_userprofile() {
    let home = home_dir_with(env(&[("USERPROFILE", r"C:\Users\ana")]));
    assert_eq!(home, PathBuf::from(r"C:\Users\ana"));
}

#[test]
fn an_empty_home_is_skipped_and_nothing_set_means_the_current_directory() {
    let home = home_dir_with(env(&[("HOME", ""), ("USERPROFILE", "/u")]));
    assert_eq!(home, PathBuf::from("/u"));
    assert_eq!(home_dir_with(env(&[])), PathBuf::from("."));
}

#[test]
fn home_wins_when_both_are_set() {
    let home = home_dir_with(env(&[("HOME", "/h"), ("USERPROFILE", "/u")]));
    assert_eq!(home, PathBuf::from("/h"));
}
