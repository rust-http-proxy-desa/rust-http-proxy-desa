//! Quoting of the certificate path for a POSIX shell and for PowerShell
//! (contracts/snippets.md, «Entrecomillado»).

use std::path::Path;

use proxy_core::snippets::{generate, quote_posix, quote_powershell, Shell, SnippetError};

#[test]
fn posix_quoting_follows_the_table_of_the_contract() {
    let cases = [
        ("a b", "'a b'"),
        ("it's", "'it'\\''s'"),
        ("$HOME", "'$HOME'"),
        ("`x`", "'`x`'"),
        ("a\"b", "'a\"b'"),
        ("a\\b", "'a\\b'"),
        ("ñ", "'ñ'"),
    ];
    for (input, expected) in cases {
        assert_eq!(quote_posix(input), expected, "quoting {input:?}");
    }
}

#[test]
fn powershell_quoting_doubles_every_kind_of_single_quote() {
    let cases = [
        ("it's", "'it''s'"),
        ("Ana’s", "'Ana’’s'"),
        ("a‘b", "'a‘‘b'"),
        ("a‚b", "'a‚‚b'"),
        ("a‛b", "'a‛‛b'"),
        ("$env:X", "'$env:X'"),
    ];
    for (input, expected) in cases {
        assert_eq!(quote_powershell(input), expected, "quoting {input:?}");
    }
}

#[test]
fn a_path_with_a_control_character_is_refused() {
    for path in [
        "/tmp/a\nb/ca-cert.pem",
        "/tmp/a\tb/ca-cert.pem",
        "/tmp/a\u{7f}b",
    ] {
        for shell in [Shell::Posix, Shell::PowerShell] {
            let result = generate(shell, Path::new(path), 8080);
            assert!(
                matches!(result, Err(SnippetError::UnsupportedPath)),
                "{path:?} on {shell:?} gave {result:?}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn a_path_that_is_not_utf8_is_refused() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let path = Path::new(OsStr::from_bytes(b"/tmp/\xff\xfe/ca-cert.pem"));
    let result = generate(Shell::Posix, path, 8080);
    assert!(matches!(result, Err(SnippetError::UnsupportedPath)));
}

/// What a real `sh` makes of the quoted text is the text that was quoted.
#[cfg(unix)]
#[test]
fn the_shell_gets_back_exactly_what_was_quoted() {
    use std::process::Command;

    let inputs = [
        "a b",
        "it's",
        "$HOME",
        "`x`",
        "a\"b",
        "a\\b",
        "ñ",
        "it's a $HOME `x` \"y\" \\z ñ",
        "/home/ana/it's mine/ca-cert.pem",
    ];
    for input in inputs {
        let output = Command::new("sh")
            .args(["-c", &format!("printf %s {}", quote_posix(input))])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            input,
            "round trip of {input:?}"
        );
    }
}
