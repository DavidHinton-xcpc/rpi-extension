//! A terminal frontend over the existing native RPC session service.

// Route extension-local Rust allocations through mimalloc.
#[cfg(all(unix, not(target_env = "musl")))]
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod app;
mod appearance;
mod attachment;
mod changelog;
mod durable;
mod footer;
mod initial;
mod launch;
mod live_commands;
mod options_picker;
mod plugin;
mod provider_auth;
mod provider_menu;
mod registry_owner;
mod remote;
mod resource_browser;
mod session;
mod session_export;
mod session_menu;
mod suggestion;
mod tree;
mod ui;
mod updates;

use std::ffi::OsString;
use std::path::PathBuf;

use launch::LaunchOptions;

const HELP: &str = "Usage: rpi-tui [--rpi PATH] [--registry PATH] [--session-dir PATH]\n\
    \x20              [--resume | --continue | --session ID_OR_FILE | --session-id ID | --fork ID_OR_FILE]\n\
    \x20              [--fork-entry ID [--fork-position at|before]]\n\
    \x20              [--host-area NAME | --connect ADDRESS] [--mini | --no-session]\n\
    \x20              [--host-socket PATH] [--token TOKEN] [--tui-mode regular|fullscreen]\n\
    \x20              [--name TITLE] [--theme NAME_OR_FILE] [--no-themes] [--verbose]\n\
    \x20              [--timeout SECONDS] [--stream-idle-timeout SECONDS]\n\
    \x20              [--provider NAME] [--model MODEL] [--models PATTERNS] [--base-url URL] [--api-key KEY]\n\
    \x20              [--thinking LEVEL] [--system-prompt TEXT] [--append-system-prompt TEXT]...\n\
    \x20              [--resource-config FILE | --resource-transition FILE] [--tui-footer full|context|hidden|auto]\n\
    \x20              [@FILE ...] [MESSAGE ...]\n\
    Run in the project directory. Use /help inside the terminal.";

#[derive(Default)]
enum Open {
    #[default]
    New,
    Picker,
    Saved(String),
    Selector(String),
    ExactFile {
        id: String,
        path: PathBuf,
    },
    Latest,
    Fork {
        selector: String,
        entry: Option<String>,
        at: bool,
    },
    Transition(String, rpi_extcore::resources::ResourceTransition),
    Area(String),
    SelectedArea {
        name: String,
        host: String,
        agent: String,
        session: String,
    },
    Remote(String),
}

struct Options {
    native: PathBuf,
    project: Option<PathBuf>,
    registry: PathBuf,
    custom_registry: bool,
    reservation: Option<registry_owner::Reservation>,
    launcher_session: Option<String>,
    launch: LaunchOptions,
    token: Option<String>,
    host_socket: Option<PathBuf>,
    open: Open,
    fullscreen: bool,
}

impl Default for Options {
    fn default() -> Self {
        let registry = rpi_extcore::registry::default_path();
        let registry = registry
            .parent()
            .and_then(std::path::Path::parent)
            .unwrap_or_else(|| std::path::Path::new("."))
            .join(".rpi-tui")
            .join("sessions.json");
        Self {
            native: PathBuf::from("rpi"),
            project: None,
            registry,
            custom_registry: false,
            reservation: None,
            launcher_session: None,
            launch: LaunchOptions::default(),
            token: None,
            host_socket: None,
            open: Open::New,
            fullscreen: true,
        }
    }
}

pub fn run_cli(args: impl IntoIterator<Item = OsString>) -> Result<(), String> {
    let mut options = Options::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if options.launch.parse_option(&arg, &mut args)? {
            continue;
        }
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("{} requires a value", arg.to_string_lossy()))
        };
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!("{HELP}");
                return Ok(());
            }
            Some("--version" | "-V") => {
                println!("rpi-tui {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("--rpi") => options.native = value()?.into(),
            Some("--registry") => {
                options.registry = value()?.into();
                options.custom_registry = true;
            }
            Some("--connect") => options.set_open(Open::Remote(option_text(value()?)?))?,
            Some("--token") => options.token = Some(option_text(value()?)?),
            Some("--resume") => options.set_open(Open::Picker)?,
            Some("--session-id") => options.set_open(Open::Saved(option_text(value()?)?))?,
            Some("--host-area") if cfg!(target_os = "macos") => {
                options.set_open(Open::Area(option_text(value()?)?))?;
            }
            Some("--host-area") => return Err(
                "--host-area requires a macOS native Host; use --host-socket for a local Unix Host"
                    .into(),
            ),
            Some("--host-socket") => options.host_socket = Some(value()?.into()),
            _ if !arg.as_encoded_bytes().starts_with(b"-") || arg == "-" => {
                options.launch.initial.push(arg)?
            }
            _ => {
                return Err(format!(
                    "unknown option {}; use --help",
                    arg.to_string_lossy()
                ))
            }
        }
    }
    options.finish_launch()?;
    #[cfg(windows)]
    {
        terminal_thread()
            .spawn(move || run_standalone(options))
            .map_err(|error| error.to_string())?
            .join()
            .map_err(|_| "terminal worker panicked".to_owned())?
    }
    #[cfg(not(windows))]
    run_standalone(options)
}

// The thread calling block_on polls the input and submission futures.
// On Windows the default main stack can overflow on the first prompt.
// Use the native CLI's stack budget for both terminal entry points.
fn terminal_thread() -> std::thread::Builder {
    let builder = std::thread::Builder::new().name("rpi-tui".into());
    #[cfg(windows)]
    let builder = builder.stack_size(8 * 1024 * 1024);
    builder
}

fn run_standalone(options: Options) -> Result<(), String> {
    if matches!(options.open, Open::Remote(_)) {
        if options.host_socket.is_some()
            || options.launch.resource_config.is_some()
            || options.launch.session_dir.is_some()
            || options.launch.native != Default::default()
            || options.launch.child != Default::default()
        {
            return Err("remote startup options must be configured on rpi-server".into());
        }
        return runtime()?.block_on(app::run(options, terminal_signal()));
    }
    if options.token.is_some() {
        return Err("--token requires --connect".into());
    }
    registry_owner::run(options, terminal_signal())
}

impl Options {
    fn project_dir(&self) -> Result<PathBuf, String> {
        match &self.project {
            Some(project) => Ok(project.clone()),
            None => std::env::current_dir().map_err(|error| error.to_string()),
        }
    }

    fn finish_launch(&mut self) -> Result<(), String> {
        if let Some(fullscreen) = self.launch.fullscreen {
            self.fullscreen = fullscreen;
        }
        if let Some(selected) = self.launch.selection.take() {
            self.set_open(selected)?;
        }
        self.launch.child.name_fork =
            self.launch.child.name.is_some() && matches!(self.open, Open::Fork { .. });
        if self.launch.fork_entry.is_some() || self.launch.fork_at.is_some() {
            let Open::Fork {
                selector,
                entry,
                at,
            } = &mut self.open
            else {
                return Err("--fork-entry and --fork-position require --fork".into());
            };
            if self.launch.native.no_session || selector.is_empty() {
                return Err("An explicit fork entry requires a saved source session".into());
            }
            *entry = Some(
                self.launch
                    .fork_entry
                    .take()
                    .ok_or("--fork-position requires --fork-entry")?,
            );
            *at = self.launch.fork_at.unwrap_or(false);
        }
        if let Some(directory) = self.launch.session_dir.as_ref() {
            if directory.is_relative() {
                self.launch.session_dir = Some(self.project_dir()?.join(directory));
            }
        } else if let Open::Selector(selector) | Open::Fork { selector, .. } = &self.open {
            let path = std::path::Path::new(selector);
            if path.is_file() {
                let path = path.canonicalize().map_err(|e| e.to_string())?;
                self.launch.session_dir = Some(
                    path.parent()
                        .and_then(|p| p.parent())
                        .ok_or("Invalid native session path")?
                        .to_owned(),
                );
            }
        }
        let shared =
            self.host_socket.is_some() || matches!(self.open, Open::Area(_) | Open::Remote(_));
        if shared && (self.launch.resource_config.is_some() || self.launch.transition.is_some()) {
            return Err("resource startup is managed on the shared Host".into());
        }
        if self.host_socket.is_some() && matches!(self.open, Open::Area(_)) {
            return Err("choose one local Host transport".into());
        }
        if let Some(path) = self.launch.transition.take() {
            let id = match &self.open {
                Open::Saved(id) | Open::Selector(id) => id.clone(),
                _ => {
                    return Err(
                        "resource transition requires an explicit existing session ID".into(),
                    )
                }
            };
            if self.launch.child.name.is_some() || !self.launch.initial.is_empty() {
                return Err("resource transition cannot include a name or startup prompt".into());
            }
            if self.launch.resource_config.is_some() || self.launch.native.no_session {
                return Err(
                    "resource transition conflicts with exact config or ephemeral mode".into(),
                );
            }
            self.open = Open::Transition(id, launch::read_resource_file(&path)?);
        }
        if let Some(path) = self.launch.resource_config.take() {
            if self.host_socket.is_some() || matches!(self.open, Open::Area(_)) {
                return Err("configure exact resources on the shared Host".into());
            }
            self.launch.native.required_resources = Some(launch::read_resource_config(&path)?);
        }
        Ok(())
    }
    fn set_open(&mut self, open: Open) -> Result<(), String> {
        if !matches!(self.open, Open::New) {
            return Err("choose one of --resume, --session-id, --host-area and --connect".into());
        }
        self.open = open;
        Ok(())
    }
}

fn option_text(value: OsString) -> Result<String, String> {
    value
        .into_string()
        .map_err(|_| "expected a UTF-8 option value".into())
}

fn fullscreen(value: &str) -> Result<bool, String> {
    match value {
        "regular" => Ok(false),
        "fullscreen" => Ok(true),
        _ => Err("--tui-mode must be regular or fullscreen".into()),
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    // Terminal input and rendering already run on dedicated threads
    // (`rpi-tui-input`, `rpi-tui-render`); one async IO worker suffices for RPC
    // framing and timers, avoiding extra thread stacks and context switches in
    // multi-window deployments. Keep a small blocking-thread cap so short-lived
    // workers exit promptly after startup bursts.
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_stack_size(1024 * 1024)
        .max_blocking_threads(16)
        .enable_all()
        .build()
        .map_err(|error| error.to_string())
}

async fn terminal_signal() {
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = terminate.recv() => {},
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}
