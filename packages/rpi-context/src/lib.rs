//! Local, registration-scoped observer. Only numeric summaries leave the callback.
#![forbid(unsafe_code)]

mod config;
mod context;
mod storage;
mod subscription;
use config::Config;
use context::{Composition, Prompt};
use rpi_context_api::{agent_dir, live_path, Live, Usage};
use rpi_plugin_sdk::{handles::ToolHandles, EventTag as Tag, StepHandle};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

static OBSERVERS: ToolHandles<Observer> = ToolHandles::new();
const MAX_EVENT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
struct Observer {
    root: Option<PathBuf>,
    session: Option<String>,
    config: Config,
    system: Prompt,
    live: Live,
    pending: Option<(Option<String>, Option<String>, Option<Composition>)>,
    publisher: Option<subscription::Subscription>,
    writer: Option<storage::Writer>,
}

fn identifier(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        .map(str::to_owned)
}

impl Observer {
    fn bind(&mut self, id: Option<String>) {
        if self.session != id {
            let running = self.live.running;
            if self.session.is_some() {
                self.live = Live::default();
                self.live.running = running;
            }
            self.system = Prompt::default();
            self.pending = None;
            self.publisher = None;
            self.session = id;
            if let (Some(root), Some(session)) = (&self.root, &self.session) {
                self.publisher = subscription::Subscription::start(live_path(root, session)).ok();
            }
        }
    }
    // A missing/invalid start envelope must not carry consent into a later
    // session. Live counters may still run, but exports require a valid start.
    fn reset_collection(&mut self) {
        self.config = Config::default();
        self.pending = None;
        self.system = Prompt::default();
    }
    fn observe(&mut self, tag: Tag, event: &Value, now: Instant) -> Option<Value> {
        match tag {
            Tag::SessionStart | Tag::SessionBeforeSwitch | Tag::SessionShutdown => {
                self.bind(None);
                self.live = Live::default();
                self.reset_collection();
            }
            Tag::AgentStart => {
                self.live.rounds += 1;
                self.live.running = true;
            }
            Tag::ToolExecutionStart => self.live.tools += 1,
            Tag::BeforeAgentStart => {
                self.bind(identifier(&event["sessionId"]));
                if self.session.is_none() {
                    self.reset_collection();
                    return None;
                }
                if let Some(root) = &self.root {
                    self.config = Config::load(root);
                }
                self.system = if self.config.context {
                    event["systemPrompt"]
                        .as_str()
                        .map(Prompt::parse)
                        .unwrap_or_default()
                } else {
                    Prompt::default()
                };
                self.pending = None;
            }
            Tag::BeforeProviderRequest => {
                if let Some(id) = event.get("sessionId") {
                    let next = identifier(id);
                    if self.session != next {
                        self.bind(next);
                        // Some hosts send only the provider envelope. Re-check the
                        // preferences for this binding before accepting any data.
                        if let Some(root) = &self.root {
                            self.config = Config::load(root);
                        }
                    }
                }
                self.live.begin(now);
                self.pending = None;
                self.session.as_ref()?;
                if !self.config.context && !self.config.history {
                    return None;
                }
                let parts = if self.config.context {
                    event["messages"].as_array().map(|messages| {
                        Composition::collect(self.system, messages, &event["tools"])
                    })
                } else {
                    None
                };
                self.pending = Some((
                    identifier(&event["provider"]),
                    identifier(&event["model"]),
                    parts,
                ));
            }
            Tag::MessageUpdate => {
                self.live.delta(event, now);
            }
            Tag::MessageEnd | Tag::AfterProviderResponse => {
                if event
                    .get("role")
                    .or_else(|| event.get("kind"))
                    .and_then(Value::as_str)
                    != Some("assistant")
                    || event
                        .get("sessionId")
                        .is_some_and(|id| identifier(id) != self.session)
                {
                    return None;
                }
                let timing = self.live.finish(event, now)?;
                let (provider, model, parts) = self.pending.take()?;
                let usage = Usage::parse(&event["usage"]);
                let mut row = timing.summary(usage);
                row["requestNumber"] = json!(self.live.request_number);
                row["observedAt"] = json!(SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .ok()?
                    .as_millis());
                row["provider"] = json!(provider);
                row["model"] = json!(model);
                row["cost"] = json!(event["usage"]["cost"]["total"]
                    .as_f64()
                    .filter(|n| *n >= 0.));
                if let Some(p) = parts {
                    row["turns"] = json!(p.turns);
                    row["toolResults"] = json!(p.tool_results);
                    row["skippedBlocks"] = json!(p.skipped);
                    row["estimatedTokens"] = p.estimates();
                }
                return Some(row);
            }
            Tag::AgentEnd | Tag::AgentSettled => {
                self.live.end();
                self.pending = None;
            }
            _ => (),
        }
        None
    }
    fn dispatch(&mut self, tag: Tag, event: &Value, now: Instant) {
        let first = self.live.first;
        let summary = self.observe(tag, event, now);
        if tag == Tag::MessageUpdate && first == self.live.first {
            return;
        }
        if let Some(publisher) = &self.publisher {
            publisher.publish(&self.live);
        }
        if let (Some(summary), Some(session), Some(root)) = (summary, &self.session, &self.root) {
            if self.writer.is_none() {
                self.writer = storage::Writer::start(root.clone()).ok();
            }
            if let Some(writer) = &self.writer {
                writer.send(storage::Record {
                    session: session.clone(),
                    time: summary["observedAt"].as_i64().unwrap_or_default(),
                    summary,
                    context: self.config.context,
                    history: self.config.history,
                    days: self.config.days,
                });
            }
        }
        if tag == Tag::SessionShutdown {
            self.writer.take();
        }
    }
}

rpi_plugin_sdk::event_handler! {
    fn dispatch(event, handle) {
        let now = Instant::now();
        let Some(registration) = OBSERVERS.get(handle) else { return 0; };
        let mut observer = registration.lock();
        if registration.cancelled.load(std::sync::atomic::Ordering::Acquire) { return 0; }
        let tag = event.tag();
        if tag == Tag::MessageUpdate && (observer.live.request.is_none() || observer.live.first.is_some()) { return 0; }
        let raw = match tag {
            Tag::MessageUpdate | Tag::MessageEnd => event.message_text(),
            Tag::BeforeAgentStart | Tag::BeforeProviderRequest | Tag::AfterProviderResponse => event.data_text(),
            _ => None,
        };
        let value = match raw {
            Some(raw) => match (raw.len() <= MAX_EVENT_BYTES).then(|| serde_json::from_str(&raw).ok()).flatten() {
                Some(value) => value,
                None => {
                    if tag == Tag::BeforeAgentStart { observer.bind(None); observer.reset_collection(); }
                    if tag != Tag::MessageUpdate { observer.pending = None; }
                    return 0;
                }
            },
            None => Value::Null,
        };
        observer.dispatch(tag,&value,now);
        0
    }
}

extern "C" fn stop(handle: StepHandle) {
    OBSERVERS.cancel(handle);
}
extern "C" fn finish(handle: StepHandle) -> i32 {
    OBSERVERS.remove(handle);
    0
}

rpi_plugin_sdk::export_shared_plugin!(|api| {
    let (Some(lifecycle), Some(subscribe)) =
        (api.register_plugin_lifecycle, api.register_event_handler)
    else {
        return 1;
    };
    let handle = OBSERVERS.insert(Observer {
        root: agent_dir(),
        ..Default::default()
    });
    let code = lifecycle(stop, finish, handle);
    if code != 0 {
        finish(handle);
        return code;
    }
    for tag in [
        Tag::SessionStart,
        Tag::SessionBeforeSwitch,
        Tag::SessionShutdown,
        Tag::AgentStart,
        Tag::AgentEnd,
        Tag::ToolExecutionStart,
        Tag::BeforeAgentStart,
        Tag::BeforeProviderRequest,
        Tag::MessageUpdate,
        Tag::AfterProviderResponse,
        Tag::MessageEnd,
        Tag::AgentSettled,
    ] {
        let code = subscribe(tag, dispatch, handle);
        if code != 0 {
            stop(handle);
            return code;
        }
    }
    0
});

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn rebinding_observes_opt_out_and_legacy_message_end_is_counted_once() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = context::snapshot::directory(tmp.path(), true).unwrap();
        let config = dir.join("collection.json");
        let now = Instant::now();
        let mut c = Observer {
            root: Some(tmp.path().to_owned()),
            ..Default::default()
        };
        std::fs::write(&config, br#"{"history":true,"context":true}"#).unwrap();
        c.observe(Tag::BeforeAgentStart, &json!({"sessionId":"a"}), now);
        let legacy = json!({"kind":"assistant","usage":{"output":2}});
        c.observe(
            Tag::BeforeProviderRequest,
            &json!({"sessionId":"a","messages":[]}),
            now,
        );
        assert!(c.observe(Tag::MessageEnd, &legacy, now).is_some());
        assert!(c.observe(Tag::MessageEnd, &legacy, now).is_none());
        std::fs::write(&config, br#"{"history":false,"context":false}"#).unwrap();
        c.observe(Tag::BeforeAgentStart, &Value::Null, now);
        assert!(!c.config.history && !c.config.context);
        c.observe(
            Tag::BeforeProviderRequest,
            &json!({"sessionId":"b","messages":[]}),
            now,
        );
        assert!(c.observe(Tag::MessageEnd, &legacy, now).is_none());
    }

    #[test]
    fn only_summary_survives_and_terminals_do_not_double_count() {
        let t = Instant::now();
        let mut c = Observer {
            config: Config {
                context: true,
                ..Default::default()
            },
            ..Default::default()
        };
        c.observe(
            Tag::BeforeAgentStart,
            &json!({"sessionId":"one","systemPrompt":"test"}),
            t,
        );
        let request = json!({"provider":"test","model":"atlas","headers":{"foo":"private"},"messages":[
            {"role":"user","content":"你好"},
            {"role":"assistant","content":[{"type":"text","text":"test"},{"type":"toolCall","name":"read","arguments":{"path":"private"}}]},
            {"role":"toolResult","toolName":"read","content":[{"type":"text","text":"private"}]},
            {"role":"toolResult","toolName":"bash","content":[{"type":"text","text":"abc"},{"type":"image","data":"private"}]}
        ]});
        c.observe(Tag::BeforeProviderRequest, &request, t);
        for (ms, text) in [(5, ""), (100, "x"), (150, "y")] {
            c.observe(
                Tag::MessageUpdate,
                &json!({"assistantMessageEvent":{"type":"text_delta","delta":text}}),
                t + Duration::from_millis(ms),
            );
        }
        let response = json!({"role":"assistant","content":"private","usage":{"input":1,"cacheRead":2,"cacheWrite":3,"output":7}});
        let end = t + Duration::from_secs(1);
        let row = c
            .observe(Tag::AfterProviderResponse, &response, end)
            .unwrap();
        assert!(c.observe(Tag::MessageEnd, &response, end).is_none());
        assert!(!row.to_string().contains("private"));
        assert_eq!(row["inputTokens"], 6);
        assert_eq!(row["outputTps"], 7.0);
        assert_eq!(row["ttftMs"], 100.0);
        assert_eq!(row["skippedBlocks"], 1);
        let parts = &row["estimatedTokens"];
        for (key, count) in [
            ("system", 1),
            ("user", 2),
            ("assistant", 1),
            ("fileReads", 2),
            ("toolResults", 1),
        ] {
            assert_eq!(parts[key], count);
        }
        assert!(parts["toolCalls"].as_u64().unwrap() > 0);
    }

    #[test]
    fn sessions_are_isolated_and_missing_timing_is_not_zero() {
        let mut c = Observer {
            config: Config {
                context: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let now = Instant::now();
        c.observe(
            Tag::BeforeAgentStart,
            &json!({"sessionId":"a","systemPrompt":"test"}),
            now,
        );
        c.observe(
            Tag::BeforeProviderRequest,
            &json!({"sessionId":"b","messages":[]}),
            now,
        );
        let response = json!({"role":"assistant","sessionId":"b","stopReason":"error"});
        assert!(c
            .observe(
                Tag::MessageEnd,
                &json!({"role":"assistant","sessionId":"a"}),
                now
            )
            .is_none());
        let row = c.observe(Tag::MessageEnd, &response, now).unwrap();
        assert!(row["estimatedTokens"]["system"].is_null());
        assert_eq!(row["failed"], true);
        for key in ["inputTokens", "outputTps", "ttftMs"] {
            assert!(row[key].is_null());
        }
        c.observe(Tag::BeforeProviderRequest, &json!({"messages":[]}), now);
        c.observe(Tag::SessionBeforeSwitch, &Value::Null, now);
        assert!(c.observe(Tag::MessageEnd, &response, now).is_none());
    }
}
