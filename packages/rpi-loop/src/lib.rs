//! Recurring prompts owned by a live native plugin registration.
#![forbid(unsafe_code)]

mod command;
mod scheduler;

use command::Command;
use rpi_plugin_sdk::{EventTag, PluginApi, RuntimeActionId, StbString, StbStringRef};
use scheduler::{Next, State};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::Instant,
};

static OWNERS: Mutex<BTreeMap<usize, Arc<Owner>>> = Mutex::new(BTreeMap::new());

struct Owner {
    api: PluginApi,
    state: Mutex<State>,
    changed: Condvar,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn lookup(data: *mut c_void) -> Option<Arc<Owner>> {
    lock(&OWNERS).get(&(data as usize)).cloned()
}

impl Owner {
    fn action(&self, id: RuntimeActionId, args: Value) -> Result<Value, &'static str> {
        let input = args.to_string();
        let mut output = StbString::empty();
        let status = (self.api.runtime_action)(
            id as u32,
            StbStringRef::from_str(&input),
            &mut output,
            self.api.user_data,
        );
        let text = rpi_plugin_sdk::stb_take!(output, Some(self.api.free_string));
        if status != 0 {
            return Err("The host rejected the loop runtime action");
        }
        serde_json::from_str(&text)
            .map_err(|_| "The host returned an invalid loop runtime response")
    }

    fn session_id(&self) -> Result<String, &'static str> {
        self.action(RuntimeActionId::GetExecutionContext, json!({}))?["sessionId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .ok_or("The host did not identify the current session")
    }

    fn command(self: &Arc<Self>, args: &str) -> Result<String, &'static str> {
        let command = command::parse(args)?;
        if command == Command::Help {
            return Ok(command::HELP.into());
        }
        let generation = lock(&self.state).generation;
        let session_id = self.session_id()?;
        let mut state = lock(&self.state);
        if state.closing || generation != state.generation {
            return Err("The session changed while handling /loop. Run the command again.");
        }
        state.bind(session_id);
        let now = Instant::now();
        let response = match command {
            Command::List => state.list(now),
            Command::Cancel(id) => state.cancel(id),
            Command::Schedule { interval, prompt } => {
                if state.worker.is_none() {
                    let owner = Arc::clone(self);
                    state.worker = Some(
                        thread::Builder::new()
                            .name("rpi-loop".into())
                            .spawn(move || owner.run())
                            .map_err(|_| "Unable to start the loop scheduler")?,
                    );
                }
                state.schedule(now, interval, prompt)?
            }
            Command::Help => command::HELP.into(),
        };
        self.changed.notify_one();
        Ok(response)
    }

    fn run(&self) {
        loop {
            let id = {
                let mut state = lock(&self.state);
                loop {
                    if state.closing {
                        return;
                    }
                    let now = Instant::now();
                    state = match state.next(now) {
                        Next::Due(id) => break id,
                        Next::Wait(Some(at)) => {
                            self.changed
                                .wait_timeout(state, at.saturating_duration_since(now))
                                .unwrap_or_else(|poison| poison.into_inner())
                                .0
                        }
                        Next::Wait(None) => self
                            .changed
                            .wait(state)
                            .unwrap_or_else(|poison| poison.into_inner()),
                    };
                }
            };
            // Host calls may emit events back into the plugin. Drop the state
            // lock before either call, and recheck cancellation after lookup.
            let Ok(session_id) = self.session_id() else {
                lock(&self.state).session_check_failed(Instant::now(), id);
                continue;
            };
            let prompt = lock(&self.state).claim(Instant::now(), id, &session_id);
            if let Some(prompt) = prompt {
                let result = self.dispatch(id, prompt);
                lock(&self.state).report(id, result);
            }
        }
    }

    fn dispatch(&self, id: u64, prompt: String) -> &'static str {
        // If a foreground prompt wins the host admission race, follow-up
        // queues behind its response. A timer must never steer a live turn.
        let result = self.action(
            RuntimeActionId::SendMessage,
            json!({
                "message": {
                    "customType": "loop-run",
                    "content": prompt,
                    "display": true,
                    "details": {"loopId": id}
                },
                "triggerTurn": true,
                "deliverAs": "followUp"
            }),
        );
        match result
            .as_ref()
            .ok()
            .and_then(|value| value["status"].as_str())
        {
            Some("completed") => "completed",
            Some("queued") => "queued as a follow-up",
            Some("aborted") => "aborted",
            Some("suspended") => "suspended",
            _ => "failed",
        }
    }

    fn stop(&self) {
        let mut state = lock(&self.state);
        state.closing = true;
        state.clear();
        self.changed.notify_one();
    }
}

rpi_plugin_sdk::string_handler! {
    fn run_command(input, out, data) {
        let Some(owner) = lookup(data) else { return 1; };
        let Ok(input) = serde_json::from_str::<Value>(input) else { return 1; };
        let args = input["args"].as_str().unwrap_or_default();
        let text = owner.command(args).unwrap_or_else(str::to_owned);
        out.write(json!({"kind": "message", "text": text, "markdown": false}).to_string());
        0
    }
}

rpi_plugin_sdk::event_handler! {
    fn run_started(_event, data) {
        if let Some(owner) = lookup(data) {
            lock(&owner.state).start_run();
        }
        0
    }
}

rpi_plugin_sdk::event_handler! {
    fn run_settled(_event, data) {
        if let Some(owner) = lookup(data) {
            lock(&owner.state).settle(Instant::now());
            owner.changed.notify_one();
        }
        0
    }
}

rpi_plugin_sdk::event_handler! {
    fn session_changing(_event, data) {
        if let Some(owner) = lookup(data) {
            lock(&owner.state).clear();
            owner.changed.notify_one();
        }
        0
    }
}

rpi_plugin_sdk::event_handler! {
    fn session_shutdown(_event, data) {
        begin(data);
        0
    }
}

extern "C" fn begin(data: *mut c_void) {
    if let Some(owner) = lookup(data) {
        owner.stop();
    }
}

extern "C" fn finish(data: *mut c_void) -> i32 {
    let Some(owner) = lookup(data) else {
        return 0;
    };
    owner.stop();
    let worker = lock(&owner.state).worker.take();
    if let Some(worker) = worker {
        let _ = worker.join();
    }
    lock(&OWNERS).remove(&(data as usize));
    0
}

fn register(api: &PluginApi) -> i32 {
    let (Some(lifecycle), Some(command), Some(event)) = (
        api.register_plugin_lifecycle,
        api.register_command,
        api.register_event_handler,
    ) else {
        return 1;
    };
    let key = api.user_data as usize;
    {
        let mut owners = lock(&OWNERS);
        if key == 0 || owners.contains_key(&key) {
            return 1;
        }
        owners.insert(
            key,
            Arc::new(Owner {
                api: *api,
                state: Mutex::new(State::default()),
                changed: Condvar::new(),
            }),
        );
    }
    let rc = lifecycle(begin, finish, api.user_data);
    if rc != 0 {
        lock(&OWNERS).remove(&key);
        return rc;
    }
    for (tag, handler) in [
        (
            EventTag::BeforeAgentStart,
            run_started as rpi_plugin_sdk::EventHandlerFn,
        ),
        (EventTag::AgentStart, run_started),
        (EventTag::AgentSettled, run_settled),
        (EventTag::SessionBeforeSwitch, session_changing),
        (EventTag::SessionBeforeFork, session_changing),
        (EventTag::SessionBeforeTree, session_changing),
        (EventTag::SessionTree, session_changing),
        (EventTag::SessionShutdown, session_shutdown),
    ] {
        let rc = event(tag, handler, api.user_data);
        if rc != 0 {
            return rc;
        }
    }
    command(
        StbStringRef::from_str("loop"),
        StbStringRef::from_str("Schedule, list, or cancel recurring session prompts"),
        run_command,
    )
}

rpi_plugin_sdk::export_shared_plugin!(register);
