//! Native `rpi --a2a` entry point for the standalone A2A service.

use crate::standalone::{self, Config};
use rpi_plugin_sdk::{EventTag, PluginApi, RuntimeActionId, StablePluginEvent, StbStringRef};
use serde_json::{json, Value};
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

// Passive registrations share the image. Only the active registration owns a worker.
static OWNER: Mutex<Option<Arc<Owner>>> = Mutex::new(None);
static NEXT_OWNER: AtomicUsize = AtomicUsize::new(1);

struct Owner {
    token: usize,
    host: Host,
    stop: watch::Sender<bool>,
    worker: Mutex<Worker>,
}

#[derive(Default)]
struct Worker {
    started: bool,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[derive(Clone, Copy)]
struct Host(PluginApi);

impl Host {
    fn action(self, id: RuntimeActionId, args: Value) -> Option<Value> {
        let (code, body) = rpi_plugin_sdk::call_action!(self.0, id, &args.to_string());
        if code == 0 {
            serde_json::from_str(&body).ok()
        } else {
            None
        }
    }

    fn flag_enabled(self, name: &str) -> bool {
        let response = self.action(RuntimeActionId::GetCliFlag, json!({"name":name}));
        match response.as_ref().and_then(|value| value.get("value")) {
            Some(Value::Bool(enabled)) => *enabled,
            Some(Value::String(value)) => !value.is_empty() && !value.eq_ignore_ascii_case("false"),
            _ => false,
        }
    }

    fn finish(self, code: i32) {
        self.action(
            RuntimeActionId::StdioLifecycle,
            json!({"op":"finish","exitCode":code}),
        );
    }
}

fn find_owner(token: usize) -> Option<Arc<Owner>> {
    OWNER
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .filter(|owner| owner.token == token)
        .cloned()
}

extern "C" fn start(_: StablePluginEvent, context: *mut c_void) -> i32 {
    rpi_plugin_sdk::guard_or(1, || start_owner(context as usize))
}

fn start_owner(token: usize) -> i32 {
    let Some(owner) = find_owner(token) else {
        return 0;
    };
    let mut worker = owner
        .worker
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let mut stop = owner.stop.subscribe();
    if worker.started || *stop.borrow() {
        return 0;
    }
    worker.started = true;
    let host = owner.host;
    for other in [
        "webserver",
        "web",
        "server",
        "webui",
        "acp",
        "http",
        "mcp",
        "node",
    ] {
        if host.flag_enabled(other) {
            eprintln!("[rpi-a2a] --a2a cannot be combined with --{other}");
            host.finish(2);
            return 0;
        }
    }
    let config = match Config::from_plugin_env() {
        Ok(config) => config,
        Err(error) => {
            eprintln!("[rpi-a2a] {error}");
            host.finish(2);
            return 0;
        }
    };
    let thread = std::thread::Builder::new()
        .name("rpi-a2a".into())
        .spawn(move || {
            if *stop.borrow() {
                return;
            }
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build();
            let result = match runtime {
                Ok(runtime) => runtime.block_on(standalone::serve_until(config, async move {
                    let _ = stop.wait_for(|stopping| *stopping).await;
                    Ok(())
                })),
                Err(error) => Err(error.into()),
            };
            let code = match result {
                Ok(()) => 0,
                Err(error) => {
                    eprintln!("[rpi-a2a] {error}");
                    1
                }
            };
            host.finish(code);
        });
    match thread {
        Ok(thread) => worker.thread = Some(thread),
        Err(error) => {
            eprintln!("[rpi-a2a] failed to start service thread: {error}");
            host.finish(1);
        }
    }
    0
}

extern "C" fn begin_shutdown(context: *mut c_void) {
    rpi_plugin_sdk::guard_or((), || {
        if let Some(owner) = find_owner(context as usize) {
            owner.stop.send_replace(true);
        }
    });
}

extern "C" fn finish_shutdown(context: *mut c_void) -> i32 {
    rpi_plugin_sdk::guard_or(1, || {
        let Some(owner) = find_owner(context as usize) else {
            return 0;
        };
        owner.stop.send_replace(true);
        // Start publishes its handle under this lock. Retain the slot through join.
        let mut worker = owner
            .worker
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(thread) = worker.thread.take() {
            let _ = thread.join();
        }
        let mut slot = OWNER.lock().unwrap_or_else(|error| error.into_inner());
        if slot
            .as_ref()
            .is_some_and(|current| current.token == owner.token)
        {
            *slot = None;
        }
        0
    })
}

extern "C" fn stop(_: StablePluginEvent, context: *mut c_void) -> i32 {
    finish_shutdown(context)
}

fn register(api: &PluginApi) -> i32 {
    let Some(register_flag) = api.register_flag else {
        return 1;
    };
    let code = register_flag(
        StbStringRef::from_str("a2a"),
        StbStringRef::from_str("Serve an A2A agent using RPI_A2A_* environment configuration"),
    );
    if code != 0 {
        return code;
    }
    let host = Host(*api);
    if !host.flag_enabled("a2a") {
        return 0;
    }
    if host
        .action(RuntimeActionId::StdioLifecycle, json!({"op":"status"}))
        .is_none()
    {
        return 1;
    }
    let (Some(declare), Some(handler)) = (api.declare, api.register_event_handler) else {
        return 1;
    };
    #[allow(deprecated)] // `try_update` requires a newer Rust version.
    let Ok(token) = NEXT_OWNER.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
        next.checked_add(1)
    }) else {
        return 1;
    };
    // The opaque token lets stale callbacks identify their own registration.
    let context = token as *mut c_void;
    if let Some(lifecycle) = api.register_plugin_lifecycle {
        let code = lifecycle(begin_shutdown, finish_shutdown, context);
        if code != 0 {
            return code;
        }
    }
    for (tag, callback) in [
        (
            EventTag::SessionShutdown,
            stop as rpi_plugin_sdk::EventHandlerFn,
        ),
        (EventTag::SessionStart, start),
    ] {
        let code = handler(tag, callback, context);
        if code != 0 {
            return code;
        }
    }
    // Failed registrations leave no owner for the installed callbacks.
    let mut slot = OWNER.lock().unwrap_or_else(|error| error.into_inner());
    if slot.is_some() || declare(StbStringRef::from_str("{\"ownsStdio\":true}")) != 0 {
        return 1;
    }
    *slot = Some(Arc::new(Owner {
        token,
        host,
        stop: watch::channel(false).0,
        worker: Mutex::new(Worker::default()),
    }));
    0
}

rpi_plugin_sdk::export_shared_plugin!(register);
