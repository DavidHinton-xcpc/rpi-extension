//! `rpi --tui` uses the SDK's generic CLI flag and stdio lifecycle.

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rpi_plugin_sdk::{EventTag, PluginApi, RuntimeActionId, StablePluginEvent, StbStringRef};
use serde_json::{json, Value};
use tokio::sync::watch;

use crate::{launch::LaunchOptions, registry_owner, Open, Options, HELP};

static OWNER: Mutex<Option<Arc<Owner>>> = Mutex::new(None);
static NEXT_TOKEN: AtomicUsize = AtomicUsize::new(1);

struct Owner {
    token: usize,
    api: PluginApi,
    reservation: Mutex<Option<registry_owner::Reservation>>,
    stop: watch::Sender<bool>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

fn action(api: &PluginApi, id: RuntimeActionId, args: Value) -> Option<Value> {
    let (code, body) = rpi_plugin_sdk::call_action!(*api, id, &args.to_string());
    (code == 0)
        .then(|| serde_json::from_str(&body).ok())
        .flatten()
}

fn flag(api: &PluginApi, name: &str) -> Value {
    action(api, RuntimeActionId::GetCliFlag, json!({"name":name}))
        .and_then(|mut response| response.get_mut("value").map(Value::take))
        .unwrap_or_default()
}

fn enabled(value: &Value) -> bool {
    value == true
        || value
            .as_str()
            .is_some_and(|text| !text.is_empty() && !text.eq_ignore_ascii_case("false"))
}

fn owner(token: *mut c_void) -> Option<Arc<Owner>> {
    OWNER
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .filter(|owner| owner.token == token as usize)
        .cloned()
}

fn finish(api: &PluginApi, result: Result<(), String>) {
    let code = match result {
        Ok(()) => 0,
        Err(error) => {
            // A terminal hangup may have closed stderr along with stdin.
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "rpi-tui: {error}");
            1
        }
    };
    action(
        api,
        RuntimeActionId::StdioLifecycle,
        json!({"op":"finish","exitCode":code}),
    );
}

extern "C" fn start(_: StablePluginEvent, token: *mut c_void) -> i32 {
    rpi_plugin_sdk::guard_or(1, || {
        let Some(owner) = owner(token) else { return 0 };
        let mut worker = owner
            .worker
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let shutdown = owner.stop.subscribe();
        if worker.is_some() || *shutdown.borrow() {
            return 0;
        }
        let api = owner.api;
        let reservation = owner
            .reservation
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let result = crate::terminal_thread().spawn(move || {
            let result = rpi_plugin_sdk::guard_or(Err("terminal worker panicked".into()), || {
                run_plugin(&api, shutdown, reservation)
            });
            finish(&api, result);
        });
        match result {
            Ok(thread) => *worker = Some(thread),
            Err(error) => finish(&api, Err(error.to_string())),
        }
        0
    })
}

fn run_plugin(
    api: &PluginApi,
    mut shutdown: watch::Receiver<bool>,
    reservation: Option<registry_owner::Reservation>,
) -> Result<(), String> {
    if *shutdown.borrow() {
        return Ok(());
    }
    let mode = flag(api, "tui");
    let automatic = automatic_startup(api);
    let mut open = match mode.as_str() {
        None | Some("true") => Open::New,
        Some("help") => {
            println!("rpi --tui[=resume|help] [--tui-screen=regular|fullscreen]\n{HELP}");
            return Ok(());
        }
        Some("resume") => Open::Picker,
        _ => return Err("use --tui, --tui=resume or --tui=help".into()),
    };
    let mut launch = LaunchOptions::from_host_args(std::env::args_os().skip(1))?;
    if let Some(area) = automatic.as_ref().and_then(|a| a.get("selectedArea")) {
        open = Open::SelectedArea {
            name: area["name"].as_str().unwrap().to_owned(),
            host: area["host"].as_str().unwrap().to_owned(),
            agent: area["agent"].as_str().unwrap().to_owned(),
            session: area["session"].as_str().unwrap().to_owned(),
        };
    } else if let Some(startup) = &automatic {
        launch.selection =
            startup["session"]
                .as_str()
                .map(|path| match startup["sessionId"].as_str() {
                    Some(id) => Open::ExactFile {
                        id: id.to_owned(),
                        path: path.into(),
                    },
                    None => Open::Selector(path.into()),
                });
        launch.session_dir = startup["sessionDir"].as_str().map(Into::into);
    }
    launch.native.permission_gate = enabled(&flag(api, "permission-gate"));
    launch.native.bypass = enabled(&flag(api, "bypass"));
    #[cfg(unix)]
    retain_signal_handler_image()?;
    let project = automatic
        .as_ref()
        .and_then(|startup| startup["cwd"].as_str().map(Into::into));
    let mut options = Options {
        reservation,
        native: std::env::current_exe().map_err(|error| error.to_string())?,
        project,
        fullscreen: if let Some(startup) = automatic {
            startup["screen"] == "fullscreen"
        } else {
            flag(api, "tui-screen")
                .as_str()
                .map(crate::fullscreen)
                .transpose()?
                .unwrap_or(true)
        },
        open,
        launch,
        launcher_session: action(
            api,
            RuntimeActionId::GetSessionBranch,
            json!({"customTypes":["rpi.tui.launcher-probe"],"limit":1}),
        )
        .and_then(|data| data["sessionId"].as_str().map(str::to_owned)),
        ..Default::default()
    };
    options.finish_launch()?;
    registry_owner::run(options, async {
        let host_shutdown = shutdown.wait_for(|stopping| *stopping);
        #[cfg(unix)]
        tokio::select! {
            _ = host_shutdown => {},
            _ = crate::terminal_signal() => {},
        }
        // The host owns the Windows console handler. A handler installed by
        // this DLL would retain a function pointer after SDK teardown.
        #[cfg(not(unix))]
        let _ = host_shutdown.await;
    })
}

#[cfg(unix)]
fn retain_signal_handler_image() -> Result<(), String> {
    static RETAINED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let retained = RETAINED.get_or_init(|| {
        let mut info = std::mem::MaybeUninit::<libc::Dl_info>::uninit();
        // SAFETY: dladdr initializes info on success. Its loader-owned path is
        // valid while this registration is live. Keep one reference because
        // crossterm and Tokio install signal handlers that can outlive teardown.
        #[allow(unsafe_code)]
        unsafe {
            if libc::dladdr(start as *const c_void, info.as_mut_ptr()) == 0 {
                return false;
            }
            let path = info.assume_init().dli_fname;
            !path.is_null() && !libc::dlopen(path, libc::RTLD_NOW | libc::RTLD_NOLOAD).is_null()
        }
    });
    if *retained {
        Ok(())
    } else {
        Err("could not retain the terminal event handler image".into())
    }
}

extern "C" fn begin_shutdown(token: *mut c_void) {
    rpi_plugin_sdk::guard_or((), || {
        if let Some(owner) = owner(token) {
            owner.stop.send_replace(true);
        }
    });
}

extern "C" fn end_shutdown(token: *mut c_void) -> i32 {
    rpi_plugin_sdk::guard_or(1, || {
        let Some(owner) = owner(token) else { return 0 };
        owner.stop.send_replace(true);
        let mut worker = owner
            .worker
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(worker) = worker.take() {
            let _ = worker.join();
        }
        let mut slot = OWNER.lock().unwrap_or_else(|error| error.into_inner());
        if slot
            .as_ref()
            .is_some_and(|current| current.token == owner.token)
        {
            slot.take();
        }
        0
    })
}

extern "C" fn stop(_: StablePluginEvent, token: *mut c_void) -> i32 {
    end_shutdown(token)
}

fn automatic_startup(api: &PluginApi) -> Option<Value> {
    if !flag(api, "tui").is_null() {
        return None;
    }
    let area = flag(api, "rpi-auto-area-v1");
    if ["name", "host", "agent", "session"]
        .iter()
        .all(|key| area[*key].as_str().is_some_and(|value| !value.is_empty()))
    {
        return Some(json!({"selectedArea":area,"screen":"regular","cwd":area["cwd"]}));
    }
    let startup = flag(api, "rpi-auto-tui-v2");
    (matches!(startup["screen"].as_str(), Some("regular" | "fullscreen"))
        && startup["sessionDir"].is_string()
        && startup["cwd"]
            .as_str()
            .is_some_and(|cwd| std::path::Path::new(cwd).is_absolute())
        && (startup["session"].is_null() || startup["session"].is_string()))
    .then_some(startup)
}

fn register(api: &PluginApi) -> i32 {
    let Some(register_flag) = api.register_flag else {
        return 1;
    };
    for (name, description) in [
        ("tui", "Open the RPC terminal frontend"),
        (
            "tui-screen",
            "Set the RPC terminal screen to regular or fullscreen",
        ),
    ] {
        if register_flag(
            StbStringRef::from_str(name),
            StbStringRef::from_str(description),
        ) != 0
        {
            return 1;
        }
    }
    if !enabled(&flag(api, "tui")) && automatic_startup(api).is_none() {
        return 0;
    }
    if ["webserver", "web", "acp", "http", "mcp", "webui", "server"]
        .iter()
        .any(|other| enabled(&flag(api, other)))
    {
        eprintln!("rpi-tui: --tui uses the terminal and cannot share it with another frontend");
        return 1;
    }
    if action(api, RuntimeActionId::StdioLifecycle, json!({"op":"status"})).is_none() {
        return 1;
    }
    let (Some(declare), Some(handler)) = (api.declare, api.register_event_handler) else {
        return 1;
    };
    let reservation = if automatic_startup(api).is_some() {
        let Ok(launch) = LaunchOptions::from_host_args(std::env::args_os().skip(1)) else {
            return 0;
        };
        match registry_owner::Reservation::preflight(&Options {
            launch,
            ..Default::default()
        }) {
            Ok(owner) => Some(owner),
            Err(error) => {
                eprintln!("rpi-tui: using the built-in terminal: {error}");
                return 0;
            }
        }
    } else {
        None
    };
    let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
    let context = token as *mut c_void;
    if let Some(lifecycle) = api.register_plugin_lifecycle {
        if lifecycle(begin_shutdown, end_shutdown, context) != 0 {
            return 1;
        }
    }
    if handler(EventTag::SessionStart, start, context) != 0
        || handler(EventTag::SessionShutdown, stop, context) != 0
    {
        return 1;
    }
    let mut slot = OWNER.lock().unwrap_or_else(|error| error.into_inner());
    if slot.is_some()
        || declare(StbStringRef::from_str(
            "{\"ownsStdio\":true,\"stdioSession\":\"ephemeral\"}",
        )) != 0
    {
        return 1;
    }
    *slot = Some(Arc::new(Owner {
        token,
        api: *api,
        stop: watch::channel(false).0,
        worker: Mutex::new(None),
        reservation: Mutex::new(reservation),
    }));
    0
}

rpi_plugin_sdk::export_shared_plugin!(register);
