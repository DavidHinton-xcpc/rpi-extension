//! Work launches this mode with a private parent pipe and a fixed control address.
use crate::{assets, server};
use rpi_httpcore::desktop::{self, DesktopUpstream};
use rpi_plugin_sdk::stdio::{InputLine, StdinLines};
use std::{
    env,
    future::{pending, Future},
    io::{self, IsTerminal, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};

pub(crate) struct Launch {
    listen: SocketAddr,
    hosts: Option<Vec<String>>,
    password_digest: Option<[u8; 32]>,
    upstream: DesktopUpstream,
}

impl Launch {
    pub(crate) fn from_env(bind: Option<String>, port: Option<String>) -> Result<Self, String> {
        let origin = required_env("RPI_WEB_DESKTOP_ORIGIN")?;
        let token = required_env("RPI_WEB_DESKTOP_TOKEN")?;
        let allow_prompts = optional_env("RPI_WEB_DESKTOP_ALLOW_PROMPTS")?.as_deref() == Some("1");
        let upstream = DesktopUpstream::new(&origin, &token)
            .map_err(|error| error.to_string())?
            .with_prompts(allow_prompts)
            .with_workspace(optional_env("RPI_WEB_DESKTOP_WORKSPACE")?.as_deref() == Some("1"));
        let bind = bind
            .as_deref()
            .map_or(Ok(IpAddr::V4(Ipv4Addr::LOCALHOST)), str::parse)
            .map_err(|_| "--bind requires an IP address")?;
        let port = port
            .as_deref()
            .map_or(Ok(0), str::parse)
            .map_err(|_| "--port requires a number from 0 to 65535")?;
        let password_digest = optional_env("RPI_WEB_DESKTOP_PASSWORD_DIGEST")?
            .as_deref()
            .map(parse_digest)
            .transpose()?;
        let hosts = optional_env("RPI_WEB_ALLOWED_HOSTS")?
            .map(|text| {
                text.split(',')
                    .map(str::trim)
                    .filter(|host| !host.is_empty())
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .filter(|hosts| !hosts.is_empty());
        if hosts.iter().flatten().any(|host| !valid_host(host)) {
            return Err("RPI_WEB_ALLOWED_HOSTS must contain Host names with optional ports".into());
        }
        Ok(Self {
            listen: SocketAddr::new(bind, port),
            hosts,
            password_digest,
            upstream,
        })
    }

    pub(crate) async fn run(
        self,
        stop: impl Future<Output = ()>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if !assets::has_frontend() {
            return Err("rpi-web desktop attachment requires an embedded frontend".into());
        }
        // Register signal handling before advertising readiness to the supervisor.
        #[cfg(unix)]
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        #[cfg(unix)]
        let terminate = terminate.recv();
        #[cfg(not(unix))]
        let terminate = pending::<Option<()>>();
        desktop::serve_until(
            self.listen,
            self.hosts,
            self.password_digest,
            self.upstream,
            server::frontend(None),
            |address| {
                let mut stdout = io::stdout().lock();
                writeln!(stdout, "RPI_WEB_ATTACHED_READY {address}")?;
                stdout.flush()
            },
            async {
                tokio::select! {
                    _ = stop => {},
                    _ = stdin_eof() => {},
                    _ = terminate => {},
                    _ = tokio::signal::ctrl_c() => {},
                }
            },
        )
        .await
        .map_err(|error| error as Box<dyn std::error::Error>)
    }
}

fn valid_host(host: &str) -> bool {
    !host.contains(['/', '@', '*', '?', '#', '%'])
        && host.parse::<axum::http::uri::Authority>().is_ok()
}

fn optional_env(key: &str) -> Result<Option<String>, String> {
    match env::var(key) {
        Ok(value) => Ok(Some(value)),
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => Err(format!("{key} must be UTF-8")),
    }
}

fn required_env(key: &str) -> Result<String, String> {
    optional_env(key)?.ok_or_else(|| format!("{key} is required for desktop attachment"))
}

fn parse_digest(text: &str) -> Result<[u8; 32], &'static str> {
    const ERROR: &str = "RPI_WEB_DESKTOP_PASSWORD_DIGEST must contain exactly 64 hex characters";
    if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(ERROR);
    }
    let mut digest = [0; 32];
    for (index, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).map_err(|_| ERROR)?;
    }
    Ok(digest)
}

async fn stdin_eof() {
    if io::stdin().is_terminal() {
        pending::<()>().await;
    }
    // The SDK polls the parent pipe without leaving a reader active after unload.
    let mut stdin = StdinLines::default();
    while matches!(
        stdin.poll_line(),
        Ok(InputLine::Pending | InputLine::Line(_))
    ) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_exact_sha256_hex() {
        assert_eq!(parse_digest(&"aB".repeat(32)), Ok([0xab; 32]));
        for invalid in [
            String::new(),
            "0".repeat(63),
            "0".repeat(65),
            "é".repeat(32),
            format!("{}\n", "0".repeat(64)),
        ] {
            assert!(parse_digest(&invalid).is_err());
        }
    }
}
