use serde_json::Value;
use std::{
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdout, Command},
};

const INSTALL: &str = "Install Node.js 22 and @tencent-ai/agent-sdk@0.3.322 under the rpi agent workbuddy directory (see rpi-provider README)";
const MAX_FRAME: u64 = 8 * 1024 * 1024;
const EXIT_WAIT: Duration = Duration::from_millis(1_200);

pub(crate) struct Worker {
    child: Child,
    output: BufReader<ChildStdout>,
    _cwd: tempfile::TempDir,
}

impl Worker {
    pub(crate) fn start() -> Result<Self, String> {
        let dir = super::directory()?;
        if !dir
            .join("node_modules/@tencent-ai/agent-sdk/package.json")
            .is_file()
        {
            return Err(INSTALL.into());
        }
        let cwd = tempfile::tempdir().map_err(|_| "Cannot create isolated WorkBuddy directory")?;
        let mut command = Command::new("node");
        command
            .arg("-e")
            .arg(include_str!("bridge.cjs"))
            .arg(dir)
            .current_dir(cwd.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        // The SDK needs its own login store and network settings, never other providers' keys.
        command.env_clear();
        for key in [
            "PATH",
            "HOME",
            "USER",
            "USERNAME",
            "LANG",
            "LC_ALL",
            "TMPDIR",
            "TMP",
            "TEMP",
            "TZ",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "HOMEDRIVE",
            "HOMEPATH",
            "SystemRoot",
            "SYSTEMDRIVE",
            "WINDIR",
            "PROGRAMFILES",
            "PROGRAMFILES(X86)",
            "PROGRAMDATA",
            "PATHEXT",
            "COMSPEC",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_CACHE_HOME",
            "XDG_RUNTIME_DIR",
            "DBUS_SESSION_BUS_ADDRESS",
            "NODE_EXTRA_CA_CERTS",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "no_proxy",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command.env("CODEBUDDY_INTERNET_ENVIRONMENT", "internal");
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        let mut child = command.spawn().map_err(|_| INSTALL)?;
        let output = BufReader::new(child.stdout.take().ok_or("Missing WorkBuddy SDK output")?);
        Ok(Self {
            child,
            output,
            _cwd: cwd,
        })
    }

    pub(crate) async fn send(&mut self, request: &Value) -> Result<(), String> {
        let mut data = serde_json::to_vec(request).map_err(|_| "Invalid WorkBuddy request")?;
        data.push(b'\n');
        self.child
            .stdin
            .as_mut()
            .ok_or("Missing WorkBuddy SDK input")?
            .write_all(&data)
            .await
            .map_err(|_| "WorkBuddy SDK closed its input".into())
    }

    pub(crate) async fn read(&mut self) -> Result<Value, String> {
        let mut data = Vec::new();
        (&mut self.output)
            .take(MAX_FRAME)
            .read_until(b'\n', &mut data)
            .await
            .map_err(|_| "WorkBuddy SDK read failed")?;
        if data.last() != Some(&b'\n') {
            return Err("WorkBuddy SDK stopped or exceeded the frame limit".into());
        }
        let frame: Value =
            serde_json::from_slice(&data).map_err(|_| "Invalid WorkBuddy SDK response")?;
        if frame["type"] == "error" {
            return Err(match frame["stage"].as_str() {
                Some("sdk") => INSTALL,
                Some("login") => "WorkBuddy account unavailable or changed. Run rpi auth login --provider workbuddy",
                _ => "WorkBuddy SDK request failed. Check your model, subscription and connection",
            }.into());
        }
        Ok(frame)
    }

    pub(crate) fn begin_shutdown(&mut self) {
        self.child.stdin.take();
    }

    /// Close the input pipe first so the SDK and its CLI can abort cleanly.
    pub(crate) async fn shutdown(&mut self) {
        self.begin_shutdown();
        if tokio::time::timeout(EXIT_WAIT, self.child.wait())
            .await
            .is_err()
        {
            let _ = self.child.start_kill();
            let _ = self.child.wait().await;
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Explicit shutdown runs on normal, cancelled and timed-out paths. This
        // fallback also covers dropping the registration while tools are pending.
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        self.child.stdin.take();
        let deadline = Instant::now() + EXIT_WAIT;
        while Instant::now() < deadline {
            match self.child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => break,
            }
        }
        let _ = self.child.start_kill();
    }
}
