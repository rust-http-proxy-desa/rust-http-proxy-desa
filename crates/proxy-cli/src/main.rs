//! Command-line interface of the caching proxy.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use proxy_core::api::{Event, WarningKind};
use proxy_core::snippets::{self, Caveat, Shell, SnippetError, Tool};
use proxy_core::store::sets::is_valid_set_name;
use proxy_core::store::{Kind, Store};
use proxy_core::tls::LocalCa;
use proxy_core::{Core, Mode, ProxyConfig, StartError};

const EXIT_USAGE: u8 = 1;
const EXIT_START_FAILED: u8 = 2;

#[derive(Parser)]
#[command(
    name = "proxy-cli",
    version = proxy_core::VERSION,
    about = "Local caching HTTP proxy (listens on 127.0.0.1 only)"
)]
struct Cli {
    /// Directory with the cache sets [default: the one chosen in the app, or
    /// ~/.http-proxy/data]
    #[arg(long, global = true)]
    data_dir: Option<PathBuf>,
    /// Directory with the local CA [default: ~/.http-proxy/config]
    #[arg(long, global = true)]
    config_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the proxy until Ctrl-C
    Run(RunArgs),
    /// Manage the local CA used for HTTPS
    Ca {
        #[command(subcommand)]
        action: CaAction,
    },
    /// Manage cache sets
    Sets {
        #[command(subcommand)]
        action: SetsAction,
    },
    /// Inspect stored responses
    Responses {
        #[command(subcommand)]
        action: ResponsesAction,
    },
}

#[derive(Args)]
struct RunArgs {
    /// TCP port to listen on (always on 127.0.0.1)
    #[arg(long, default_value_t = proxy_core::config::DEFAULT_PORT)]
    port: u16,
    /// record | replay | fallback | refresh | selective | passthrough
    #[arg(long, default_value = "passthrough")]
    mode: Mode,
    /// Set to activate (created if missing)
    #[arg(long)]
    set: Option<String>,
}

#[derive(Subcommand)]
enum CaAction {
    /// Write the public CA certificate (PEM) to a file
    Export { path: PathBuf },
    /// Print snippets that make Node, curl and Python use the proxy and trust its CA
    Env {
        /// Port the proxy listens on
        #[arg(long, default_value_t = proxy_core::config::DEFAULT_PORT)]
        port: u16,
        /// Syntax of the snippets [default: powershell on Windows, posix elsewhere]
        #[arg(long, value_enum)]
        shell: Option<ShellArg>,
    },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum ShellArg {
    Posix,
    Powershell,
}

#[derive(Subcommand)]
enum SetsAction {
    List,
    Create { name: String },
    Delete { name: String },
}

#[derive(Subcommand)]
enum ResponsesAction {
    List {
        #[arg(long)]
        set: Option<String>,
    },
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            let _ = e.print();
            return ExitCode::from(if e.use_stderr() { EXIT_USAGE } else { 0 });
        }
    };
    let config_dir = cli
        .config_dir
        .unwrap_or_else(proxy_core::config::default_config_dir);
    let chosen = cli.data_dir;
    // Looked up only by the commands that read the data, so the others do not
    // warn about a folder they never open.
    let data_dir = || chosen.unwrap_or_else(|| remembered_data_dir(&config_dir));
    match cli.command {
        Cmd::Run(args) => {
            let data_dir = data_dir();
            run(args, data_dir, config_dir)
        }
        Cmd::Ca { action } => ca(action, &config_dir),
        Cmd::Sets { action } => sets(action, &data_dir()),
        Cmd::Responses {
            action: ResponsesAction::List { set },
        } => responses_list(&data_dir(), set),
    }
}

/// The data folder chosen in the app, or the default one with a warning when it
/// is not available.
fn remembered_data_dir(config_dir: &std::path::Path) -> PathBuf {
    let default = proxy_core::config::default_data_dir();
    let resolved = proxy_core::location::resolve(config_dir, &default);
    if let Some(missing) = resolved.unavailable {
        eprintln!(
            "warning: data folder {} is not available; using {}",
            missing.display(),
            default.display()
        );
    }
    resolved.dir
}

fn run(args: RunArgs, data_dir: PathBuf, config_dir: PathBuf) -> ExitCode {
    if let Some(set) = &args.set {
        if !is_valid_set_name(set) {
            eprintln!("invalid set name `{set}`: use 1-64 characters from [A-Za-z0-9._-]");
            return ExitCode::from(EXIT_USAGE);
        }
    }
    let mut config = ProxyConfig::new(data_dir, config_dir);
    config.port = args.port;
    config.initial_mode = args.mode;
    config.initial_set = args.set;

    let handle = match Core::start(config, None) {
        Ok(handle) => handle,
        Err(e @ (StartError::PortInUse(_) | StartError::Bind { .. } | StartError::Core(_))) => {
            eprintln!("could not start: {e}");
            return ExitCode::from(EXIT_START_FAILED);
        }
    };
    eprintln!("listening on {} (mode: {})", handle.local_addr(), args.mode);

    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("could not start: {e}");
            return ExitCode::from(EXIT_START_FAILED);
        }
    };
    runtime.block_on(async {
        let mut ctrl_c = std::pin::pin!(tokio::signal::ctrl_c());
        loop {
            tokio::select! {
                _ = &mut ctrl_c => break,
                _ = tokio::time::sleep(Duration::from_millis(50)) => {
                    while let Some(event) = handle.try_recv() {
                        print_event(&event);
                    }
                }
            }
        }
    });
    handle.shutdown();
    ExitCode::SUCCESS
}

fn print_event(event: &Event) {
    match event {
        Event::Traffic(t) => {
            let status = t.status.map_or_else(|| "-".to_string(), |s| s.to_string());
            println!(
                "{} {} {} {} {}",
                t.mode,
                t.source.as_str(),
                status,
                t.method,
                t.url
            );
            if t.url_warning {
                eprintln!(
                    "warning: {} looks like it carries a secret in its parameters",
                    t.url
                );
            }
        }
        Event::Warning { kind, message } => {
            let label = match kind {
                WarningKind::BodyTooLarge => "body too large",
                WarningKind::UrlLooksSecret => "url looks secret",
                WarningKind::CaRejectedByClient => "client rejected the certificate",
                WarningKind::CorruptEntry => "corrupt entry",
                WarningKind::CommandFailed => "command failed",
                WarningKind::CorruptTargets => "corrupt targets file",
                WarningKind::CorruptEndpoints => "corrupt endpoints file",
                WarningKind::CorruptMockEndpoints => "corrupt mock endpoints file",
                WarningKind::UpstreamCertificateRejected => "server certificate not trusted",
            };
            eprintln!("warning ({label}): {message}");
        }
        _ => {}
    }
}

fn ca(action: CaAction, config_dir: &std::path::Path) -> ExitCode {
    match action {
        CaAction::Export { path } => ca_export(config_dir, &path),
        CaAction::Env { port, shell } => {
            let shell = match shell {
                Some(ShellArg::Posix) => Shell::Posix,
                Some(ShellArg::Powershell) => Shell::PowerShell,
                None => Shell::current(),
            };
            ca_env(config_dir, port, shell)
        }
    }
}

/// Prints the snippets to paste in the terminal of the app, each one with its
/// title, scope and caveats as comments. It runs nothing and never mentions
/// the private key.
fn ca_env(config_dir: &std::path::Path, port: u16, shell: Shell) -> ExitCode {
    let ca = match LocalCa::load_or_create(config_dir) {
        Ok(ca) => ca,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(EXIT_START_FAILED);
        }
    };
    let snippets = match snippets::generate(shell, ca.cert_path(), port) {
        Ok(snippets) => snippets,
        Err(SnippetError::UnsupportedPath) => {
            eprintln!(
                "error: the certificate path cannot be pasted safely in a shell; \
                 use `proxy-cli ca export <file>` and use the copy"
            );
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let blocks: Vec<String> = snippets
        .iter()
        .map(|snippet| {
            let mut lines = vec![
                format!("# {}", snippet_title(snippet.tool)),
                "# Affects this terminal only. Paste it in your app's terminal, not in the one \
                 running the proxy."
                    .to_string(),
            ];
            lines.extend(
                snippet
                    .caveats
                    .iter()
                    .map(|caveat| format!("# {}", caveat_note(*caveat))),
            );
            lines.push(snippet.text.clone());
            lines.join("\n")
        })
        .collect();
    println!("{}", blocks.join("\n\n"));
    ExitCode::SUCCESS
}

fn snippet_title(tool: Tool) -> &'static str {
    match tool {
        Tool::Node => "Node",
        Tool::Curl => "curl",
        Tool::Python => "Python (requests)",
        Tool::ProxyVariables => "Proxy variables",
    }
}

fn caveat_note(caveat: Caveat) -> &'static str {
    match caveat {
        Caveat::NodeVersion => {
            "Needs Node 22.21 or 24.5+: older versions ignore these variables and bypass the proxy."
        }
        Caveat::ReplacesTrustList => {
            "Replaces (does not extend) the trusted authorities for that command or terminal."
        }
        Caveat::NoRevokeCheck => {
            "Skips revocation checking for this call: the local certificate has no revocation server."
        }
    }
}

fn ca_export(config_dir: &std::path::Path, path: &std::path::Path) -> ExitCode {
    let ca = match LocalCa::load_or_create(config_dir) {
        Ok(ca) => ca,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(EXIT_START_FAILED);
        }
    };
    match ca.export(path) {
        Ok(()) => {
            eprintln!("certificate written to {}", path.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(EXIT_START_FAILED)
        }
    }
}

fn open_store(data_dir: &std::path::Path, set: Option<&str>) -> Result<Store, ExitCode> {
    Store::open(data_dir, set).map_err(|e| {
        eprintln!("error: {e}");
        ExitCode::from(EXIT_START_FAILED)
    })
}

fn sets(action: SetsAction, data_dir: &std::path::Path) -> ExitCode {
    let store = match open_store(data_dir, None) {
        Ok(store) => store,
        Err(code) => return code,
    };
    let result = match action {
        SetsAction::List => store.list_sets().map(|names| {
            let active = store.active_set();
            for name in names {
                println!("{}{name}", if name == active { "* " } else { "  " });
            }
        }),
        SetsAction::Create { name } => store.create_set(&name),
        SetsAction::Delete { name } => store.delete_set(&name),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(EXIT_USAGE)
        }
    }
}

fn responses_list(data_dir: &std::path::Path, set: Option<String>) -> ExitCode {
    let store = match open_store(data_dir, None) {
        Ok(store) => store,
        Err(code) => return code,
    };
    let set = set.unwrap_or_else(|| store.active_set());
    if !store.set_exists(&set) {
        eprintln!("error: set `{set}` does not exist");
        return ExitCode::from(EXIT_USAGE);
    }
    let keys = match store.keys(&set) {
        Ok(keys) => keys,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(EXIT_START_FAILED);
        }
    };
    for key in keys {
        let edited = matches!(store.read(&set, Kind::Edited, &key), Ok(Some(_)));
        match store
            .read(&set, Kind::Recorded, &key)
            .ok()
            .flatten()
            .or_else(|| store.read(&set, Kind::Edited, &key).ok().flatten())
        {
            Some(entry) => println!(
                "{} {} {} {}{}",
                &key.as_str()[..12],
                entry.response.status,
                entry.request.method,
                entry.request.url,
                if edited { " [edited]" } else { "" }
            ),
            None => println!("{} (unreadable)", &key.as_str()[..12]),
        }
    }
    ExitCode::SUCCESS
}
