//! Standalone `rpi-acp` bridge — run the ACP server in its own process.
//!
//! This is the same server the cdylib extension runs ([`rpi_acp::protocol::run`]),
//! but launched directly by an ACP client (Zed, or anything else) instead of
//! being embedded in an `rpi` host that has to yield its stdio.
//!
//! Practical consequences:
//!
//! * It owns stdin/stdout natively, so it does **not** need the host's
//!   `ownsStdio` capability — it works with a stock `rpi`.
//! * It drives child `rpi --mode rpc` processes for the actual agent work.
//!   `rpi` is located via `RPI_BIN`, a sibling `rpi` next to this binary, or
//!   `rpi` on `PATH` (see [`rpi_acp::session`]).
//!
//! Besides serving, it can run the maintenance commands an ACP client or a
//! package manager needs:
//!
//! ```text
//! rpi-acp-bridge --setup           # provider credential login (ACP terminal auth)
//! rpi-acp-bridge --install-zed     # add agent_servers.rpi, idempotent
//! rpi-acp-bridge --print-zed       # print the settings snippet, write nothing
//! ```
//!
//! Zed configuration (what `--install-zed` writes):
//!
//! ```jsonc
//! { "agent_servers": { "rpi": { "type": "custom", "command": "rpi-acp-bridge", "args": [] } } }
//! ```

use rpi_acp::diagln;

const USAGE: &str = "\
rpi-acp-bridge - ACP stdio agent for rpi

USAGE:
    rpi-acp-bridge [--bypass] [--exclude-skills <name,...>]
    rpi-acp-bridge [--setup [--provider <ID>]] [--install-zed [OPTIONS]] [--print-zed]

With no arguments it serves ACP on stdin/stdout (this is how Zed launches it).

COMMANDS:
    --bypass        Serve ACP without permission-gate approvals
    --exclude-skills <name,...>  Exclude named skills from each native session (repeatable)
    --setup         Log in to a provider, then exit 0 once credentials are usable.
                    This is the ACP `terminal` auth method: an ACP client runs
                    the same command it uses to start the agent, plus --setup.
                    Must be interactive. A credential already in the environment
                    or in the rpi agent dir needs no prompt (exit 0 immediately);
                    otherwise it runs `rpi auth login` and re-checks afterwards.
    --install-zed   Register rpi under `agent_servers` in Zed's settings.json
    --print-zed     Print the settings snippet instead of writing it
    -h, --help      Show this help
    -V, --version   Show the version

OPTIONS (for --setup):
    --provider <ID>     Provider to log in to (default: anthropic)

OPTIONS (for --install-zed):
    --settings <FILE>   Zed settings.json (default: Zed's per-OS location,
                        or $ZED_SETTINGS)
    --command <FILE>    Executable to register (default: this binary)
    --dry-run           Report what would change, write nothing
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `--setup` is the ACP terminal-auth entry point and may arrive with extra
    // flags after it (`--setup --provider openai`), so it is detected anywhere
    // in the argument list rather than only in first position.
    if rpi_acp::auth::requested(&args) {
        std::process::exit(rpi_acp::auth::run(&args));
    }
    match subcommand(args) {
        Some(code) => std::process::exit(code),
        None => serve(),
    }
}

/// Handle the non-server command surface.
///
/// `Some(code)` means a command ran and the process should exit with `code`;
/// `None` falls through to the ACP server so an ACP client can spawn us bare.
fn subcommand(args: Vec<String>) -> Option<i32> {
    match args.first().map(String::as_str)? {
        "--help" | "-h" | "help" => {
            print!("{USAGE}");
            Some(0)
        }
        "--version" | "-V" | "version" => {
            println!("rpi-acp-bridge {}", env!("CARGO_PKG_VERSION"));
            Some(0)
        }
        "--print-zed" | "print-zed" => {
            println!("{}", rpi_acp::zed::Registration::detect().snippet());
            Some(0)
        }
        "--install-zed" | "install-zed" => Some(install_zed(&args[1..])),
        _ => match server_bypass(&args) {
            Ok(bypass) => {
                rpi_acp::session::set_permission_bypass(bypass);
                None
            }
            Err(error) => Some(fail(error)),
        },
    }
}

/// Validate the bridge's narrower server CLI. Session startup forwards the
/// skill arguments from the same argv as the plugin entrypoint.
fn server_bypass(args: &[String]) -> Result<bool, &'static str> {
    let mut bypass = false;
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        if arg == "--bypass" && !bypass {
            bypass = true;
            continue;
        }
        let value = if arg == "--exclude-skills" {
            args.next().filter(|v| !v.starts_with('-') || *v == "-")
        } else if let Some(value) = arg.strip_prefix("--exclude-skills=") {
            Some(value)
        } else {
            return Err("unknown command (try --help)");
        };
        if !value.is_some_and(|v| v.split(',').any(|name| !name.trim().is_empty())) {
            return Err("--exclude-skills requires at least one name");
        }
    }
    Ok(bypass)
}

fn install_zed(rest: &[String]) -> i32 {
    let mut settings: Option<std::path::PathBuf> = None;
    let mut command: Option<String> = None;
    let mut dry_run = false;
    let mut index = 0;
    while index < rest.len() {
        match rest[index].as_str() {
            "--dry-run" => dry_run = true,
            "--settings" => match rest.get(index + 1) {
                Some(value) => {
                    settings = Some(std::path::PathBuf::from(value));
                    index += 1;
                }
                None => return fail("--settings needs a path"),
            },
            "--command" => match rest.get(index + 1) {
                Some(value) => {
                    command = Some(value.clone());
                    index += 1;
                }
                None => return fail("--command needs a path"),
            },
            other => return fail(&format!("unknown option `{other}` (try --help)")),
        }
        index += 1;
    }

    let path = match settings.or_else(rpi_acp::zed::settings_path) {
        Some(path) => path,
        None => return fail("cannot locate Zed's settings.json; pass --settings <FILE>"),
    };

    let mut registration = rpi_acp::zed::Registration::detect();
    if let Some(command) = command {
        registration = rpi_acp::zed::Registration {
            command,
            args: registration.args,
        };
    }

    match rpi_acp::zed::register_file(&path, &registration, dry_run) {
        Ok(outcome) => {
            println!("{}", rpi_acp::zed::describe(&outcome, &path, dry_run));
            if !dry_run {
                if let rpi_acp::zed::Outcome::Updated {
                    backup: Some(backup),
                } = &outcome
                {
                    println!("backup: {}", backup.display());
                }
            }
            0
        }
        Err(error) => fail(&error),
    }
}

fn fail(message: &str) -> i32 {
    diagln!("error: {message}");
    1
}

fn serve() {
    // Fail fast when there is no ACP client on stdin, with a hint instead of the
    // bare OS error: running the bridge from a terminal is a common mistake.
    let (input, pending) = match rpi_acp::protocol::acp_stdin() {
        Ok(taken) => taken,
        Err(error) => {
            diagln!("error: {error}");
            diagln!(
                "hint: the bridge speaks ACP on stdin, so it must be started by an ACP \
                 client (Zed). To register it in Zed, run: rpi-acp-bridge --install-zed"
            );
            std::process::exit(2);
        }
    };

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .worker_threads(2)
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            diagln!("[rpi-acp] failed to create tokio runtime: {error}");
            std::process::exit(2);
        }
    };

    let code = runtime.block_on(rpi_acp::protocol::serve_stdio(input, pending));
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_accepts_skill_exclusions_without_relaxing_permission_policy() {
        let parse =
            |args: &[&str]| server_bypass(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(
            parse(&["--exclude-skills", "mail,goal", "--exclude-skills=resume"]),
            Ok(false)
        );
        assert_eq!(parse(&["--bypass", "--exclude-skills=mail"]), Ok(true));
        assert_eq!(parse(&["--exclude-skills", "mail", "--bypass"]), Ok(true));
        assert!(parse(&["--exclude-skills"]).is_err());
        assert!(parse(&["--exclude-skills", "--bypass"]).is_err());
        assert!(parse(&["--exclude-skills= , "]).is_err());
        assert!(parse(&["--exclude-skills=mail", "--unknown"]).is_err());
    }
}
