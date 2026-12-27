//! Shared wire semantics only. No plugin entrypoint, tracing or database.
#![forbid(unsafe_code)]
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub fn output_delta(v: &Value) -> bool {
    let e = v.get("assistantMessageEvent").unwrap_or(v);
    matches!(
        e["type"].as_str(),
        Some("text_delta" | "thinking_delta" | "toolcall_delta")
    ) && e["delta"].as_str().is_some_and(|s| !s.is_empty())
}

#[derive(Clone, Copy, Debug)]
pub struct Usage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub read: Option<u64>,
    pub write: Option<u64>,
    pub reasoning: Option<u64>,
    pub reported_total: Option<u64>,
}
impl Usage {
    pub fn parse(v: &Value) -> Self {
        Self {
            input: v["input"].as_u64(),
            output: v["output"].as_u64(),
            read: v["cacheRead"].as_u64(),
            write: v["cacheWrite"].as_u64(),
            reasoning: v["reasoning"].as_u64(),
            reported_total: v["totalTokens"].as_u64(),
        }
    }
    pub fn prompt(self) -> Option<u64> {
        self.input?
            .checked_add(self.read?)?
            .checked_add(self.write?)
    }
    pub fn total(self) -> Option<u64> {
        self.reported_total
            .or_else(|| self.prompt()?.checked_add(self.output?))
    }
    pub fn rolling_sample(self) -> u64 {
        self.reported_total.unwrap_or_else(|| {
            [self.input, self.output, self.read, self.write]
                .into_iter()
                .flatten()
                .fold(0, u64::saturating_add)
        })
    }
}

#[derive(Clone, Default)]
pub struct Live {
    pub rounds: u64,
    pub steps: u64,
    pub tools: u64,
    pub errors: u64,
    pub running: bool,
    pub request: Option<Instant>,
    pub request_number: u64,
    pub first: Option<Instant>,
    pub ttft: Option<f64>,
    pub latency: Option<f64>,
    pub speed: Option<f64>,
    pub recent: VecDeque<(Instant, u64)>,
}
#[derive(Debug)]
pub struct Timing {
    pub ttft: Option<f64>,
    pub latency: f64,
    pub speed: Option<f64>,
    pub failed: bool,
}
impl Timing {
    /// The history and session export use milliseconds. The TUI formats
    /// seconds from `Live` and never substitutes previous timing into this row.
    pub fn summary(&self, usage: Usage) -> Value {
        json!({"schemaVersion":1,"failed":self.failed,"latencyMs":self.latency*1000.,
               "ttftMs":self.ttft.map(|v| v*1000.),"outputTps":self.speed,
               "inputTokens":usage.prompt(),"outputTokens":usage.output,
               "input":usage.input,"output":usage.output,"cacheRead":usage.read,
               "cacheWrite":usage.write,"totalTokens":usage.total(),"reasoningTokens":usage.reasoning})
    }
}
impl Live {
    pub fn begin(&mut self, now: Instant) {
        self.steps += 1;
        self.request_number = self.steps;
        self.request = Some(now);
        self.first = None;
    }
    pub fn delta(&mut self, v: &Value, now: Instant) -> bool {
        if self.first.is_some() || !output_delta(v) {
            return false;
        }
        let Some(start) = self.request else {
            return false;
        };
        self.first = Some(now);
        self.ttft = Some(now.saturating_duration_since(start).as_secs_f64());
        true
    }
    pub fn finish(&mut self, v: &Value, now: Instant) -> Option<Timing> {
        let start = self.request.take()?;
        let latency = now.saturating_duration_since(start).as_secs_f64();
        let ttft = self
            .first
            .take()
            .map(|first| first.saturating_duration_since(start).as_secs_f64());
        let failed = matches!(v["stopReason"].as_str(), Some("error" | "aborted"));
        self.errors += u64::from(failed);
        self.latency = Some(latency);
        let usage = Usage::parse(&v["usage"]);
        let speed = usage
            .output
            .filter(|_| latency > 0.)
            .map(|n| n as f64 / latency);
        if speed.is_some() {
            self.speed = speed;
        }
        self.recent.push_back((now, usage.rolling_sample()));
        self.prune_recent(now);
        Some(Timing {
            ttft,
            latency,
            speed,
            failed,
        })
    }
    pub fn end(&mut self) {
        self.request = None;
        self.first = None;
        self.running = false;
    }
    pub fn prune_recent(&mut self, now: Instant) {
        while self
            .recent
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) >= Duration::from_secs(60))
        {
            self.recent.pop_front();
        }
    }
    pub fn snapshot(&mut self, now: Instant) -> Value {
        self.prune_recent(now);
        json!({"version":1,"requestNumber":self.request_number,"running":self.running,"rounds":self.rounds,"steps":self.steps,"tools":self.tools,"errors":self.errors,
        "ttft":self.ttft,"latency":self.latency,"speed":self.speed,"rpm":self.recent.len(),
        "tpm":self.recent.iter().fold(0u64, |sum,(_,n)|sum.saturating_add(*n)),
        "waiting":self.request.filter(|_|self.first.is_none()).map(|at|now.saturating_duration_since(at).as_secs_f64())})
    }
}

pub fn agent_dir() -> Option<PathBuf> {
    std::env::var_os("RPI_CODING_AGENT_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|p| p.join(".rpi/agent")))
        .filter(|p| p.is_absolute())
}

// A live frame contains numeric counters only. Process and session isolation is
// required because different registrations can share a library image.
pub fn live_path(root: &Path, session: &str) -> PathBuf {
    root.join("rpi-context-live").join(format!(
        "{}-{:x}.json",
        std::process::id(),
        Sha256::digest(session.as_bytes())
    ))
}
fn publish_frame(path: &Path, frame: &Value) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut tmp, frame)?;
    tmp.flush()?;
    tmp.persist(path)?;
    Ok(())
}

/// Lock the producer identity independently of the atomically replaced frame.
/// Readers ignore files left by crashed or previous processes.
pub struct Publisher {
    path: PathBuf,
    _owner: fs::File,
}
impl Publisher {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        if !dir.exists() {
            fs::create_dir_all(dir)?;
        }
        if !fs::symlink_metadata(dir)?.is_dir() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let lock = path.with_extension("lock");
        if fs::symlink_metadata(&lock).is_ok_and(|m| !m.is_file()) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let owner = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock)?;
        fs2::FileExt::try_lock_exclusive(&owner)?;
        let _ = fs::remove_file(&path);
        Ok(Self {
            path,
            _owner: owner,
        })
    }
    pub fn send(&self, frame: &Value) -> io::Result<()> {
        publish_frame(&self.path, frame)
    }
}
impl Drop for Publisher {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
        let _ = fs::remove_file(self.path.with_extension("lock"));
    }
}
pub fn producer_present(path: &Path) -> bool {
    let lock = path.with_extension("lock");
    if !fs::symlink_metadata(&lock).is_ok_and(|m| m.is_file()) {
        return false;
    }
    let Ok(f) = fs::File::open(lock) else {
        return false;
    };
    fs2::FileExt::try_lock_shared(&f).is_err_and(|e| {
        e.kind() == io::ErrorKind::WouldBlock
            || e.raw_os_error() == fs2::lock_contended_error().raw_os_error()
    })
}
pub fn read_frame(path: &Path) -> Option<Value> {
    use std::io::Read;
    if !producer_present(path)
        || !fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 4096)
    {
        return None;
    }
    let frame: Value = serde_json::from_reader(fs::File::open(path).ok()?.take(4097)).ok()?;
    (frame["version"] == 1).then_some(frame)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_reuse_of_previous_ttft_in_a_record() {
        let mut live = Live::default();
        let t = Instant::now();
        live.begin(t);
        assert!(live.delta(&json!({"type":"thinking_delta","delta":"x"}), t));
        let end = t + Duration::from_secs(1);
        assert_eq!(
            live.finish(&json!({"usage":{"output":2}}), end)
                .unwrap()
                .speed,
            Some(2.)
        );
        assert!(live.finish(&Value::Null, end).is_none());
        live.begin(end);
        let sample = live.finish(&Value::Null, end).unwrap();
        assert_eq!((sample.ttft, sample.speed), (None, None));
        assert_eq!(live.speed, Some(2.));
        assert_eq!(live.snapshot(end)["rpm"], 2);
        assert_eq!(live.snapshot(end + Duration::from_secs(60))["rpm"], 0);
    }

    #[test]
    fn live_frame_is_bound_to_its_producer_and_session() {
        let dir = tempfile::tempdir().unwrap();
        let path = live_path(dir.path(), "a");
        let publisher = Publisher::open(path.clone()).unwrap();
        assert!(producer_present(&path));
        publisher.send(&json!({"version":1,"steps":9})).unwrap();
        assert_eq!(read_frame(&path).unwrap()["steps"], 9);
        assert!(read_frame(&live_path(dir.path(), "b")).is_none());
        drop(publisher);
        assert!(read_frame(&path).is_none());
    }
}
