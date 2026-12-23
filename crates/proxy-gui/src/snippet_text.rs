//! The Spanish texts around the configuration snippets. They are plain
//! strings, without `egui`, so a test can read them in any system
//! (contracts/snippets.md, «Notas de alcance»).

use proxy_core::snippets::{Caveat, Shell, Tool};

/// Heading of the snippet for `tool`.
pub fn title(tool: Tool) -> &'static str {
    match tool {
        Tool::Node => "Node",
        Tool::Curl => "curl",
        Tool::Python => "Python (requests)",
        Tool::ProxyVariables => "Variables de proxy",
    }
}

/// What every snippet affects, and where to paste it.
pub fn scope_note() -> &'static str {
    "Solo afecta a esta terminal. Pégalo en la terminal de tu app, no en la que ejecuta el proxy."
}

/// The line that goes with one caveat of a snippet.
pub fn caveat(caveat: Caveat) -> &'static str {
    match caveat {
        Caveat::NodeVersion => {
            "Necesita Node 22.21 o 24.5 o posterior: en versiones anteriores Node ignora estas \
             variables y la petición va directa, sin pasar por el proxy."
        }
        Caveat::ReplacesTrustList => {
            "Sustituye (no amplía) la lista de autoridades de confianza: en esa terminal solo se \
             confía en este certificado."
        }
        Caveat::NoRevokeCheck => {
            "Desactiva la comprobación de revocación solo en esa llamada: el certificado local \
             no tiene servidor de revocación."
        }
    }
}

/// The line before the snippets: which syntax they are written in.
pub fn interpreter_note(shell: Shell) -> &'static str {
    match shell {
        Shell::Posix => {
            "Escritos para bash o zsh. Con otro intérprete (`cmd`, `fish`), adapta la sintaxis \
             de las variables."
        }
        Shell::PowerShell => {
            "Escritos para PowerShell. Con otro intérprete (`cmd`, `fish`), adapta la sintaxis \
             de las variables."
        }
    }
}

/// What the card says instead of the snippets when the certificate path
/// cannot be quoted for a shell.
pub fn unsupported_path() -> &'static str {
    "La ruta del certificado tiene caracteres que no se pueden pegar con seguridad en una \
     terminal. Pulsa «Exportar certificado» y usa la copia."
}
