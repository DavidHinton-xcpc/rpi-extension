//! Standalone service. Tasks and message-ID deduplication live in memory for
//! the lifetime of this process. Durable task storage is a future phase.

use clap::Parser;
use rpi_a2a_core::{AgentConfig, BackendError, SendText, Task, TaskBackend, TaskState};
use rpi_extcore::{
    host::{HostSession, SessionOptions},
    resources::{ResourceSelection, ResourceStartup, ResourceTools},
    run::RunOutcome,
};
use std::{
    collections::{HashMap, VecDeque},
    future::{Future, IntoFuture},
    io,
    net::SocketAddr,
    path::{Component, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{oneshot, watch},
    task::JoinSet,
};
use url::Url;
use uuid::Uuid;

const MAX_TASKS: usize = 256;
const MAX_WORKERS: usize = 4;
const MAX_MESSAGE_ID_BYTES: usize = 256;
const MAX_TEXT_BYTES: usize = 64 * 1024;
const RUN_TIMEOUT: Duration = Duration::from_secs(90);
const HTTP_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Parser)]
#[command(
    name = "rpi-a2a",
    version,
    about = "Serve a text-only rpi agent over A2A"
)]
struct Args {
    /// HTTP listener address.
    #[arg(long, env = "RPI_A2A_LISTEN", default_value = "127.0.0.1:17841")]
    listen: SocketAddr,
    /// Advertised HTTPS origin for an external reverse proxy.
    #[arg(long, env = "RPI_A2A_ORIGIN", value_parser = parse_origin)]
    origin: Option<Url>,
    /// Exact native provider ID.
    #[arg(long, env = "RPI_A2A_PROVIDER")]
    provider: String,
    /// Exact native model ID.
    #[arg(long, env = "RPI_A2A_MODEL")]
    model: String,
    /// Native executable name on PATH or a filesystem path.
    #[arg(long, default_value = "rpi")]
    rpi: PathBuf,
    /// Name advertised on the Agent Card.
    #[arg(long, env = "RPI_A2A_NAME", default_value = "rpi")]
    name: String,
}

fn parse_origin(value: &str) -> Result<Url, &'static str> {
    let url = Url::parse(value).map_err(|_| "expected an HTTPS origin")?;
    if url.scheme() != "https"
        || url.host().is_none()
        || url.authority().contains('@')
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("expected an HTTPS origin without credentials, path, query, or fragment");
    }
    Ok(url)
}

pub(crate) struct Config {
    listen: SocketAddr,
    origin: Option<Url>,
    name: String,
    bearer_token: String,
    model: NativeModel,
}

impl Config {
    pub(crate) fn from_plugin_env() -> Result<Self, Box<dyn std::error::Error>> {
        let mut args = Args::try_parse_from(["rpi-a2a"])?;
        args.rpi = std::env::current_exe()?;
        Self::from_args(args)
    }

    fn from_args(args: Args) -> Result<Self, Box<dyn std::error::Error>> {
        if [&args.name, &args.provider, &args.model]
            .iter()
            .any(|value| value.trim().is_empty())
        {
            return Err("--name, --provider, and --model must be nonempty".into());
        }
        if !args.listen.ip().is_loopback() {
            return Err("the A2A service must bind to a loopback IP; use an HTTPS reverse proxy for network access".into());
        }
        let bearer_token = std::env::var("RPI_A2A_TOKEN")
            .map_err(|_| "RPI_A2A_TOKEN must be set to a valid bearer token")?;
        let executable = if matches!(args.rpi.components().next(), Some(Component::Normal(_)))
            && args.rpi.components().count() == 1
        {
            args.rpi
        } else {
            std::path::absolute(args.rpi)?
        };
        Ok(Self {
            listen: args.listen,
            origin: args.origin,
            name: args.name,
            bearer_token,
            model: NativeModel {
                executable,
                provider: args.provider,
                model: args.model,
            },
        })
    }
}

/// Parse the service command line and serve until SIGINT or SIGTERM.
pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_args(Args::parse())?;
    serve_until(config, shutdown_signal()?).await
}

pub(crate) async fn serve_until(
    config: Config,
    shutdown: impl Future<Output = io::Result<()>>,
) -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind(config.listen).await?;
    let address = listener.local_addr()?;
    let endpoint = match config.origin {
        Some(origin) => origin.join("a2a")?,
        None => Url::parse(&format!("http://{address}/a2a"))?,
    };
    let backend = Arc::new(NativeBackend {
        model: Arc::new(config.model),
        tasks: Arc::new(Mutex::new(TaskStore::default())),
    });
    let app = rpi_a2a_core::router(
        AgentConfig {
            name: config.name,
            description: "Text-only rpi agent".into(),
            endpoint: endpoint.clone(),
            bearer_token: config.bearer_token,
        },
        backend.clone(),
    )?;
    let (stop_http, http_shutdown) = oneshot::channel();
    let server = axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = http_shutdown.await;
        })
        .into_future();
    tokio::pin!(server);
    eprintln!("rpi-a2a listening on {address}, advertising {endpoint}");
    let result = tokio::select! {
        result = &mut server => {
            backend.shutdown().await;
            result
        }
        shutdown_result = shutdown => {
            let _ = stop_http.send(());
            let (result, ()) = tokio::join!(
                tokio::time::timeout(HTTP_DRAIN_TIMEOUT, &mut server),
                backend.shutdown(),
            );
            shutdown_result.and(result.unwrap_or(Ok(())))
        }
    };
    result?;
    Ok(())
}

fn shutdown_signal() -> io::Result<impl Future<Output = io::Result<()>>> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut terminate = signal(SignalKind::terminate())?;
        Ok(async move {
            tokio::select! {
                _ = interrupt.recv() => (),
                _ = terminate.recv() => (),
            }
            Ok(())
        })
    }
    #[cfg(not(unix))]
    {
        Ok(tokio::signal::ctrl_c())
    }
}

struct NativeModel {
    executable: PathBuf,
    provider: String,
    model: String,
}

struct NativeBackend {
    model: Arc<NativeModel>,
    tasks: Arc<Mutex<TaskStore>>,
}

#[derive(Default)]
struct TaskStore {
    closing: bool,
    by_message: HashMap<String, String>,
    records: HashMap<String, Record>,
    workers: JoinSet<()>,
    settled: VecDeque<String>,
}

struct Record {
    message_id: String,
    input: Arc<str>,
    task: Task,
    stop: watch::Sender<bool>,
    settled: watch::Sender<bool>,
}

impl Record {
    fn request_cancel(&mut self) {
        self.stop.send_replace(true);
    }
}

impl NativeBackend {
    fn submit_task<F, R>(&self, request: SendText, run: F) -> Result<Task, BackendError>
    where
        F: FnOnce(Arc<str>, watch::Receiver<bool>) -> R + Send + 'static,
        R: Future<Output = Result<String, String>> + Send,
    {
        if request.message_id.len() > MAX_MESSAGE_ID_BYTES
            || request.message_id.trim().is_empty()
            || request.text.len() > MAX_TEXT_BYTES
            || request.text.trim().is_empty()
        {
            return Err(BackendError::InvalidInput);
        }
        let mut store = self.tasks.lock().expect("task store");
        if let Some(id) = store.by_message.get(&request.message_id) {
            let record = &store.records[id];
            return if record.input.as_ref() == request.text {
                Ok(record.task.clone())
            } else {
                Err(BackendError::Conflict)
            };
        }
        while store.workers.try_join_next().is_some() {}
        if store.closing || store.workers.len() >= MAX_WORKERS {
            return Err(BackendError::Busy);
        }

        if store.records.len() >= MAX_TASKS {
            let oldest = store.settled.pop_front().ok_or(BackendError::Busy)?;
            let expired = store
                .records
                .remove(&oldest)
                .expect("retained settled task");
            store.by_message.remove(&expired.message_id);
        }
        let id = Uuid::new_v4().to_string();
        let input: Arc<str> = request.text.into();
        let (stop, stopping) = watch::channel(false);
        let record = Record {
            message_id: request.message_id.clone(),
            input: input.clone(),
            task: Task {
                id: id.clone(),
                state: TaskState::Submitted,
                text: None,
            },
            stop,
            settled: watch::channel(false).0,
        };
        let accepted = record.task.clone();
        store.by_message.insert(request.message_id, id.clone());
        store.records.insert(id.clone(), record);
        // The service owns the workers. A dropped HTTP request cannot abandon one.
        let tasks = Arc::downgrade(&self.tasks);
        store.workers.spawn(async move {
            {
                let Some(tasks) = tasks.upgrade() else { return };
                let mut store = tasks.lock().expect("task store");
                let record = store.records.get_mut(&id).expect("admitted task");
                if !*record.stop.borrow() {
                    record.task.state = TaskState::Working;
                }
            }
            let result = run(input, stopping).await;
            let Some(tasks) = tasks.upgrade() else { return };
            let mut store = tasks.lock().expect("task store");
            let record = store.records.get_mut(&id).expect("admitted task");
            // Publish cancellation only after the native worker has finished cleanup.
            if *record.stop.borrow() {
                record.task.state = TaskState::Canceled;
            } else {
                match result {
                    Ok(text) => {
                        record.task.state = TaskState::Completed;
                        record.task.text = Some(text);
                    }
                    Err(_) => {
                        record.task.state = TaskState::Failed;
                        eprintln!("rpi-a2a task {id} failed");
                    }
                }
            }
            record.settled.send_replace(true);
            store.settled.push_back(id);
        });
        Ok(accepted)
    }

    async fn shutdown(&self) {
        let mut workers = {
            let mut store = self.tasks.lock().expect("task store");
            store.closing = true;
            for record in store.records.values_mut() {
                record.request_cancel();
            }
            std::mem::take(&mut store.workers)
        };
        while workers.join_next().await.is_some() {}
    }
}

#[async_trait::async_trait]
impl TaskBackend for NativeBackend {
    async fn submit(&self, request: SendText) -> Result<Task, BackendError> {
        let model = self.model.clone();
        self.submit_task(request, move |input, stop| async move {
            model.execute(&input, stop).await
        })
    }

    async fn get(&self, task_id: &str) -> Result<Task, BackendError> {
        self.tasks
            .lock()
            .expect("task store")
            .records
            .get(task_id)
            .map(|record| record.task.clone())
            .ok_or(BackendError::NotFound)
    }

    async fn cancel(&self, task_id: &str) -> Result<Task, BackendError> {
        let mut settled = {
            let mut store = self.tasks.lock().expect("task store");
            let record = store
                .records
                .get_mut(task_id)
                .ok_or(BackendError::NotFound)?;
            match record.task.state {
                TaskState::Canceled => return Ok(record.task.clone()),
                TaskState::Completed | TaskState::Failed => {
                    return Err(BackendError::NotCancelable)
                }
                _ => {
                    record.request_cancel();
                    record.settled.subscribe()
                }
            }
        };
        settled
            .wait_for(|done| *done)
            .await
            .map_err(|_| BackendError::Internal)?;
        Ok(Task {
            id: task_id.to_owned(),
            state: TaskState::Canceled,
            text: None,
        })
    }
}

impl NativeModel {
    async fn execute(
        &self,
        input: &str,
        mut stop: watch::Receiver<bool>,
    ) -> Result<String, String> {
        if *stop.borrow() {
            return Err("task canceled".into());
        }
        let workspace = tempfile::tempdir().map_err(|error| error.to_string())?;
        let project = workspace.path();
        let selection = ResourceSelection {
            version: 1,
            main_package: None,
            instructions: Vec::new(),
            skills: Vec::new(),
            extensions: Vec::new(),
            tools: ResourceTools::None {},
        };
        let session_id = Uuid::new_v4().to_string();
        // Startup has its own native deadlines. Await it so a canceled task
        // can shut the child down before its workspace and slot are released.
        let host = HostSession::spawn_options(SessionOptions {
            executable: self.executable.clone(),
            project: project.to_owned(),
            session_id: session_id.clone(),
            session_dir: Some(project.join("sessions")),
            saved_session: None,
            fork_source: None,
            timings_dir: project.join("timings"),
            model: Some(self.model.clone()),
            provider: Some(self.provider.clone()),
            permission_gate: false,
            bypass: false,
            resources: Some(ResourceStartup::Exact(selection)),
        })
        .await?;
        let result = tokio::select! {
            biased;
            _ = stop.wait_for(|canceled| *canceled) => Err("task canceled".into()),
            result = tokio::time::timeout(RUN_TIMEOUT, self.answer(&host, &session_id, input)) => {
                result.map_err(|_| "native run timed out".to_owned()).and_then(|answer| answer)
            }
        };
        host.shutdown().await;
        result
    }

    async fn answer(
        &self,
        host: &HostSession,
        session_id: &str,
        input: &str,
    ) -> Result<String, String> {
        // Exact startup checks the selection itself. Check loaded resources too.
        let observation = host
            .resource_state()
            .await
            .map_err(|error| error.to_string())?;
        if observation.session_id != session_id
            || ["loadedSkills", "loadedExtensions", "modelEffectiveTools"]
                .iter()
                .any(|field| {
                    !observation.body[*field]
                        .as_array()
                        .is_some_and(Vec::is_empty)
                })
        {
            return Err("native rpi loaded unexpected resources".into());
        }
        let state = host.state().await?;
        if state["provider"].as_str() != Some(self.provider.as_str())
            || state["modelId"].as_str() != Some(self.model.as_str())
        {
            return Err("native rpi selected a different provider or model".into());
        }
        let quoted = serde_json::to_string(input).map_err(|error| error.to_string())?;
        let prompt = format!("Respond in plain text to the request in the JSON string below, using only its supplied context. If external actions or files are needed, explain what is missing.\n\nRequest (JSON string)\n{quoted}");
        let mut run = host.begin_prompt(prompt).await?;
        loop {
            let event = run.events.recv().await.map_err(|error| error.to_string())?;
            match run.tracker.observe(&event, false).outcome {
                None => continue,
                Some(Ok(RunOutcome::Completed)) => {
                    return event["finalText"]
                        .as_str()
                        .filter(|text| text.len() <= MAX_TEXT_BYTES && !text.trim().is_empty())
                        .map(str::to_owned)
                        .ok_or_else(|| {
                            "native rpi returned missing, empty, or oversized text".into()
                        });
                }
                Some(Ok(_)) => return Err("native rpi did not complete its reply".into()),
                Some(Err(error)) => return Err(error),
            }
        }
    }
}
