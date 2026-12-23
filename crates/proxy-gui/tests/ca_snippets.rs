//! The Spanish texts around the configuration snippets (contracts/snippets.md,
//! «Notas de alcance», and contracts/ui-behavior.md, «Fragmentos»).

use proxy_core::snippets::{Caveat, Shell, Tool};
use proxy_gui::snippet_text::{caveat, interpreter_note, scope_note, title, unsupported_path};

#[test]
fn every_tool_has_its_own_title() {
    let titles = [
        title(Tool::Node),
        title(Tool::Curl),
        title(Tool::Python),
        title(Tool::ProxyVariables),
    ];
    assert_eq!(
        titles,
        ["Node", "curl", "Python (requests)", "Variables de proxy"]
    );
}

#[test]
fn the_scope_note_says_where_to_paste() {
    let note = scope_note();
    assert!(note.starts_with("Solo afecta a esta terminal."), "{note}");
    assert!(note.contains("no en la que ejecuta el proxy"), "{note}");
}

#[test]
fn each_caveat_says_what_the_user_needs_to_know() {
    let node = caveat(Caveat::NodeVersion);
    assert!(node.contains("22.21") && node.contains("24.5"), "{node}");
    assert!(node.contains("sin pasar por el proxy"), "{node}");

    assert!(caveat(Caveat::ReplacesTrustList).contains("Sustituye"));
    assert!(caveat(Caveat::NoRevokeCheck).contains("revocación"));
}

#[test]
fn the_interpreter_note_names_the_shell_and_asks_to_adapt_the_rest() {
    let posix = interpreter_note(Shell::Posix);
    let powershell = interpreter_note(Shell::PowerShell);
    assert!(posix.starts_with("Escritos para bash o zsh."), "{posix}");
    assert!(
        powershell.starts_with("Escritos para PowerShell."),
        "{powershell}"
    );
    for note in [posix, powershell] {
        assert!(
            note.ends_with("adapta la sintaxis de las variables."),
            "{note}"
        );
        assert!(note.contains("`cmd`") && note.contains("`fish`"), "{note}");
    }
}

#[test]
fn an_unsupported_path_points_to_the_export() {
    let text = unsupported_path();
    assert!(text.contains("caracteres que no se pueden pegar"), "{text}");
    assert!(text.contains("Exportar certificado"), "{text}");
}
