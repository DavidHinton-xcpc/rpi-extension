use std::any::Any;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;

use rpi_tui::{footer::UsageTotals, Component, FooterComponent};
use serde_json::Value;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Full,
    Context,
    Hidden,
    Auto,
}

impl Mode {
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        match value {
            "full" => Ok(Self::Full),
            "context" => Ok(Self::Context),
            "hidden" => Ok(Self::Hidden),
            "auto" => Ok(Self::Auto),
            _ => Err("--tui-footer expects full, context, hidden or auto".into()),
        }
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct AutoVisibility {
    context: Option<u64>,
    hidden: Option<u64>,
}
impl AutoVisibility {
    pub fn read(value: &Value) -> Self {
        Self {
            context: value["context"].as_u64(),
            hidden: value["hidden"].as_u64(),
        }
    }
    fn resolve(self, width: usize) -> Mode {
        if self.hidden.is_some_and(|min| min <= width as u64) {
            Mode::Hidden
        } else if self.context.is_some_and(|min| min <= width as u64) {
            Mode::Context
        } else {
            Mode::Full
        }
    }
}

pub(crate) struct Footer {
    pub component: FooterComponent,
    pub automatic: Mutex<AutoVisibility>,
    pub mode: Mode,
    pub active: std::sync::atomic::AtomicBool,
}

impl Footer {
    pub fn new(mode: Mode) -> Self {
        let component = FooterComponent::new();
        component.set_hints("Enter send · Esc abort · /hotkeys");
        Self {
            component,
            automatic: Mutex::default(),
            mode,
            active: false.into(),
        }
    }
}

impl Component for Footer {
    fn render(&self, width: usize) -> Vec<String> {
        if !self.active.load(std::sync::atomic::Ordering::Relaxed) {
            return Vec::new();
        }
        let mode = if self.mode == Mode::Auto {
            self.automatic.lock().unwrap().resolve(width)
        } else {
            self.mode
        };
        match mode {
            Mode::Hidden => Vec::new(),
            Mode::Context => self.component.render_context(width),
            _ => self.component.render(width),
        }
    }
    fn invalidate(&self) {
        self.component.invalidate()
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Default)]
pub(crate) struct Metrics {
    pub usage: UsageTotals,
    pub hit_rate: Option<f64>,
    pub window: i64,
    pub percent: Option<f64>,
    pub auto_compact: bool,
}

impl Metrics {
    /// During a run the last completed assistant message can already have
    /// usage while a tool is waiting for input. The settlement snapshot
    /// replaces these provisional totals, including after event recovery.
    pub fn record_assistant(&mut self, message: &Value) {
        let usage = &message["usage"];
        let count = |field: &str| usage[field].as_i64().unwrap_or_default().max(0);
        let input = count("input");
        let output = count("output");
        let read = count("cacheRead");
        let write = count("cacheWrite");
        self.usage.input = self.usage.input.saturating_add(input);
        self.usage.output = self.usage.output.saturating_add(output);
        self.usage.cache_read = self.usage.cache_read.saturating_add(read);
        self.usage.cache_write = self.usage.cache_write.saturating_add(write);
        self.usage.cost += usage["cost"]["total"].as_f64().unwrap_or_default().max(0.0);
        let prompt = input.saturating_add(read).saturating_add(write);
        if read > 0 || write > 0 {
            self.hit_rate = Some(100.0 * read as f64 / prompt as f64);
        }
        let total = match count("totalTokens") {
            0 => prompt.saturating_add(output),
            total => total,
        };
        if self.window > 0
            && total > 0
            && !matches!(message["stopReason"].as_str(), Some("aborted" | "error"))
        {
            self.percent = Some(100.0 * total as f64 / self.window as f64);
        }
    }

    pub fn read(state: &Value, overview: &Value) -> Self {
        let stats = &state["stats"];
        let context = &state["context"];
        let count = |value: &Value| value.as_i64().unwrap_or_default().max(0);
        let cached = count(&stats["cachedTokens"]);
        let uncached = count(&stats["uncachedTokens"]);
        let (usage, hit_rate) = if overview["input"].is_i64() {
            (
                UsageTotals {
                    input: count(&overview["input"]),
                    output: count(&overview["output"]),
                    cache_read: count(&overview["cacheRead"]),
                    cache_write: count(&overview["cacheWrite"]),
                    cost: overview["costTotal"].as_f64().unwrap_or_default(),
                },
                overview["cacheHitRate"].as_f64(),
            )
        } else {
            (
                UsageTotals {
                    input: uncached,
                    output: count(&stats["totalTokens"])
                        .saturating_sub(cached)
                        .saturating_sub(uncached)
                        .max(0),
                    cache_read: cached,
                    cache_write: 0,
                    cost: stats["costTotal"].as_f64().unwrap_or_default(),
                },
                stats["cacheHitRatio"].as_f64().map(|r| r * 100.0),
            )
        };
        let window = count(&context["window"]);
        Self {
            usage,
            hit_rate,
            window,
            // A branch can end on a user prompt. The native footer uses
            // the last successful measurement, not an estimate that includes
            // the new prompt. An explicit null means compaction reset it.
            percent: match overview.get("contextTokens") {
                Some(tokens) => tokens
                    .as_i64()
                    .filter(|t| *t > 0 && window > 0)
                    .map(|t| t as f64 / window as f64 * 100.0),
                None => context["percent"].as_f64().filter(|_| window > 0),
            },
            auto_compact: context["compactionEnabled"] == true,
        }
    }
}

fn git_line(path: &Path) -> Option<String> {
    if !path.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    File::open(path)
        .ok()?
        .take(4097)
        .read_to_string(&mut text)
        .ok()?;
    let line = text.trim_end_matches(['\r', '\n']);
    (text.len() <= 4096 && !line.contains(char::is_control)).then(|| line.to_owned())
}

pub(crate) fn git_branch(cwd: &Path) -> Option<String> {
    let root = cwd.ancestors().find(|p| p.join(".git").exists())?;
    let dotgit = root.join(".git");
    let dir = if dotgit.is_dir() {
        dotgit
    } else {
        root.join(git_line(&dotgit)?.strip_prefix("gitdir: ")?)
    };
    let head = git_line(&dir.join("HEAD"))?;
    if let Some(branch) = head.strip_prefix("ref: refs/heads/") {
        return (!branch.is_empty()).then(|| branch.to_owned());
    }
    (matches!(head.len(), 40 | 64) && head.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| head[..7].to_owned())
}

pub(crate) fn model_label(model: &str) -> String {
    let Some((provider, id)) = model.split_once('/') else {
        return model.into();
    };
    let short = id
        .rsplit([':', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(id);
    format!("({provider}) {short}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn live_usage_counts_completed_messages_and_preserves_context_on_abort() {
        let mut metrics = Metrics {
            window: 1000,
            ..Default::default()
        };
        metrics.record_assistant(&json!({"usage":{
            "input":10, "output":5, "cacheRead":8, "cacheWrite":2, "cost":{"total":0.25}
        }}));
        assert_eq!(metrics.hit_rate, Some(40.0));
        assert_eq!(metrics.percent, Some(2.5));
        metrics.record_assistant(&json!({"usage":{"input":5, "output":1, "totalTokens":30}}));
        assert_eq!(metrics.percent, Some(3.0));
        metrics.record_assistant(&json!({"stopReason":"aborted", "usage":{"input":1}}));
        assert_eq!(metrics.usage.input, 16);
        assert_eq!(metrics.usage.output, 6);
        assert_eq!(metrics.usage.cache_read, 8);
        assert_eq!(metrics.usage.cache_write, 2);
        assert_eq!(metrics.usage.cost, 0.25);
        assert_eq!(metrics.percent, Some(3.0));
    }

    #[test]
    fn restored_context_prefers_the_measurement_and_preserves_a_compaction_reset() {
        let state = serde_json::json!({"context":{"window":1000, "percent":51.2}});
        let percent = |overview| super::Metrics::read(&state, &overview).percent;
        assert_eq!(percent(serde_json::json!({"contextTokens":10})), Some(1.0));
        assert_eq!(percent(serde_json::json!({"contextTokens":null})), None);
        assert_eq!(percent(serde_json::json!({})), Some(51.2));
    }
}
