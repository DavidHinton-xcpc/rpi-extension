use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rpi_extcore::host::HostSession;
use rpi_extcore::reply::ReplyKind;
use rpi_extcore::service::{self, BackendConfig, Service};
use rpi_tui::program_status::{BlockedKind, ProgramState};
use serde_json::{json, Value};
use tokio::sync::broadcast;
use tokio::task::JoinSet;

use crate::appearance::{self, DoubleEscape, Preferences, ThemeChoice};
use crate::options_picker::{OptionRow, OptionsPicker, Pick, SettingsPage};
use crate::provider_auth::{self, Login, OAuthAction, ProviderForm};
use crate::provider_menu;
use crate::remote::{RemoteEvent, RemoteSession};
use crate::resource_browser::{Group, ResourceBrowser, SkillVisibility};
use crate::session::Session;
use crate::session::HISTORY_PAGE_SIZE;
use crate::session_export::Export;
use crate::session_menu::SessionMenu;
use crate::suggestion;
use crate::tree::Tree;
use crate::ui::{Draft, HistoryStep, Input, Screen, Shortcut};
use crate::{Open, Options};

const FRONTEND_COMMANDS: &[(&str, &str)] = &[
    ("/abort", "Cancel the active operation"),
    ("/commands", "List commands"),
    ("/dequeue", "Recall queued drafts"),
    ("/detach-images", "Remove staged images"),
    ("/draft-next", "Load the next recovered draft"),
    ("/find", "Search the visible transcript"),
    ("/models", "List available models"),
    ("/older", "Load earlier messages"),
    ("/prompts", "Browse prompt templates"),
    ("/queue", "List pending messages"),
    ("/resume-pending", "Continue an interrupted run"),
    (
        "/tidy",
        "Show Tidy mode or set it with /tidy on or /tidy off",
    ),
];

const TICK: Duration = Duration::from_millis(16);

pub async fn run(options: Options, stop: impl Future<Output = ()>) -> Result<(), String> {
    // Styling also happens while constructing rows, outside the renderer.
    // Re-enter this terminal's palette on every poll of the input/event loop.
    let display = Arc::new(rpi_tui::display_context::DisplayContext::new(
        rpi_tui::get_capabilities(),
    ));
    rpi_tui::display_context::scope(Some(display), run_terminal(options, stop)).await
}

async fn run_terminal(mut options: Options, stop: impl Future<Output = ()>) -> Result<(), String> {
    let initial = std::mem::take(&mut options.launch.initial).prepare(&options.project_dir()?)?;
    let mut screen = Screen::open(options.fullscreen, &options.launch)?;
    tokio::pin!(stop);
    if let Open::Remote(address) = &options.open {
        let token = options
            .token
            .or_else(|| std::env::var("RPI_SERVER_TOKEN").ok())
            .filter(|token| !token.trim().is_empty());
        let (remote, mut events) = tokio::select! {
            result = RemoteSession::connect(address, token.as_deref()) => result?,
            _ = &mut stop => return Ok(()),
        };
        let mut remote = Arc::new(remote);
        let session = Session::Remote(remote.clone());
        let mut projection = rpi_extcore::message::LiveMessageProjection::default();
        let mut commands = JoinSet::new();
        let mut state = ViewState {
            native_bin: options.native.clone(),
            remote: true,
            ..Default::default()
        };
        let result = tokio::select! {
            result = run_session(&session, &mut screen, &mut commands, &mut state, None, initial, async || {
                match events.recv().await? {
                    RemoteEvent::Native(mut value) => {
                        projection.project(&mut value);
                        Ok(Update::Event(value))
                    }
                    RemoteEvent::Lagged(skipped) => Ok(Update::Refresh(Some(skipped))),
                }
            }) => result.map(|_| ()),
            _ = &mut stop => Ok(()),
        };
        commands.shutdown().await;
        drop(session);
        drop(screen);
        let cleanup = Arc::get_mut(&mut remote)
            .ok_or("remote RPC commands are still owned")?
            .stop()
            .await;
        return result.and(cleanup);
    }
    let check_updates = crate::updates::enabled(options.launch.native.offline)
        && options.launch.native.required_resources.is_none()
        && !matches!(options.open, Open::Transition(..));
    let native_bin = options.native.clone();
    let config = BackendConfig {
        project: options.project_dir()?,
        rpi_bin: options.native,
        registry: options.registry,
        session_dir: options.launch.session_dir,
        ..BackendConfig::default()
    };
    if (options.host_socket.is_some()
        || matches!(options.open, Open::Area(_) | Open::SelectedArea { .. }))
        && (options.launch.native != Default::default()
            || options.launch.child != Default::default())
    {
        return Err("configure native startup options on the shared Host".into());
    }
    let mode = if matches!(options.open, Open::Area(_) | Open::SelectedArea { .. }) {
        SessionMode::Fixed
    } else if options.launch.native.mini {
        SessionMode::Mini
    } else if options.launch.native.no_session {
        SessionMode::Ephemeral
    } else {
        SessionMode::Local
    };
    let session_dir = config.session_dir.clone();
    let default_dir = std::env::var_os("RPI_CODING_AGENT_SESSION_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| config.project.join(".rpi/sessions"));
    let service = match options.host_socket {
        Some(socket) => Service::with_local_host_socket(config, socket).await,
        None => {
            let attached = matches!(options.open, Open::Area(_) | Open::SelectedArea { .. });
            let mut startup = options.launch.native;
            startup.local_user_shell = !attached;
            // The TUI owns the terminal while this process's RPC child runs.
            // Forwarding the child's raw stderr would paint over the
            // alt-screen frame and over any open dialog. A shared Host socket
            // or area owns its own child and requires default startup options.
            if options.host_socket.is_none() && !attached {
                startup.suppress_child_stderr = true;
            }
            Service::with_native_launch(config, startup, options.launch.child)
        }
    }
    .map_err(|error| error.to_string())?;
    let state = ViewState {
        mode,
        native_bin,
        ..Default::default()
    };
    let result = tokio::select! {
        result = run_local(service.clone(), &mut screen, options.open, options.launcher_session.as_deref(), state, initial, check_updates) => result,
        _ = &mut stop => Ok(None),
    };
    // Keep the input reader in raw mode through child shutdown. Otherwise
    // a repeated Ctrl+C can echo into the transcript before the exit hint.
    service.shutdown().await;
    drop(screen);
    if let Some((id, mode)) = result? {
        use std::io::Write;
        let mut out = std::io::stdout().lock();
        if mode == SessionMode::Local {
            let custom = session_dir.as_deref().filter(|dir| *dir != default_dir);
            if let Some(command) = resume_command(&id, custom) {
                let _ = writeln!(out, "\x1b[2mTo resume this session:\x1b[0m {command}");
            }
        }
        let _ = writeln!(out, "\nGoodbye!");
    }
    Ok(())
}

fn native_id(text: &str) -> bool {
    text.len() == 36 && uuid::Uuid::try_parse(text).is_ok()
}

// Print only a usable local command after the terminal has been restored.
// Session directories may contain shell metacharacters or control bytes.
fn resume_command(id: &str, custom: Option<&std::path::Path>) -> Option<String> {
    if !native_id(id) {
        return None;
    }
    let mut command = String::from("rpi");
    if let Some(dir) = custom {
        let path = dir.to_str()?;
        if path.is_empty() || path.contains(char::is_control) {
            return None;
        }
        command.push_str(" --session-dir ");
        if path
            .chars()
            .all(|c| c.is_alphanumeric() || "/._-".contains(c))
        {
            command.push_str(path);
        } else if path.contains(['$', '`', '!', '"', '\\']) {
            command.push('\'');
            command.push_str(&path.replace('\'', "'\\''"));
            command.push('\'');
        } else {
            command.push('"');
            command.push_str(path);
            command.push('"');
        }
    }
    Some(format!("{command} --session {id}"))
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SessionMode {
    #[default]
    Fixed,
    Local,
    Ephemeral,
    Mini,
}

impl SessionMode {
    fn can_switch(self) -> bool {
        self != Self::Fixed
    }
}

const MINI_RESTRICTION: &str = "--mini does not support saved sessions or session exports.";

async fn run_local(
    mut service: Arc<Service>,
    screen: &mut Screen,
    open: Open,
    launcher: Option<&str>,
    mut state: ViewState,
    mut initial: VecDeque<Value>,
    check_updates: bool,
) -> Result<Option<(String, SessionMode)>, String> {
    let Some(mut id) = open_session(&service, screen, open, launcher).await? else {
        return Ok(None);
    };
    let mut notice = None;
    state.suggest_session = Arc::new(Mutex::new(id.clone()));
    if check_updates {
        state
            .update_check
            .spawn(crate::updates::check(state.native_bin.clone()));
    }
    // Leaving the session (normal end or error) invalidates every in-flight
    // suggestion task.
    let _suggestion_scope = SuggestionScope(state.suggest_generation.clone());
    loop {
        let host = service
            .live_session(&id)
            .await
            .ok_or("native RPC session is unavailable")?;
        let subscription = service
            .subscribe_events(&id, Some(u64::MAX))
            .await
            .ok_or("native RPC event stream is unavailable")?;
        let mut events = subscription.receiver;
        let mut closed = subscription.closing;
        let session = Session::Local {
            service: service.clone(),
            host,
            id: id.clone(),
        };
        let action = run_session(&session, screen, &mut JoinSet::new(), &mut state, notice.take(), std::mem::take(&mut initial), async || {
            tokio::select! {
                _ = closed.wait_for(|closed| *closed) => Err("native RPC session closed".into()),
                update = events.recv() => match update {
                    Ok(event) => Ok(Update::Sequenced(event.seq, event.value)),
                    Err(broadcast::error::RecvError::Lagged(_)) => Ok(Update::Refresh(None)),
                    Err(broadcast::error::RecvError::Closed) => Err("native RPC event stream closed".into()),
                }
            }
        }).await?;
        let Some(action) = action else {
            return Ok(Some((id, state.mode)));
        };
        let entering_saved = matches!(
            action,
            SessionAction::Resume(_) | SessionAction::Selected(..) | SessionAction::Import(_)
        );
        let target = if entering_saved {
            service.for_saved_session()?
        } else {
            service.clone()
        };
        let switched = match open_next(&target, screen, &id, &action).await {
            Ok(Some(next)) if next != id => {
                if entering_saved {
                    state.mode = SessionMode::Local;
                    service = target;
                }
                let mut message = action.notice(
                    &next,
                    matches!(state.mode, SessionMode::Mini | SessionMode::Ephemeral),
                );
                if action.carries_lane_choices() {
                    if let Err(error) = session.carry_lane_choices(&next).await {
                        message.push_str(&format!(" Could not restore session settings: {error}"));
                    }
                }
                let reply = service::close_idle_session(&service, id).await;
                if let Err(error) = checked(reply.kind, reply.value) {
                    message.push_str(&format!(" Previous session is still owned: {error}"));
                }
                // A fresh session in the current project keeps the pending
                // prompt, including staged images. Don't transfer files to
                // another project or an existing conversation silently.
                if action.carries_drafts() {
                    screen.show_staged_image_count();
                } else if screen.has_attachments() {
                    screen.clear_attachments();
                    message.push_str(" Cleared staged images on session switch.");
                }
                notice = Some(Ok(message));
                id = next;
                true
            }
            Ok(_) => false,
            Err(error) => {
                notice = Some(Err(error));
                false
            }
        };
        if switched {
            screen.show_updates(Vec::new());
            screen.set_ghost_suggestion(None);
            // An in-flight suggestion belongs to the previous session.
            if let Ok(mut session) = state.suggest_session.lock() {
                *session = id.clone();
            }
        }
        state.reset_after_switch(switched.then_some(&action));
    }
}

type CommandTasks = JoinSet<(String, Option<String>, Result<Value, String>)>;

enum SlashTarget {
    Command(Option<String>),
    Template,
    Prompt,
}

enum SessionAction {
    New,
    Resume(String),
    Selected(String, std::path::PathBuf, std::path::PathBuf),
    Fork(Option<String>),
    Import(String),
}

impl SessionAction {
    fn carries_drafts(&self) -> bool {
        matches!(self, Self::New)
    }

    fn carries_lane_choices(&self) -> bool {
        matches!(self, Self::New | Self::Fork(_))
    }

    fn busy_shell(&self) -> &'static str {
        match self {
            Self::New => "Wait for the !command to finish before starting a new session, or press Esc to cancel it.",
            Self::Fork(_) => "Wait for the !command to finish before forking a session, or press Esc to cancel it.",
            Self::Import(_) => "Wait for the !command to finish before importing a session, or press Esc to cancel it.",
            _ => "Wait for the !command to finish before switching sessions, or press Esc to cancel it.",
        }
    }

    fn notice(&self, id: &str, ephemeral: bool) -> String {
        match self {
            Self::New if ephemeral => "Started a new ephemeral session (--no-session).".into(),
            Self::New => format!("Started new session {id}."),
            Self::Fork(_) => "Forked into a new session.".into(),
            Self::Selected(_, _, path) => format!("Switched to session {}.", path.display()),
            Self::Import(path) => format!("Imported session from {path}"),
            _ => format!("Switched to session {id}."),
        }
    }
}

async fn open_next(
    service: &Service,
    screen: &Screen,
    current: &str,
    action: &SessionAction,
) -> Result<Option<String>, String> {
    let project = service::session_project(service, current).await?;
    match action {
        SessionAction::New => {
            let (kind, reply) = service::create_session(
                service,
                service::CreateSessionRequest {
                    project_id: Some(project.id.clone()),
                    ..Default::default()
                },
            )
            .await;
            Ok(Some(required_id(&checked(kind, reply)?)?))
        }
        SessionAction::Resume(id) if id == current => Ok(None),
        SessionAction::Resume(id) => reopen_in(service, id.clone(), Some(&project.id))
            .await
            .map(Some),
        SessionAction::Selected(id, cwd, _) => {
            open_selected(service, id.clone(), cwd).await.map(Some)
        }
        SessionAction::Import(path) => {
            screen.status("Importing native session…");
            let id =
                service::import_into_project(service, &project.root.join(path), Some(&project.id))
                    .await
                    .map_err(|(_, error)| {
                        let detail = error["error"]
                            .as_str()
                            .unwrap_or("Native session import failed");
                        format!(
                            "Could not import session: {}",
                            detail.strip_prefix("error: ").unwrap_or(detail)
                        )
                    })?;
            reopen_in(service, id, Some(&project.id)).await.map(Some)
        }
        SessionAction::Fork(entry_id) => {
            screen.status("Forking native session…");
            let reply = service::fork_session(
                service,
                current.to_owned(),
                service::ForkRequest {
                    entry_id: entry_id.clone(),
                    title: None,
                },
            )
            .await;
            let result = checked(reply.kind, reply.value).map_err(|error| {
                if let Some(id) = entry_id {
                    if error.contains("Entry not found:") {
                        return format!(
                            "Could not fork session: entry {id} not found. Check /tree."
                        );
                    }
                }
                error
            })?;
            Ok(Some(required_id(&result)?))
        }
    }
}

enum Update {
    Event(Value),
    Sequenced(u64, Value),
    Refresh(Option<u64>),
}

async fn run_session(
    session: &Session,
    screen: &mut Screen,
    commands: &mut CommandTasks,
    state: &mut ViewState,
    notice: Option<Result<String, String>>,
    mut initial: VecDeque<Value>,
    mut next: impl AsyncFnMut() -> Result<Update, String>,
) -> Result<Option<SessionAction>, String> {
    let can_switch = state.mode.can_switch();
    // A failed switch or a resume of the current session refreshes the
    // same transcript. Keep its temporary notices until the next turn.
    let prior_notices = (!matches!(notice, Some(Ok(_)))).then(|| screen.current_notices());
    screen.reset_prompt_history();
    screen.configure_images(session.prompt_images());
    state.startup = screen.configure_project(session.local_resources().await);
    // Quiet startup only suppresses the initial banner. Native switches rebuild
    // the capability header when the new session has been admitted.
    state.show_header = !state.startup.quiet_startup || matches!(notice, Some(Ok(_)));
    let display = if matches!(session, Session::Local { host, .. } if host.supports_command("get_session_display"))
    {
        session
            .command(json!({"type":"get_session_display"}))
            .await
            .unwrap_or_default()
    } else {
        Value::Null
    };
    screen.set_hide_thinking(
        display["hideThinking"]
            .as_bool()
            .unwrap_or(state.startup.hide_thinking),
    );
    screen.set_tool_outputs_expanded(display["toolOutputsExpanded"] == true);
    screen.reset_header();
    screen.pending_queue(&Value::Null);
    state.refresh_snapshot(session, screen).await?;
    screen.durable_notice(crate::durable::notice::read(session).await.as_deref());
    screen.document(&Value::Null);
    screen.reset_side_view();
    screen.set_panels(Value::Null);
    state.configure_extension_ui(session, screen).await;
    state.render_status(screen);
    if let Some(rows) = prior_notices {
        screen.restore_notices(rows);
    }
    match notice {
        Some(Ok(message)) => screen.notice(&message),
        Some(Err(error)) => screen.error(&error),
        None => {}
    }
    // The owned local child is subscribed and its transcript is visible.
    // Shared Host and remote sessions keep control of their own runs.
    if initial.is_empty()
        && can_switch
        && state.pending_resume
        && !state.running
        && session.supports("resume_pending")
    {
        if let Err(error) = state
            .start_operation(session, screen, json!({"type":"resume_pending"}))
            .await
        {
            screen.notice(&error);
        }
    }
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    // The input reader wakes this loop as soon as it queues a key, so the
    // editor and the host completion lookup react without waiting for the
    // 16 ms repaint tick (the native TUI's key thread runs synchronously).
    let input_wake = screen.input_wake();
    let mut editor_tick = tokio::time::interval(Duration::from_millis(100));
    editor_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut theme_tick = tokio::time::interval(Duration::from_secs(1));
    theme_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut git_tick = tokio::time::interval(Duration::from_secs(2));
    git_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let outcome = loop {
        // A native switch can be submitted while the prompt is running.
        // Keep pumping the current session through its settlement and any
        // questions. Never transfer a live writer into the next session.
        if !state.running
            && state.dialogs.is_empty()
            && !screen.dialog_open()
            && commands.is_empty()
            && initial.is_empty()
        {
            if let Some(action) = state.after_turn.take() {
                if state.user_shell.is_some() {
                    screen.notice(action.busy_shell());
                } else {
                    break Ok(Some(action));
                }
            }
        }
        // Follow the native startup order, waiting for each run to settle
        // without blocking the event pump or sending an interactive draft.
        if !state.running && state.dialogs.is_empty() {
            if let Some(request) = initial.pop_front() {
                match session.submit_prompt(request, None).await {
                    Ok(_) => {
                        state.running = true;
                        state.render_status(screen);
                    }
                    Err(error) => {
                        initial.clear();
                        screen.error(&error);
                    }
                }
            }
        }
        tokio::select! {
            result = state.update_check.join_next(), if !state.update_check.is_empty() => {
                if let Some(Ok(notices)) = result {
                    screen.show_updates(notices);
                }
            }
            _ = theme_tick.tick() => screen.poll_theme_file(),
            _=git_tick.tick(), if can_switch && matches!(session,Session::Local{..}) => {
                let cwd=std::path::PathBuf::from(&state.cwd);
                let branch=tokio::task::spawn_blocking(move ||crate::footer::git_branch(&cwd)).await.unwrap_or_default();
                if state.git_branch!=branch {state.git_branch=branch;state.render_status(screen);}
            }
            _ = async { tokio::select! { _ = tick.tick() => {}, _ = input_wake.notified() => {} } } => {
                // An arrow or a shortcut can leave the draft unchanged and produce no
                // Input. Let the editor handle it, then cancel before checking the deadline.
                let keys_before = screen.key_sequence();
                let input = if let Some(menu) = state.sessions.as_mut().filter(|_| state.dialogs.is_empty()) {
                    screen.poll_picker(menu)?
                } else {
                    match screen.poll()? {
                        // Finish this key before a new dialog or an extension
                        // edit can change what Enter would act on.
                        Some(Input::Shortcut(Shortcut::ResolveCompletion(key))) => {
                            match state.lookup_completion(session, screen).await {
                                Ok(()) => screen.finish_completion(key)?,
                                Err(error) => {
                                    screen.notice(&error);
                                    None
                                }
                            }
                        }
                        input => input,
                    }
                };
                if state.auto_submit.is_some() && (screen.key_sequence() != keys_before || input.is_some()) {
                    state.auto_submit = None;
                    state.update_draft_status(screen);
                }
                let input = input.or_else(|| state.editor_auto_submit(screen));
                if input.is_none() {
                    state.load_session_rows(screen).await;
                    if let Some(tree) = &mut state.tree {
                        match tree.search_step(session).await {
                            Ok(true) => {
                                screen.refresh_picker();
                                if let Some(target) = tree.take_pending_selection() {
                                    if let Err(error) = state.navigate_tree(session, screen, target).await {
                                        screen.notice(&error);
                                    }
                                    state.render_status(screen);
                                }
                            }
                            Ok(false) => {},
                            Err(error) => {
                                state.tree = None;
                                state.render_status(screen);
                                screen.notice(&error);
                            }
                        }
                    }
                }
                if let Some(input) = input {
                    if matches!(input, Input::Escape | Input::Interrupt)
                        || matches!(&input, Input::Submit { text, .. } if text.trim() == "/abort")
                    {
                        initial.clear();
                    }
                    match state.handle_input(session, screen, input, commands).await {
                        Ok(true) => break Ok(state.next_session.take()),
                        Ok(false) => {},
                        Err(error) => screen.notice(&error),
                    }
                }
                // Publish the editor and refresh its menu right after the key
                // that changed it. `publish_editor` skips unchanged drafts, so
                // the idle 16 ms ticks cost only a comparison.
                if state.share_editor {
                    state.publish_editor(session, screen).await;
                }
            }
            _ = editor_tick.tick() => {
                screen.tick_working(state.retry.is_some());
            }
            output = commands.join_next(), if !commands.is_empty() => {
                match output {
                    Some(Ok((name, _, Err(error)))) if name == "durable_view" => screen.error(&error),
                    Some(Ok((name, _, result))) if name == "oauth" => {
                        state.oauth_result(session, screen, commands, result);
                    }
                    Some(Ok((name, _, Ok(result)))) if name == "/reload" => {
                        if result["hadErrors"] != true && screen.discover_themes() {
                            screen.reconcile_theme(session.local_resources().await);
                        }
                        let summary = result["summary"].as_str().unwrap_or("Resource reload finished");
                        if result["hadErrors"] == true {
                            screen.error(summary);
                        } else if result["hadWarnings"] == true {
                            screen.notice(&format!("{summary} (with warnings)"));
                        } else {
                            screen.notice(summary);
                        }
                        for detail in result["details"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                            screen.notice(detail);
                        }
                        if result["hadErrors"] != true {
                            state.update_model(session).await?;
                            state.configure_extension_ui(session,screen).await;
                            state.refresh_header(session,screen).await;
                            state.render_status(screen);
                        }
                    }
                    Some(Ok((name, id, Ok(result)))) => state.command_result(screen, name, id, result),
                    Some(Ok((_, _, Err(error)))) => screen.notice(&error),
                    Some(Err(error)) => screen.notice(&error.to_string()),
                    None => {},
                }
            }
            update = next() => match update? {
                Update::Event(value) => state.apply_event(session, screen, &value).await?,
                Update::Sequenced(seq, _) if seq <= state.seq => {},
                Update::Sequenced(seq, value) if seq == state.seq + 1 => {
                    state.seq = seq;
                    state.apply_event(session, screen, &value).await?;
                }
                Update::Sequenced(..) | Update::Refresh(None) => state.refresh_snapshot(session, screen).await?,
                Update::Refresh(Some(skipped)) => {
                    state.refresh_snapshot(session, screen).await?;
                    screen.notice(&format!("Remote event stream skipped {skipped} updates. Refreshed committed history."));
                }
            }
        }
        let selector = state.sessions.is_some()
            || state.options.is_some()
            || state.resources.is_some()
            || state.tree.is_some()
            || state
                .command_dialog
                .as_ref()
                .is_some_and(|d| d.value["kind"] == "selector");
        if state.share_editor
            && selector != state.extension_prompt_open
            && !matches!(state.login, Some(Login::Waiting { .. }))
        {
            state.extension_prompt_open = selector;
            if session.supports("extension_prompt") {
                let _ = session
                    .command(json!({"type":"extension_prompt","open":selector}))
                    .await;
            }
        }
    };
    commands.shutdown().await;
    screen.document(&Value::Null);
    screen.reset_side_view();
    screen.set_panels(Value::Null);
    screen.clear_user_shell();
    screen.clear_completion();
    screen.configure_shortcuts(&Value::Null);
    if state.extension_prompt_open && session.supports("extension_prompt") {
        let _ = session
            .command(json!({"type":"extension_prompt","open":false}))
            .await;
    }
    outcome
}

async fn open_session(
    service: &Arc<Service>,
    screen: &Screen,
    open: Open,
    launcher: Option<&str>,
) -> Result<Option<String>, String> {
    match open {
        Open::New => {
            screen.status("Opening native RPC session…");
            let (kind, reply) = service::create_session(service, Default::default()).await;
            Ok(Some(required_id(&checked(kind, reply)?)?))
        }
        Open::Saved(id) => reopen(service, id).await.map(Some),
        Open::ExactFile { id, path } => service::open_local_session_file(service, id, path)
            .await
            .map(Some)
            .map_err(|(_, error)| {
                error["error"]
                    .as_str()
                    .unwrap_or("native session restore failed")
                    .to_owned()
            }),
        Open::Latest | Open::Selector(_) | Open::Fork { .. } => {
            let selector = match &open {
                Open::Selector(s) | Open::Fork { selector: s, .. } => Some(s.as_str()),
                _ => None,
            };
            let projects = service::list_projects(service).await;
            let project = projects["defaultProjectId"]
                .as_str()
                .ok_or("No startup project")?;
            let index = service::local_session_index(service, project, true)
                .await
                .map_err(crate::session_menu::discovery_error)?;
            let selected = match selector {
                Some(name) => index
                    .matching(name)
                    .map_err(crate::session_menu::discovery_error)?,
                None => index
                    .latest(launcher)
                    .await
                    .map_err(crate::session_menu::discovery_error)?
                    .ok_or("No saved session to continue")?,
            };
            let id = service::open_local_catalog_entry(
                service,
                selected.id.clone(),
                &selected.cwd,
                selector.map(std::path::Path::new).filter(|p| {
                    p.parent()
                        .is_some_and(|parent| !parent.as_os_str().is_empty())
                }),
            )
            .await
            .map_err(|(_, e)| {
                e["error"]
                    .as_str()
                    .unwrap_or("session open failed")
                    .to_owned()
            })?;
            if let Open::Fork { entry, at, .. } = open {
                let reply = match entry {
                    Some(entry) if !at => {
                        service::fork_session_before(service, id.clone(), entry).await
                    }
                    entry_id => {
                        service::fork_session(
                            service,
                            id.clone(),
                            service::ForkRequest {
                                entry_id,
                                title: None,
                            },
                        )
                        .await
                    }
                };
                let _ = service::close_idle_session(service, id).await;
                Ok(Some(required_id(&checked(reply.kind, reply.value)?)?))
            } else {
                Ok(Some(id))
            }
        }
        Open::Transition(id, transition) => {
            let operation = service
                .apply_native_transition(id.clone(), transition)
                .await
                .map_err(|e| e.to_string())?;
            if !matches!(
                operation.status,
                rpi_extcore::resources::ResourceOperationStatus::Applied
            ) {
                return Err(operation
                    .error
                    .unwrap_or_else(|| "Resource transition was not applied".into()));
            }
            if service.live_session(&id).await.is_none() {
                reopen(service, id.clone()).await?;
            }
            Ok(Some(id))
        }
        Open::Picker => picker(service, screen, launcher).await,
        Open::SelectedArea {
            name,
            host,
            agent,
            session,
        } => {
            screen.status("Attaching to native Host area…");
            service
                .attach_selected_host_area(&name, &host, &agent, &session)
                .await?;
            Ok(Some(session))
        }
        Open::Area(area) => {
            screen.status("Attaching to native Host area…");
            service.attach_host_area(&area).await?;
            for entry in default_project_sessions(service).await {
                let id = required_id(&entry)?;
                if service.live_session(&id).await.is_some() {
                    return Ok(Some(id));
                }
            }
            Err("native Host area did not yield a session".into())
        }
        Open::Remote(_) => unreachable!("remote connection has no local service"),
    }
}

async fn reopen(service: &Service, id: String) -> Result<String, String> {
    reopen_in(service, id, None).await
}

async fn reopen_in(service: &Service, id: String, project: Option<&str>) -> Result<String, String> {
    let (kind, reply) = service::open_saved_session(service, id.clone(), project).await;
    checked(kind, reply)?;
    Ok(id)
}

async fn default_project_sessions(service: &Service) -> Vec<Value> {
    let projects = service::list_projects(service).await;
    let project_id = projects["defaultProjectId"].as_str().map(str::to_owned);
    service::list_sessions(
        service,
        service::SessionListQuery {
            project_id,
            archived: Some(false),
            ..Default::default()
        },
    )
    .await
    .get_mut("sessions")
    .and_then(|sessions| sessions.as_array_mut().map(std::mem::take))
    .unwrap_or_default()
}

async fn open_selected(
    service: &Service,
    id: String,
    cwd: &std::path::Path,
) -> Result<String, String> {
    service::open_local_catalog_entry(service, id, cwd, None)
        .await
        .map_err(|(_, e)| {
            e["error"]
                .as_str()
                .unwrap_or("Cannot open session")
                .to_owned()
        })
}

async fn picker(
    service: &Arc<Service>,
    screen: &Screen,
    launcher: Option<&str>,
) -> Result<Option<String>, String> {
    let projects = service::list_projects(service).await;
    let project = projects["defaultProjectId"]
        .as_str()
        .ok_or("Missing session project")?;
    let mut menu = SessionMenu::open(service, project.to_owned(), launcher, true).await?;
    screen.resume_picker(&menu.view);
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        match screen.poll_picker(&mut menu)? {
            Some(Input::Escape) if screen.clear_resume_filter(&menu.view) => {}
            Some(Input::Escape | Input::Interrupt) => {
                screen.close_resume_picker();
                return Ok(None);
            }
            Some(Input::Shortcut(Shortcut::CompleteCommand)) => {
                menu.toggle(service).await?;
                screen.resume_picker(&menu.view);
            }
            Some(Input::Submit { .. }) => {
                if let Some((id, cwd, _)) = menu.selected() {
                    screen.close_resume_picker();
                    return open_selected(service, id, &cwd).await.map(Some);
                }
            }
            _ if menu.has_more() && menu.load_more().await? => screen.resume_picker(&menu.view),
            _ => {}
        }
    }
}

fn model_identity(model: &Value) -> Option<(&str, &str, String)> {
    let provider = model["provider"].as_str()?;
    let id = model["id"].as_str()?;
    Some((provider, id, format!("{provider}/{id}")))
}

fn exact_model<'a>(data: &'a Value, term: &str) -> Option<(&'a str, &'a str)> {
    let models = || {
        data["models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(model_identity)
    };
    let mut qualified = models().filter(|(_, _, name)| name.eq_ignore_ascii_case(term));
    if let Some((provider, id, _)) = qualified.next() {
        return qualified.next().is_none().then_some((provider, id));
    }
    // An explicitly named provider wins. The native selector also accepts
    // anthropic/<id> for a single Anthropic Messages compatible gateway.
    if let Some((_, id)) = term
        .split_once('/')
        .filter(|(provider, id)| provider.eq_ignore_ascii_case("anthropic") && !id.is_empty())
    {
        let mut compatible = data["models"]
            .as_array()?
            .iter()
            .filter(|model| model["api"] == "anthropic-messages")
            .filter_map(model_identity)
            .filter(|(_, model_id, _)| model_id.eq_ignore_ascii_case(id));
        if let Some((provider, id, _)) = compatible.next() {
            return compatible.next().is_none().then_some((provider, id));
        }
    }
    let mut bare = models().filter(|(_, id, _)| id.eq_ignore_ascii_case(term));
    let (provider, id, _) = bare.next()?;
    bare.next().is_none().then_some((provider, id))
}

// Match the native editor's ThinkingLevel parser. An exact provider label
// wins over case folding, even when the model offers both HIGH and high.
fn thinking_label<'a>(input: &'a str, advertised: &Value) -> Option<&'a str> {
    const STANDARD: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];
    if input.is_empty()
        || input.len() > 64
        || input.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let Some(levels) = advertised["levels"].as_array() else {
        return Some(input);
    };
    if levels.iter().any(|level| level == input) {
        return Some(input);
    }
    STANDARD
        .iter()
        .copied()
        .find(|name| name.eq_ignore_ascii_case(input))
        .or(Some(input))
}

fn model_notice(model: &str, reply: &Value) -> String {
    let mut note = format!("Model set to {model} — applies to the next message.");
    if reply["saved"] == true {
        note.push_str(" Default saved.");
    } else if let Some(error) = reply["saveError"].as_str() {
        note.push_str(&format!(" Could not save the default: {error}"));
    } else {
        note.push_str(" Not saved as the default — use /settings to change it.");
    }
    note
}

fn model_picker(
    data: &Value,
    current: &str,
    provider: Option<&str>,
    save_default: bool,
) -> Result<OptionsPicker, String> {
    // Native displays one row per API and case-folded provider/id, but
    // resolves Enter against the full catalog, including hidden duplicates.
    let models = data["models"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut counts = HashMap::new();
    for (_, _, name) in models.iter().filter_map(model_identity) {
        *counts.entry(name.to_ascii_lowercase()).or_insert(0usize) += 1;
    }
    let mut seen = HashSet::new();
    let mut rows: Vec<_> = models
        .iter()
        .filter_map(|model| {
            let (provider_id, id, name) = model_identity(model)?;
            let key = name.to_ascii_lowercase();
            let ambiguous = counts[&key] > 1;
            if provider.is_some_and(|p| !provider_id.eq_ignore_ascii_case(p))
                || !seen.insert((model["api"].as_str(), key))
            {
                return None;
            }
            let command = if save_default {
                "set_model_defaults"
            } else {
                "set_model"
            };
            Some(OptionRow {
                current: false,
                label: name,
                pick: Pick::Model {
                    ambiguous,
                    display: model["name"].as_str().unwrap_or_default().to_owned(),
                    request: json!({"type":command,"modelId":id,"provider":provider_id}),
                },
            })
        })
        .collect();
    let selected = rows
        .iter()
        .position(|row| row.label.eq_ignore_ascii_case(current))
        .or_else(|| {
            let mut bare = rows.iter().enumerate().filter(|(_, row)| {
                row.label
                    .split_once('/')
                    .is_some_and(|(_, id)| id.eq_ignore_ascii_case(current))
            });
            let (index, _) = bare.next()?;
            bare.next().is_none().then_some(index)
        });
    if let Some(index) = selected {
        rows[index].current = true;
    }
    OptionsPicker::new(
        if save_default {
            "Default model"
        } else {
            "Models"
        },
        rows,
    )
}

fn cycle_model<'a>(
    data: &'a Value,
    scope: &[String],
    active: &'a str,
    backwards: bool,
) -> Option<(&'a str, &'a str)> {
    let catalog = data["models"].as_array()?;
    if catalog.is_empty() {
        return None;
    }
    let mut models = catalog
        .iter()
        .filter_map(model_identity)
        .filter(|(_, _, name)| scope.is_empty() || crate::options_picker::in_scope(scope, name))
        .map(|(provider, id, _)| (provider, id))
        .collect::<Vec<_>>();
    let current = active.split_once('/');
    // Native keeps an off-scope current model at the end, even when
    // every saved scope entry has disappeared from the catalog.
    if let Some(pair) = current.filter(|pair| !scope.is_empty() && !models.contains(pair)) {
        models.push(pair);
    }
    let index = models.iter().position(|pair| Some(*pair) == current);
    models
        .get(cycle_index(models.len(), index, backwards))
        .copied()
}

fn cycle_index(len: usize, current: Option<usize>, backwards: bool) -> usize {
    if backwards {
        current
            .and_then(|index| index.checked_sub(1))
            .unwrap_or_else(|| len.saturating_sub(1))
    } else {
        current.map_or(0, |index| if index + 1 == len { 0 } else { index + 1 })
    }
}

fn apply_theme(screen: &Screen, choice: &ThemeChoice, spec: &str) {
    if let Err(error) = screen.apply_theme(choice, spec) {
        screen.error(&error);
        return;
    }
    let label = match choice {
        ThemeChoice::Preset(_, preset) => format!("{preset:?}"),
        ThemeChoice::File(label, _) => label.clone(),
    };
    screen.save_theme(&label);
}

fn save_tidy_mode(screen: &Screen, enabled: bool) -> Result<(), String> {
    Preferences::update(|p| p.tui_tidy_mode = enabled)?;
    screen.set_tidy_mode(enabled);
    Ok(())
}

fn apply_images(screen: &Screen, visible: bool) {
    screen.set_image_visibility(visible);
    let note = if !visible {
        "Inline images disabled."
    } else if rpi_tui::get_capabilities().protocol == rpi_tui::ImageProtocol::None {
        "Inline images enabled, but this terminal cannot display them: images will stay as text placeholders. \
         rpi renders inline images through the Kitty graphics protocol (kitty, Ghostty, WezTerm, Warp) or iTerm2 inline images."
    } else {
        "Inline images enabled."
    };
    if let Err(error) = Preferences::update(|preferences| preferences.show_images = visible) {
        screen.notice(&format!("Could not save image visibility: {error}"));
    }
    screen.notice(note);
}

fn display_name(name: &Value) -> String {
    name.as_str()
        .unwrap_or_default()
        .chars()
        .filter(|character| !character.is_control())
        .take(120)
        .collect()
}

// The native editor echoes direct resource prompts as typed. Its explicit
// /skills command shows only an activation notice until the journal settles.
enum ResourceEcho {
    Activation,
    Typed(String),
    Displayed,
}

#[derive(Default)]
struct ViewState {
    seq: u64,
    show_header: bool,
    previous_escape: Option<(usize, tokio::time::Instant)>,
    previous_interrupt: Option<tokio::time::Instant>,
    next_session: Option<SessionAction>,
    after_turn: Option<SessionAction>,
    navigated_leaf: Option<String>,
    running: bool,
    retry: Option<Arc<rpi_tui::StatusIndicator>>,
    retried: bool,
    aborting: bool,
    settled_status: ProgramState,
    settled_error: Option<String>,
    mode: SessionMode,
    pending_resume: bool,
    user_shell: Option<String>,
    model: String,
    active_tools: Option<Vec<String>>,
    session_name: String,
    extension_status: String,
    native_version: Option<String>,
    footer_metrics: crate::footer::Metrics,
    cwd: String,
    git_branch: Option<String>,
    footer_visibility: crate::footer::AutoVisibility,
    cache_miss_notices: bool,
    startup: Preferences,
    share_editor: bool,
    markdown_transform: bool,
    side_thread: Value,
    document_active: bool,
    document_refresh: Option<tokio::time::Instant>,
    extension_prompt_open: bool,
    completion_retries: u8,
    last_editor: Option<(String, usize)>,
    auto_submit: Option<(tokio::time::Instant, String)>,
    thinking: Option<String>,
    options: Option<OptionsPicker>,
    timeout_choice: Option<&'static str>,
    login: Option<Login>,
    provider_form: Option<ProviderForm>,
    resources: Option<ResourceBrowser>,
    skill_visibility: SkillVisibility,
    committed: HashSet<String>,
    dialogs: VecDeque<Value>,
    messages: Vec<Value>,
    // Count from the end so prepending older pages never shifts this window.
    unsettled_messages: usize,
    // Live-run bookkeeping for the collapsed post-run summary line. Never
    // persisted: recovered history keeps its original rows.
    run_started: Option<std::time::Instant>,
    run_tools: crate::ui::ToolCounts,
    resource_echo: Option<ResourceEcho>,
    before: Option<String>,
    history_leaf: Option<String>,
    leading_tool_args: HashMap<String, String>,
    // Only exclusive page starts, newest first. A return fetches a fresh
    // bounded page instead of retaining old message bodies and image data.
    history_starts: Vec<String>,
    live_assistant: Option<Value>,
    command_dialog: Option<CommandDialog>,
    catalog: crate::live_commands::Catalog,
    tree: Option<Tree>,
    sessions: Option<SessionMenu>,
    reclaimed: VecDeque<Draft>,
    queue_visible: bool,
    paged_reclaim: bool,
    last_recovered_batch: Option<String>,
    /// Monotonic id so an in-flight suggestion is dropped after a new prompt
    /// or session switch.
    suggest_generation: Arc<AtomicU64>,
    /// Owning session of in-flight suggestions; a result is published only
    /// while this still names the session on screen.
    suggest_session: Arc<Mutex<String>>,
    /// Remote sessions never generate suggestions from the mirrored
    /// conversation.
    remote: bool,
    // Separate from commands so a slow registry never blocks input or /new.
    update_check: JoinSet<Vec<crate::updates::Notice>>,
    /// Native `rpi` executable used for updates and suggestions (from `--rpi`).
    native_bin: std::path::PathBuf,
}

/// Bumping one generation per session scope: dropping it (session end,
/// early return or unwind) discards every suggestion task it spawned.
struct SuggestionScope(Arc<AtomicU64>);

impl Drop for SuggestionScope {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl ViewState {
    fn reset_after_switch(&mut self, switched_to: Option<&SessionAction>) {
        let generation = self.suggest_generation.clone();
        generation.fetch_add(1, Ordering::SeqCst);
        let mut next = Self {
            mode: self.mode,
            suggest_generation: generation,
            suggest_session: self.suggest_session.clone(),
            remote: self.remote,
            native_bin: self.native_bin.clone(),
            ..Default::default()
        };
        // Released drafts belong to the editor. /new keeps the whole draft
        // queue, but its child must never inherit the previous host's batch ID.
        if switched_to.is_none_or(SessionAction::carries_drafts) {
            next.reclaimed = std::mem::take(&mut self.reclaimed);
        }
        if switched_to.is_none() {
            next.last_recovered_batch = self.last_recovered_batch.take();
            next.update_check = std::mem::take(&mut self.update_check);
        }
        *self = next;
    }

    fn invalidate_suggestions(&self) {
        self.suggest_generation.fetch_add(1, Ordering::SeqCst);
    }

    fn schedule_suggestion(&self, screen: &Screen) {
        if self.remote {
            // A remote session never hands its conversation to a local
            // model process.
            return;
        }
        let expected = self
            .suggest_generation
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1);
        let session_tag = self
            .suggest_session
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let messages: Vec<Value> = self.messages.iter().rev().take(20).rev().cloned().collect();
        suggestion::request_suggestion(
            screen.ghost_handle(),
            self.suggest_generation.clone(),
            expected,
            session_tag,
            self.suggest_session.clone(),
            self.remote,
            messages,
            &self.model,
            &self.cwd,
            &self.native_bin,
        );
    }

    async fn configure_extension_ui(&mut self, session: &Session, screen: &Screen) {
        self.last_editor = None;
        self.catalog.dirty = true;
        screen.configure_shortcuts(&Value::Null);
        screen.clear_completion();
        if session.supports("configure_extension_ui") {
            let editor = self.mode.can_switch() && matches!(session, Session::Local { .. });
            if let Ok(reply) = session
                .command(json!({"type":"configure_extension_ui","status":true,"draft":editor,"workspace":editor,"commandChanges":editor}))
                .await
            {
                self.share_editor = editor && reply["draft"] == true;
                self.markdown_transform = self.share_editor && reply["markdown"] == true && session.supports("render_markdown");
                if self.share_editor && session.supports("extension_key") {
                    screen.configure_shortcuts(&reply["shortcuts"]);
                }
            }
        }
    }

    async fn publish_editor(&mut self, session: &Session, screen: &Screen) {
        if self.document_active
            && self
                .document_refresh
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(320))
        {
            self.document_refresh = Some(tokio::time::Instant::now());
            let (width, height) = screen.document_size();
            if let Ok(frame) = session
                .command(json!({"type":"extension_document_frame","width":width,"height":height}))
                .await
            {
                screen.document(&frame);
            }
        }
        if screen.dialog_open() {
            screen.clear_completion();
            return;
        }
        let draft = screen.editor_draft();
        if draft.0.len() > 65_536 || provider_auth::login_args(&draft.0).is_some() {
            screen.clear_completion();
            return;
        }
        self.catalog.observe_draft(&draft.0);
        let changed = self.last_editor.as_ref() != Some(&draft);
        if changed {
            self.completion_retries = 4;
            if session
                .command(json!({"type":"publish_editor_draft","text":draft.0,"cursor":draft.1}))
                .await
                .is_err()
            {
                self.share_editor = false;
                screen.clear_completion();
                return;
            }
            self.last_editor = Some(draft.clone());
        }
        if draft.0.is_empty() || !session.supports("complete_editor") {
            screen.clear_completion();
            return;
        }
        if screen.just_completed(&draft) {
            self.completion_retries = 0;
            return;
        }
        if changed || self.completion_retries > 0 {
            self.completion_retries = self.completion_retries.saturating_sub(1);
            let frame = self
                .completion_frame(session, &draft)
                .await
                .unwrap_or_default();
            if frame["retry"] != true
                || frame["items"]
                    .as_array()
                    .is_some_and(|items| !items.is_empty())
            {
                self.completion_retries = 0;
            }
            screen.show_completion(draft, &frame);
        }
    }

    fn update_draft_status(&self, screen: &Screen) {
        let remaining = self
            .auto_submit
            .as_ref()
            .map(|(deadline, _)| deadline.saturating_duration_since(tokio::time::Instant::now()));
        screen.draft_status(self.aborting, remaining);
    }

    fn editor_auto_submit(&mut self, screen: &Screen) -> Option<Input> {
        let (deadline, draft) = self.auto_submit.as_ref()?;
        if self.running || screen.dialog_open() || screen.editor_draft().0 != *draft {
            self.auto_submit = None;
            self.update_draft_status(screen);
            return None;
        }
        if tokio::time::Instant::now() < *deadline {
            self.update_draft_status(screen);
            return None;
        }
        self.auto_submit = None;
        self.update_draft_status(screen);
        Some(Input::Submit {
            text: screen.take_editor_text(),
            follow_up: false,
        })
    }

    fn request_switch(&mut self, action: SessionAction) -> Result<bool, String> {
        if self.user_shell.is_some() {
            return Err(action.busy_shell().into());
        }
        if self.after_turn.is_some() {
            return Err("A session switch is already pending".into());
        }
        if !self.reclaimed.is_empty() && !action.carries_drafts() {
            return Err(
                "Review recovered drafts with /draft-next before switching sessions.".into(),
            );
        }
        if self.running {
            self.after_turn = Some(action);
            Ok(false)
        } else {
            self.next_session = Some(action);
            Ok(true)
        }
    }

    fn reject_fork(&self, screen: &Screen) -> bool {
        match self.mode {
            SessionMode::Mini => screen.error(MINI_RESTRICTION),
            _ if self.user_shell.is_some() => screen.notice(SessionAction::Fork(None).busy_shell()),
            SessionMode::Ephemeral => {
                screen.error("Could not fork session: current session ephemeral not found on disk")
            }
            _ => return false,
        }
        true
    }

    async fn refresh_header(&mut self, session: &Session, screen: &Screen) {
        if self.show_header {
            screen
                .welcome(
                    session,
                    self.active_tools.as_deref(),
                    &mut self.skill_visibility,
                )
                .await;
        } else if session.is_local_terminal() && session.supports("get_context_inventory") {
            self.skill_visibility.load(session).await;
        }
    }

    async fn refresh_queue(&mut self, session: &Session, screen: &Screen) {
        if let Ok(state) = session.command(json!({"type":"get_state"})).await {
            let queue = &state["queue"];
            self.queue_visible = ["steering", "followUp"]
                .iter()
                .any(|k| queue[*k].as_array().is_some_and(|rows| !rows.is_empty()));
            screen.pending_queue(queue);
        }
    }

    async fn update_model(&mut self, session: &Session) -> Result<(), String> {
        let native = session.command(json!({"type":"get_state"})).await?;
        self.active_tools = native["activeTools"].as_array().map(|tools| {
            tools
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        });
        if self.active_tools.as_ref().is_none_or(Vec::is_empty) {
            if let Ok(data) = session.available_tools().await {
                if let Ok(names) = effective_tools(&data) {
                    self.active_tools = Some(
                        names
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect(),
                    );
                }
            }
        }
        self.model = match (
            native["provider"].as_str(),
            native["model"]
                .as_str()
                .or_else(|| native["modelId"].as_str()),
        ) {
            (Some(provider), Some(model)) => format!("{provider}/{model}"),
            (_, Some(model)) => model.to_owned(),
            _ => "no model".into(),
        };
        let overview = if session.supports("get_branch_overview") {
            session
                .command(json!({"type":"get_branch_overview"}))
                .await
                .unwrap_or_default()
        } else {
            Value::Null
        };
        self.footer_metrics = crate::footer::Metrics::read(&native, &overview);
        if let (Session::Local { service, id, .. }, true) = (session, self.mode.can_switch()) {
            let project = service::session_project(service, id).await?;
            self.cwd = project.path;
            self.git_branch = crate::footer::git_branch(&project.root);
        } else {
            self.cwd = native["cwd"].as_str().unwrap_or_default().to_owned();
            self.git_branch = native["gitBranch"].as_str().map(str::to_owned);
        }
        self.session_name = display_name(&native["sessionName"]);
        self.native_version = native["rpiVersion"].as_str().map(str::to_owned);
        self.thinking = native["thinkingLevel"].as_str().map(str::to_owned);
        self.running |= native["activeOperation"].is_object();
        self.paged_reclaim = native["queue"]["draftRecovery"] == 1;
        Ok(())
    }

    async fn refresh_snapshot(
        &mut self,
        session: &Session,
        screen: &mut Screen,
    ) -> Result<(), String> {
        let shell_settled = if let Some(id) = &self.user_shell {
            session
                .command(json!({"type":"get_state"}))
                .await
                .is_ok_and(|state| {
                    state.get("userShellId").is_some() && state["userShellId"] != id.as_str()
                })
        } else {
            false
        };
        let mut snapshot = match session {
            Session::Local { service, host, id } => self.local_snapshot(service, host, id).await?,
            Session::Remote(_) => {
                session
                    .command(json!({"type":"get_messages","limit":HISTORY_PAGE_SIZE}))
                    .await?
            }
        };
        // Take the snapshot before reading live state. Events arriving during
        // startup will be replayed after its sequence boundary. Build the
        // header before repainting the transcript in regular scrollback mode.
        if self.model.is_empty() {
            self.update_model(session).await?;
            if self.running {
                self.refresh_queue(session, screen).await;
            }
            self.refresh_header(session, screen).await;
            {
                let preferences = &self.startup;
                self.cache_miss_notices = preferences.cache_miss_notices;
                if self.mode.can_switch() && matches!(session, Session::Local { .. }) {
                    let resumed = snapshot["messages"]
                        .as_array()
                        .is_some_and(|rows| !rows.is_empty())
                        || page_cursor(&snapshot).is_some();
                    crate::changelog::startup(
                        session,
                        screen,
                        preferences,
                        self.native_version.as_deref(),
                        resumed,
                    )
                    .await;
                }
            }
        }
        self.install_latest(session, screen, &mut snapshot).await;
        if let (Some(id), Session::Local { host, .. }) = (&self.user_shell, session) {
            // A snapshot advances the replay cursor past pending display events.
            let tail = host.history(None).await;
            let event = tail
                .iter()
                .rev()
                .find(|event| event.seq <= self.seq && event.value["shellId"] == id.as_str());
            match event {
                Some(event) if !shell_settled || event.value["type"] == "user_shell_finished" => {
                    self.on_event(screen, &event.value);
                }
                _ if shell_settled => {
                    self.user_shell = None;
                    screen.clear_user_shell();
                }
                _ => {}
            }
        }
        self.render_status(screen);
        Ok(())
    }

    async fn install_latest(
        &mut self,
        session: &Session,
        screen: &mut Screen,
        snapshot: &mut Value,
    ) {
        self.before = page_cursor(snapshot);
        self.history_leaf = snapshot["leafId"].as_str().map(str::to_owned);
        self.history_starts.clear();
        if let Some(pending) = snapshot["pendingResume"].as_bool() {
            self.pending_resume = pending;
        }
        self.unsettled_messages = 0;
        self.resource_echo = None;
        self.messages = snapshot
            .get_mut("messages")
            .and_then(Value::as_array_mut)
            .map(std::mem::take)
            .unwrap_or_default();
        self.leading_tool_args = session
            .leading_tool_args(
                &self.messages,
                self.before.as_deref(),
                self.history_leaf.as_deref(),
            )
            .await;
        // A wholesale history replacement invalidates any suggestion built
        // from the previous window.
        self.invalidate_suggestions();
        screen.set_ghost_suggestion(None);
        // The native journal append can precede user_shell_finished. A
        // snapshot in that interval must not mount the live card a second
        // time alongside its recorded result. Keep the slot until its event.
        if self.user_shell.is_some()
            && self.messages.iter().any(|message| {
                message["role"] == "bashExecution"
                    && message["entryId"]
                        .as_str()
                        .is_some_and(|id| !self.committed.contains(id))
            })
        {
            screen.clear_user_shell();
        }
        self.committed = self
            .messages
            .iter()
            .filter_map(|m| m["entryId"].as_str().map(str::to_owned))
            .collect();
        self.repaint(screen);
    }

    // Read only the visible transcript. Neither navigating nor retiring an
    // active turn may consume pending host events or replace the run state.
    async fn latest_history(
        &mut self,
        session: &Session,
        screen: &mut Screen,
    ) -> Result<(), String> {
        if self.running {
            if !self.history_starts.is_empty() {
                self.before = self.history_starts.first().cloned();
                self.history_starts.clear();
                self.repaint(screen);
            }
            return Ok(());
        }
        let display = matches!(session, Session::Local { host, .. } if host.supports_command("get_display_history"));
        let kind = if display {
            "get_display_history"
        } else {
            "get_messages"
        };
        let mut page = session
            .command(json!({"type":kind, "limit":HISTORY_PAGE_SIZE}))
            .await?;
        if !page["messages"]
            .as_array()
            .is_some_and(|rows| rows.len() <= HISTORY_PAGE_SIZE)
            || (page["hasMore"] == true && page_cursor(&page).is_none())
        {
            return Err("invalid native transcript page".to_owned());
        }
        self.install_latest(session, screen, &mut page).await;
        Ok(())
    }

    async fn local_snapshot(
        &mut self,
        service: &Service,
        host: &HostSession,
        id: &str,
    ) -> Result<Value, String> {
        let options = service::SnapshotOptions {
            limit: Some(HISTORY_PAGE_SIZE),
            include_history: Some(false),
            ..Default::default()
        };
        let mut attempts = 3;
        let snapshot = loop {
            let reply = service::display_snapshot(service, id.to_owned(), options.clone()).await;
            attempts -= 1;
            if reply.value["code"] != "snapshot_events_evicted" || attempts == 0 {
                break checked(reply.kind, reply.value)?;
            }
        };
        self.seq = snapshot["replayAfter"]
            .as_u64()
            .ok_or("snapshot has no event boundary")?;
        self.running = matches!(
            snapshot["status"].as_str(),
            Some("running" | "awaiting_input")
        );
        self.retry = None;
        if !self.running {
            self.aborting = false;
            self.retried = false;
        }
        self.dialogs = snapshot["pendingDialogs"]
            .as_array()
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        self.live_assistant = None;
        if self.running {
            let tail = host.history(None).await;
            self.live_assistant = tail
                .iter()
                .rev()
                .filter(|event| event.seq <= self.seq)
                .map(|event| &event.value)
                .take_while(|event| {
                    !matches!(
                        event["type"].as_str(),
                        Some("agent_settled" | "message_end")
                    )
                })
                .find(|event| event["message"]["role"] == "assistant")
                .map(|event| event["message"].clone());
        }
        Ok(snapshot)
    }

    fn repaint(&self, screen: &mut Screen) {
        screen.snapshot(&self.messages, &self.leading_tool_args);
        if let Some(assistant) = &self.live_assistant {
            screen.message(assistant, false);
        }
    }

    fn render_status(&self, screen: &Screen) {
        let mut status = crate::footer::model_label(&self.model);
        if self.pending_resume && !self.running && self.user_shell.is_none() {
            status.push_str(" · interrupted · /resume-pending");
        }
        screen.session_footer(
            &self.footer_metrics,
            (&self.cwd, self.git_branch.as_deref()),
            &self.session_name,
            (&status, self.thinking.as_deref()),
            &self.extension_status,
            self.footer_visibility,
        );
        let program_state = if let Some(dialog) = self.dialogs.front() {
            ProgramState::Blocked(if dialog["ui"]["purpose"] == "permission" {
                BlockedKind::Permission
            } else {
                BlockedKind::Question
            })
        } else if self.command_dialog.is_some() {
            ProgramState::Blocked(BlockedKind::Question)
        } else if self.login.is_some()
            || self
                .provider_form
                .as_ref()
                .is_some_and(ProviderForm::masked)
        {
            ProgramState::Blocked(BlockedKind::Auth)
        } else if self.running || self.user_shell.is_some() {
            ProgramState::Working
        } else {
            self.settled_status
        };
        let message = match program_state {
            ProgramState::Working | ProgramState::Done => Some(self.session_name.as_str()),
            ProgramState::Error => self.settled_error.as_deref(),
            ProgramState::Blocked(BlockedKind::Permission | BlockedKind::Question) => self
                .dialogs
                .front()
                .and_then(|dialog| {
                    let ui = &dialog["ui"];
                    let q = &ui["questions"][0];
                    [
                        &q["question"],
                        &ui["question"],
                        &ui["title"],
                        &ui["summary"],
                    ]
                    .into_iter()
                    .find_map(Value::as_str)
                })
                .or_else(|| self.command_dialog.as_ref().map(CommandDialog::title)),
            _ => None,
        };
        // A user shell owns its elapsed-time card. Only an agent turn
        // drives the working editor border and busy window title.
        self.update_draft_status(screen);
        screen.program_status(
            program_state,
            self.running,
            message,
            self.retry.as_ref(),
            self.aborting,
        );
        if let Some(dialog) = self.dialogs.front() {
            screen.ask(
                dialog["requestId"].as_str().unwrap_or_default(),
                &dialog_ui(&dialog["ui"]),
            );
        } else if let Some(dialog) = &self.command_dialog {
            screen.command_dialog(dialog.title(), &dialog.value, dialog.selector.as_ref());
        } else if let Some(login) = &self.login {
            screen.provider_login(login);
        } else if let Some(form) = &self.provider_form {
            screen.provider_form(form);
        } else if let Some(menu) = &self.sessions {
            screen.options(&menu.view);
        } else if let Some(options) = &self.options {
            screen.options(&options.view);
        } else if let Some(resources) = &self.resources {
            screen.options(&resources.view);
        } else if let Some(tree) = &self.tree {
            screen.options(&tree.view);
        } else {
            screen.close_dialog();
        }
        screen.sync_side();
    }

    fn command_result(
        &mut self,
        screen: &mut Screen,
        name: String,
        live_id: Option<String>,
        result: Value,
    ) {
        let kind = result["kind"].as_str();
        if matches!(kind, None | Some("message")) && screen.command_plan(&result["details"]) {
            return;
        }
        if matches!(kind, Some("selector" | "editor" | "input")) {
            let selector = if kind == Some("selector") {
                let Some(list) = crate::options_picker::command(&result) else {
                    screen.error("Extension selector has no items.");
                    return;
                };
                Some(list)
            } else {
                None
            };
            self.command_dialog = Some(CommandDialog {
                live_id,
                selector,
                name,
                value: result,
            });
            self.render_status(screen);
        } else if let Some(other) = kind.filter(|kind| *kind != "message") {
            screen.error(&format!("Unsupported extension UI: {other}"));
        } else if result["markdown"] == true {
            screen.command_markdown(&result);
        } else if let Some(text) = result.as_str().or_else(|| result["text"].as_str()) {
            if !text.is_empty() {
                screen.notice(text);
            }
        } else if !result.is_null() {
            screen.notice(&result.to_string());
        }
    }

    async fn apply_event(
        &mut self,
        session: &Session,
        screen: &mut Screen,
        event: &Value,
    ) -> Result<(), String> {
        if event["type"] == "agent_start" {
            self.invalidate_suggestions();
            screen.set_ghost_suggestion(None);
        }
        if self.queue_visible
            && ((event["type"] == "session_entry_committed" && event["messageRole"] == "user")
                || (event["type"] == "message_end" && event["message"]["role"] == "user"))
        {
            self.refresh_queue(session, screen).await;
        }
        if event["type"] == "extension_panels" && self.share_editor && event["nextOffset"].is_u64()
        {
            let mut frame = event.clone();
            let mut rows = frame["panels"]
                .as_array_mut()
                .map(std::mem::take)
                .unwrap_or_default();
            while let Some(offset) = frame["nextOffset"].as_u64() {
                if offset != rows.len() as u64 {
                    return Err("invalid panel continuation".into());
                }
                let Ok(mut next)=session.command(json!({"type":"read_extension_panels","revision":event["revision"],"offset":offset})).await else { return Ok(()); }; // a newer revision will publish its own first page
                let page = next["panels"]
                    .as_array_mut()
                    .filter(|p| !p.is_empty())
                    .ok_or("empty panel continuation")?;
                rows.append(page);
                frame = next;
            }
            frame["panels"] = Value::Array(rows);
            self.on_event(screen, &frame);
        } else if event["type"] == "session_tree_changed" {
            self.refresh_snapshot(session, screen).await?;
            self.update_model(session).await?;
            // Named Hosts broadcast the same move to every attachment. If
            // that broadcast followed the navigate response, the refreshed
            // tree must still show this client's successful move.
            if self.navigated_leaf.take().is_some_and(|id| {
                self.history_leaf
                    .as_deref()
                    .or_else(|| self.messages.last()?.get("entryId")?.as_str())
                    == Some(id.as_str())
            }) {
                screen.notice("Moved to the selected session entry.");
            }
            self.render_status(screen);
        } else if event["type"] == "session_entry_committed"
            && event["lane"] == "main"
            && matches!(session, Session::Local{host,..} if host.supports_command("get_display_history"))
            && matches!(
                event["entryType"].as_str(),
                Some("compaction" | "branch_summary" | "custom")
            )
        {
            if let Some(id) = event["entryId"]
                .as_str()
                .filter(|id| !self.committed.contains(*id))
            {
                let mut page = session
                    .command(json!({"type":"get_display_history","entryId":id}))
                    .await?;
                if page["message"]["entryId"] == id {
                    self.commit_message(screen, Some(id), page["message"].take());
                }
            }
        } else if event["type"] == "session_entry_committed"
            && event["messageRole"] == "user"
            && event["lane"] == "main"
        {
            if let Some(id) = event["entryId"]
                .as_str()
                .filter(|id| !self.committed.contains(*id))
            {
                if let Ok(mut page) = session
                    .command(json!({"type":"get_message_window","anchorId":id,"limit":1}))
                    .await
                {
                    let message = page
                        .get_mut("messages")
                        .and_then(|messages| messages.get_mut(0))
                        .filter(|message| message["entryId"] == id && message["role"] == "user");
                    if let Some(message) = message {
                        self.commit_message(screen, Some(id), message.take());
                    }
                }
            }
        } else {
            let display_event =
                if self.markdown_transform && event["message"]["role"] == "assistant" {
                    self.transform_event(session, event).await
                } else {
                    None
                };
            // Settlement resets the counters. Append the live summary only after
            // the bounded history refresh, which can replace all visible rows.
            let run = if event["type"] == "agent_settled" && self.history_starts.is_empty() {
                self.run_started
                    .map(|start| (start.elapsed(), std::mem::take(&mut self.run_tools)))
            } else {
                None
            };
            self.on_event(screen, display_event.as_ref().unwrap_or(event));
            if event["type"] == "agent_settled" {
                // A failed attempt may be visible without being journaled. Reconcile
                // retries against the native page even when the last attempt failed.
                // Keep independent errors (e.g. storage failures) on screen.
                let retried = std::mem::take(&mut self.retried);
                let final_diagnostic = self
                    .messages
                    .last()
                    .and_then(crate::ui::assistant_diagnostic);
                let refresh = if event["error"].is_null() {
                    retried || self.before.is_some() || self.messages.len() >= HISTORY_PAGE_SIZE
                } else {
                    retried
                        && final_diagnostic.is_some()
                        && final_diagnostic == event["error"].as_str()
                };
                // Reading the terminal page must not advance the replay cursor.
                if refresh && self.history_starts.is_empty() {
                    if let Err(error) = self.latest_history(session, screen).await {
                        screen.error(&error);
                    }
                } else if !self.history_starts.is_empty() && self.messages.len() > HISTORY_PAGE_SIZE
                {
                    let count = self.messages.len() - HISTORY_PAGE_SIZE;
                    self.messages.drain(..count);
                    self.committed = self
                        .messages
                        .iter()
                        .filter_map(|row| row["entryId"].as_str().map(str::to_owned))
                        .collect();
                }
                if self.update_model(session).await.is_ok() {
                    self.render_status(screen);
                }
                if let Some((elapsed, tools)) = run {
                    screen.run_summary(elapsed, tools);
                }
                if settled_for_suggestion(event) {
                    self.schedule_suggestion(screen);
                }
            }
        }
        Ok(())
    }

    async fn transform_event(&self, session: &Session, event: &Value) -> Option<Value> {
        let blocks = event["message"]["content"].as_array()?;
        let texts: Vec<_> = blocks
            .iter()
            .enumerate()
            .filter_map(|(i, b)| {
                let key = b["type"].as_str()?;
                if matches!(key, "text" | "thinking") {
                    Some((i, b[key].as_str()?))
                } else {
                    None
                }
            })
            .collect();
        if texts.is_empty()
            || texts.len() > 256
            || texts.iter().map(|(_, s)| s.len()).sum::<usize>() > 1024 * 1024
        {
            return None;
        }
        let reply=session.command(json!({"type":"render_markdown","blocks":texts.iter().map(|(_,s)|s).collect::<Vec<_>>()})).await.ok()?;
        let transformed = reply["blocks"].as_array()?;
        if transformed.len() != texts.len() || transformed.iter().all(Value::is_null) {
            return None;
        }
        let mut output = event.clone();
        for ((i, _), rendered) in texts.into_iter().zip(transformed) {
            if rendered.is_string() {
                output["message"]["content"][i]["displayText"] = rendered.clone();
            }
        }
        Some(output)
    }

    fn commit_message(&mut self, screen: &mut Screen, id: Option<&str>, mut message: Value) {
        if id.is_some_and(|id| !self.committed.insert(id.to_owned())) {
            return;
        }
        if message["role"] == "bashExecution" && self.user_shell.is_some() {
            screen.clear_user_shell();
        }
        if message["role"] == "assistant" {
            self.live_assistant = None;
            self.footer_metrics.record_assistant(&message);
        }
        if let Some(id) = id {
            message["entryId"] = json!(id);
        }
        // Native history shows the summary at settlement. A pre-run
        // compaction can otherwise scroll the prompt away mid-reply.
        if self.history_starts.is_empty() && message["role"] != "compactionSummary" {
            match self
                .resource_echo
                .as_mut()
                .filter(|_| message["role"] == "user")
            {
                Some(echo @ (ResourceEcho::Activation | ResourceEcho::Typed(_))) => {
                    if let ResourceEcho::Typed(text) = echo {
                        screen.user_row(text, &message["content"]);
                    }
                    *echo = ResourceEcho::Displayed;
                }
                _ => screen.message(&message, true),
            }
        }
        self.messages.push(message);
        self.unsettled_messages += 1;
    }

    fn on_event(&mut self, screen: &mut Screen, event: &Value) {
        match event["type"].as_str() {
            Some("extension_commands_changed") if self.share_editor => {
                self.catalog.dirty = true;
                if screen.editor_draft().0.starts_with('/') {
                    self.completion_retries = 1;
                }
            }
            Some("extension_panels") if self.share_editor => {
                self.footer_visibility =
                    crate::footer::AutoVisibility::read(&event["footerVisibility"]);
                screen.set_panels(event["panels"].clone());
            }
            Some("side_question_view") if self.share_editor => {
                let view = &event["view"];
                self.side_thread = view.clone();
                screen.set_side_view(view);
            }
            Some("cache_miss") if self.cache_miss_notices => {
                if let Some(tokens) = event["missedTokens"].as_u64() {
                    let cost = event["missedCost"]
                        .as_f64()
                        .filter(|cost| *cost > 0.0)
                        .map(|cost| format!(" (~${cost:.4})"))
                        .unwrap_or_default();
                    screen.cache_miss(tokens, &cost);
                }
            }
            Some("extension_status") => {
                self.document_active = self.share_editor && event["document"] == true;
                if !self.document_active && self.document_refresh.take().is_some() {
                    screen.document(&Value::Null);
                }
                self.footer_visibility =
                    crate::footer::AutoVisibility::read(&event["footerVisibility"]);
                self.extension_status = event["text"].as_str().unwrap_or_default().to_owned();
            }
            Some("extension_editor_edit") if self.share_editor && !screen.entering_login() => {
                let content = event["text"].as_str().zip(event["mode"].as_str());
                if let Some(draft) =
                    content.and_then(|(text, mode)| screen.apply_editor_edit(mode, text))
                {
                    self.auto_submit = event["autoSendMs"]
                        .as_u64()
                        // A draft injected during a turn stays editable after settlement.
                        .filter(|millis| *millis > 0 && !self.running && !screen.dialog_open())
                        .and_then(|millis| {
                            tokio::time::Instant::now().checked_add(Duration::from_millis(millis))
                        })
                        .filter(|_| {
                            !draft.trim().is_empty() && provider_auth::login_args(&draft).is_none()
                        })
                        .map(|deadline| (deadline, draft));
                }
            }
            Some("extension_ui_request") if event["method"] == "notify" => {
                if let Some(message) = event["message"].as_str() {
                    screen.notice(message);
                }
            }
            Some("session_name_changed") => {
                self.session_name = display_name(&event["sessionName"]);
                self.render_status(screen);
            }
            Some("message_start" | "message_update") if event["message"]["role"] == "assistant" => {
                let message = event["message"].clone();
                if self.history_starts.is_empty() {
                    screen.message(&message, false);
                }
                self.live_assistant = Some(message);
            }
            Some("user_shell_progress")
                if event["shellId"].as_str() == self.user_shell.as_deref()
                    && self.user_shell.is_some() =>
            {
                screen.user_shell_progress(event["output"].as_str().unwrap_or_default());
            }
            Some("user_shell_finished")
                if event["shellId"].as_str() == self.user_shell.as_deref()
                    && self.user_shell.is_some() =>
            {
                self.user_shell = None;
                self.settled_status = ProgramState::Idle;
                self.settled_error = None;
                screen.clear_user_shell();
                if let Some(error) = event["error"].as_str() {
                    screen.error(&format!("Could not record bash result: {error}"));
                } else if !self.running && self.history_starts.is_empty() {
                    screen.retire_notices();
                }
                self.commit_message(screen, event["entryId"].as_str(), event["message"].clone());
            }
            Some("message_end") if event["message"].is_object() => {
                self.commit_message(
                    screen,
                    event["messageId"].as_str(),
                    event["message"].clone(),
                );
            }
            Some("tool_execution_start" | "tool_execution_update" | "tool_execution_end") => {
                if event["type"] == "tool_execution_start" {
                    self.run_tools
                        .record(event["toolName"].as_str().unwrap_or(""));
                }
                if self.history_starts.is_empty() {
                    screen.tool_event(event);
                }
            }
            Some("agent_settled") => {
                let start = self.messages.len().saturating_sub(self.unsettled_messages);
                // The RPC settlement may repeat the provider diagnostic from
                // message_end. Keep unrelated failures and errors for turns
                // outside the visible history page.
                let error = event["error"].as_str().filter(|error| {
                    !self.history_starts.is_empty()
                        || !self.messages[start..].iter().rev().any(|message| {
                            message["role"] == "assistant"
                                && crate::ui::assistant_diagnostic(message) == Some(*error)
                        })
                });
                if self.unsettled_messages > 0 && error.is_none() {
                    screen.retire_notices();
                    // Search indices refer to the previous page. Native keeps an
                    // older page mounted but replaces the active one on settlement.
                    if self.history_starts.is_empty() {
                        screen.close_search();
                    }
                }
                let expanded = matches!(self.resource_echo.take(), Some(ResourceEcho::Displayed));
                let on_latest = self.history_starts.is_empty();
                let show_summary = on_latest
                    && self.messages[start..]
                        .iter()
                        .any(|message| message["role"] == "compactionSummary");
                if on_latest {
                    if expanded || show_summary {
                        self.repaint(screen);
                    } else {
                        screen.settle_tools(&self.messages[start..]);
                    }
                }
                self.unsettled_messages = 0;
                self.queue_visible = false;
                screen.pending_queue(&Value::Null);
                if let Some(error) = error {
                    screen.notice(error);
                } else if event["outcome"] == "compacted" && !show_summary {
                    screen.notice("Conversation compacted.");
                }
                self.update_lifecycle(event);
            }
            _ => self.update_lifecycle(event),
        }
        self.render_status(screen);
    }

    fn update_lifecycle(&mut self, event: &Value) {
        match event["type"].as_str() {
            Some("retry_scheduled") if self.running && !self.aborting => {
                self.retried = true;
                self.retry = retry_indicator(event).map(Arc::new);
            }
            Some("agent_start") => {
                self.auto_submit = None;
                self.retry = None;
                self.running = true;
                self.navigated_leaf = None;
                self.run_started = Some(std::time::Instant::now());
                self.run_tools = Default::default();
            }
            Some("model_changed") => {
                if let Some(model) = event["modelId"].as_str() {
                    self.model = event["provider"].as_str().map_or_else(
                        || model.to_owned(),
                        |provider| format!("{provider}/{model}"),
                    );
                }
            }
            Some("thinking_level_changed") => {
                self.thinking = event["thinkingLevel"].as_str().map(str::to_owned);
            }
            Some("ui_dialog_request") if event["requestId"].is_string() => {
                if !self
                    .dialogs
                    .iter()
                    .any(|dialog| dialog["requestId"] == event["requestId"])
                {
                    self.dialogs.push_back(event.clone());
                }
            }
            Some("ui_dialog_closed") => self
                .dialogs
                .retain(|dialog| dialog["requestId"] != event["requestId"]),
            Some("agent_settled") => {
                self.running = false;
                self.retry = None;
                self.aborting = false;
                self.run_started = None;
                self.run_tools = Default::default();
                self.settled_status = settled_status(event);
                self.settled_error = (self.settled_status == ProgramState::Error).then(|| {
                    event["error"]
                        .as_str()
                        .and_then(|e| e.lines().next())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Error")
                        .to_owned()
                });
                if let Some(pending) = event["pendingResume"].as_bool() {
                    self.pending_resume = pending;
                }
                self.dialogs.clear();
            }
            _ => {}
        }
    }

    async fn history_step(
        &mut self,
        session: &Session,
        screen: &mut Screen,
        step: HistoryStep,
    ) -> Result<(), String> {
        let depth = self.history_starts.len();
        let cursor = match step {
            HistoryStep::Older => {
                let Some(before) = &self.before else {
                    return Ok(());
                };
                before
            }
            HistoryStep::Newer if depth == 0 => return Ok(()),
            HistoryStep::Newer if depth > 1 => &self.history_starts[depth - 2],
            HistoryStep::Newer | HistoryStep::Latest => {
                self.latest_history(session, screen).await?;
                screen.position_history(step);
                self.render_status(screen);
                return Ok(());
            }
        };
        let (messages, next) = session
            .history_page(cursor, self.history_leaf.as_deref())
            .await?;
        if next.as_ref() == Some(cursor) {
            return Err("native history cursor did not advance".into());
        }
        // Publish only after a successful read. Failed retries keep both the
        // old page and the path back to the latest snapshot intact.
        if step == HistoryStep::Older {
            self.history_starts.push(cursor.clone());
        } else {
            self.history_starts.pop();
        }
        let args = session
            .leading_tool_args(&messages, next.as_deref(), self.history_leaf.as_deref())
            .await;
        self.before = next;
        screen.snapshot(&messages, &args);
        screen.position_history(step);
        Ok(())
    }

    async fn navigate_tree(
        &mut self,
        session: &Session,
        screen: &mut Screen,
        target: String,
    ) -> Result<(), String> {
        let result = session
            .command(json!({"type":"navigate","targetId":target}))
            .await?;
        if result["outcome"] != "completed" {
            return Err(result["error"]
                .as_str()
                .unwrap_or("Could not move to that entry")
                .into());
        }
        self.tree = None;
        self.navigated_leaf = result["leafId"].as_str().map(str::to_owned);
        self.refresh_snapshot(session, screen).await?;
        self.update_model(session).await?;
        screen.durable_notice(crate::durable::notice::read(session).await.as_deref());
        screen.notice("Moved to the selected session entry.");
        Ok(())
    }

    async fn load_session_rows(&mut self, screen: &Screen) {
        let Some(menu) = self.sessions.as_mut().filter(|menu| menu.has_more()) else {
            return;
        };
        match menu.load_more().await {
            Ok(true) => {
                self.render_status(screen);
                screen.refresh_picker();
            }
            Ok(false) => {}
            Err(error) => {
                self.sessions = None;
                self.render_status(screen);
                screen.notice(&error);
            }
        }
    }

    async fn handle_input(
        &mut self,
        session: &Session,
        screen: &mut Screen,
        input: Input,
        commands: &mut CommandTasks,
    ) -> Result<bool, String> {
        if matches!(&input, Input::Submit { .. }) {
            self.invalidate_suggestions();
            screen.set_ghost_suggestion(None);
        }
        if let Input::Shortcut(shortcut) = input {
            match shortcut {
                Shortcut::CompleteCommand if self.sessions.is_some() => {
                    if let (Some(menu), Session::Local { service, .. }) =
                        (&mut self.sessions, session)
                    {
                        menu.toggle(service).await?;
                        self.render_status(screen);
                        screen.refresh_picker();
                    }
                }
                Shortcut::CompleteCommand => {
                    self.lookup_completion(session, screen).await?;
                    screen.accept_completion();
                }
                Shortcut::ResolveCompletion(_) => unreachable!("resolved during editor polling"),
                Shortcut::ExtensionKey(key) => {
                    let claimed = self.share_editor
                        && session
                            .command(Screen::extension_key_payload(key))
                            .await
                            .is_ok_and(|reply| reply["claimed"] == true);
                    screen.finish_extension_key(key, claimed);
                }
                Shortcut::ExternalEditor => {
                    if self.running || !commands.is_empty() {
                        return Err(
                            "Wait for active operations before opening the external editor".into(),
                        );
                    }
                    screen.edit_prompt_externally().await?;
                }

                Shortcut::BrowsePage { older } => {
                    if let Some(tree) = &mut self.tree {
                        // Resource pages run newest first. Tree entries run oldest first.
                        tree.turn(session, !older).await?;
                    }
                    if let Some(resources) = &mut self.resources {
                        resources.turn(session, older).await?;
                    }
                    self.render_status(screen);
                }
                Shortcut::ChooseModel => {
                    self.open_settings_page(session, screen, SettingsPage::Model)
                        .await?
                }
                Shortcut::ToggleToolOutputs => {
                    let expanded = !screen.tool_outputs_expanded();
                    self.save_display(session, "toolOutputsExpanded", expanded)
                        .await?;
                    screen.set_tool_outputs_expanded(expanded);
                }
                Shortcut::ToggleThinkingVisibility => {
                    let hidden = !screen.thinking_hidden();
                    self.save_display(session, "hideThinking", hidden).await?;
                    screen.set_hide_thinking(hidden);
                }
                Shortcut::Copy => {
                    if !screen.copy_selected_text() {
                        screen.copy_last_reply(&self.messages)?;
                        screen.notice("Copied last reply to the clipboard.");
                    }
                }
                Shortcut::Model { .. } | Shortcut::Thinking => {
                    self.cycle_setting(session, screen, shortcut).await?;
                }
                Shortcut::Exit => return Ok(true),
                #[cfg(unix)]
                Shortcut::Suspend => screen.suspend_job()?,
            }
            return Ok(false);
        }
        if let Input::History(step) = input {
            if step == HistoryStep::Latest && self.history_starts.is_empty() {
                screen.position_history(step);
                return Ok(false);
            }
            self.history_step(session, screen, step).await?;
            return Ok(false);
        }
        if matches!(input, Input::Dequeue) {
            self.dequeue(session, screen).await?;
            return Ok(false);
        }
        if let Some(dialog) = self.dialogs.front() {
            let request = dialog_response(dialog, input, screen.freeform_answer())?;
            session.command(request).await?;
            self.dialogs.pop_front();
            self.render_status(screen);
            return Ok(false);
        }
        if let Some(dialog) = &self.command_dialog {
            let args = dialog.answer(input)?;
            let name = dialog.name.clone();
            let live_id = dialog.live_id.clone();
            self.command_dialog = None;
            spawn_command(commands, session, &name, &args.to_string(), live_id);
            self.render_status(screen);
            return Ok(false);
        }
        if let Some(login) = &mut self.login {
            match (login, input) {
                (Login::Waiting { cancel, .. }, key) => {
                    // The native RPC owns any credential mutation. A queued
                    // Escape must not reach the next prompt or claim a rollback.
                    *cancel |= matches!(key, Input::Escape);
                }
                (login, Input::Escape | Input::Interrupt) => {
                    screen.notice(if matches!(login, Login::Key(_)) {
                        "Provider login cancelled."
                    } else {
                        "OAuth login cancelled."
                    });
                    self.login = None;
                }
                (Login::Key(provider), Input::Submit { text, .. }) => {
                    screen.clear_dialog_input();
                    match provider_auth::save_key(session, provider, text.trim()).await {
                        Ok(()) => {
                            screen.notice(&format!(
                                "Saved credentials for {provider}; reloading providers…"
                            ));
                            self.login = None;
                            reload_resources(commands, session, screen);
                        }
                        Err(error) => screen.error(&error),
                    }
                }
                (Login::Interaction { provider, .. }, Input::Submit { text, .. }) => {
                    screen.clear_dialog_input();
                    let value = text.trim();
                    if value.is_empty() {
                        screen.error("OAuth input cannot be empty.");
                    } else if value.len() > 16 * 1024 {
                        screen.error("OAuth input exceeds 16 KiB.");
                    } else {
                        let provider = provider.clone();
                        screen.notice(&OAuthAction::Exchange.status(&provider));
                        self.start_oauth(session, commands, provider, OAuthAction::Exchange, value);
                    }
                }
                (_, Input::History(_) | Input::Dequeue | Input::Shortcut(_)) => unreachable!(),
            }
            self.render_status(screen);
            return Ok(false);
        }
        if let Some(form) = &mut self.provider_form {
            match input {
                Input::Escape | Input::Interrupt => {
                    screen.notice("Provider add cancelled.");
                    self.provider_form = None;
                }
                Input::Submit { text, .. } => {
                    screen.clear_dialog_input();
                    if text.trim().is_empty() {
                        screen.notice("Provider add cancelled.");
                        self.provider_form = None;
                    } else {
                        match form.submit(&text) {
                            Err(error) => screen.error(&error),
                            Ok(None) => {}
                            Ok(Some(request)) => {
                                let note = format!(
                                    "Added provider \"{}\" ({} · {} model) — restart rpi to use it.",
                                    request["provider"].as_str().unwrap_or_default(),
                                    request["api"].as_str().unwrap_or_default(),
                                    request["modelId"].as_str().unwrap_or_default(),
                                );
                                self.provider_form = None;
                                match session.command(request).await {
                                    Ok(_) => screen.notice(&note),
                                    Err(error) => screen.error(&error),
                                }
                            }
                        }
                    }
                }
                Input::History(_) | Input::Dequeue | Input::Shortcut(_) => unreachable!(),
            }
            self.render_status(screen);
            return Ok(false);
        }
        if let Some(menu) = &self.sessions {
            match input {
                Input::Escape | Input::Interrupt => self.sessions = None,
                Input::Submit { .. } => {
                    if let Some((selected, cwd, path)) = menu.selected() {
                        self.sessions = None;
                        if self.mode == SessionMode::Mini {
                            screen.error(MINI_RESTRICTION);
                        } else if !matches!(session,Session::Local{id,..} if id==&selected) {
                            self.render_status(screen);
                            return self
                                .request_switch(SessionAction::Selected(selected, cwd, path));
                        }
                    }
                }
                _ => {}
            }
            self.render_status(screen);
            return Ok(false);
        }
        if self.options.is_some() {
            self.handle_options(session, screen, input, commands)
                .await?;
            return Ok(false);
        }
        if let Some(resources) = &mut self.resources {
            match input {
                Input::Escape | Input::Interrupt => self.resources = None,
                Input::Submit { .. } => {
                    if let Some(prompt) = resources.selected() {
                        self.resources = None;
                        if let Some(prompt) = prompt {
                            screen.prepare_prompt(&prompt)
                        }
                    } else {
                        resources.turn(session, true).await?;
                    }
                }
                Input::History(_) | Input::Dequeue | Input::Shortcut(_) => unreachable!(),
            }
            self.render_status(screen);
            return Ok(false);
        }
        if let Some(tree) = &mut self.tree {
            match input {
                Input::Escape | Input::Interrupt => self.tree = None,
                Input::Submit { .. } => {
                    if let Some(target) = tree.select() {
                        self.navigate_tree(session, screen, target).await?;
                    }
                }
                Input::History(_) | Input::Dequeue | Input::Shortcut(_) => unreachable!(),
            }
            self.render_status(screen);
            return Ok(false);
        }
        if let Some(thread) = self.side_thread["threadId"]
            .as_str()
            .filter(|_| screen.side_focused())
        {
            let (op, question) = match input {
                Input::Escape => ("hide", String::new()),
                Input::Interrupt => ("cancel", String::new()),
                Input::Submit { text, .. } if !text.trim().is_empty() => ("start", text),
                _ => return Ok(false),
            };
            let result=session.command(json!({"type":"side_question_action","owner":self.side_thread["owner"],"threadId":thread,"op":op,"question":question})).await;
            if op == "hide" && result.is_ok() {
                self.side_thread = Value::Null;
                screen.set_side_view(&Value::Null);
                self.render_status(screen);
            }
            screen.side_result(&question, result);
            return Ok(false);
        }
        if !matches!(input, Input::Escape) {
            self.previous_escape = None;
        }
        let (text, follow_up) = match input {
            Input::Interrupt => {
                let now = tokio::time::Instant::now();
                let previous = self.previous_interrupt.replace(now);
                if previous.is_some_and(|previous| {
                    now.duration_since(previous) <= Duration::from_millis(500)
                }) {
                    return Ok(true);
                }
                screen.prepare_prompt("");
                screen.clear_attachments();
                return Ok(false);
            }
            Input::Escape => {
                if self.document_active {
                    spawn_command(commands, session, "/pet", "quiet", None);
                    if !self.running {
                        return Ok(false);
                    }
                }
                if self.running || self.user_shell.is_some() {
                    self.abort(session, screen).await?;
                    return Ok(false);
                }
                if !screen.has_prompt_draft() && commands.is_empty() {
                    let now = tokio::time::Instant::now();
                    let key = screen.key_sequence();
                    let previous = self.previous_escape.replace((key, now));
                    if previous.is_some_and(|(last_key, previous)| {
                        key == last_key.wrapping_add(1)
                            && now.duration_since(previous) <= Duration::from_millis(500)
                    }) {
                        self.previous_escape = None;
                        match Preferences::load()?.double_escape {
                            DoubleEscape::Tree if session.supports("get_session_tree") => {
                                self.tree = Some(Tree::open(session).await?);
                                self.render_status(screen);
                            }
                            DoubleEscape::Fork if self.mode.can_switch() => {
                                if self.reject_fork(screen) {
                                    return Ok(false);
                                }
                                return self.request_switch(SessionAction::Fork(None));
                            }
                            _ => {}
                        }
                    }
                }
                return Ok(false);
            }
            Input::Submit { text, follow_up } => (text, follow_up),
            Input::History(_) | Input::Dequeue | Input::Shortcut(_) => unreachable!(),
        };
        let trimmed = text.trim();
        // The follow-up binding sends a message even when idle. Never
        // interpret its contents as a local command or a shell invocation.
        if follow_up {
            if provider_auth::login_args(&text).is_some() {
                return Err("Use /login to enter credentials.".into());
            }
            if !trimmed.is_empty() || screen.has_attachments() {
                self.submit_prompt_or_restore(session, screen, &text, true)
                    .await?;
            }
            return Ok(false);
        }
        if let Some(command) = trimmed.strip_prefix('!') {
            let excluded = command.starts_with('!');
            let command = command.strip_prefix('!').unwrap_or(command).trim();
            if !command.is_empty() {
                if let Err(error) = self
                    .start_user_shell(session, screen, command, excluded)
                    .await
                {
                    screen.restore_prompt_text(&text);
                    return Err(error);
                }
                return Ok(false);
            }
        }
        let (word, args) = trimmed
            .split_once(char::is_whitespace)
            .unwrap_or((trimmed, ""));
        let args = args.trim();
        let word = match word {
            "/?" => "/help",
            "/m" => "/model",
            "/think" => "/thinking",
            _ => word,
        };
        match word {
            "" if !screen.has_attachments() => {}
            "/q" | "/quit" | "/exit" => return Ok(true),
            "/abort" => self.abort(session, screen).await?,
            "/durable" if crate::durable::enabled(session).is_some() => {
                let args = text.trim_start()[word.len()..].trim_start().to_owned();
                let session = session.clone();
                commands.spawn(async move {
                    let result = crate::durable::command(&session, &args)
                        .await
                        .map(Value::String);
                    ("durable_view".to_owned(), None, result)
                });
            }
            "/compact" | "/resume-pending" => {
                if self.running || !commands.is_empty() {
                    return Err(
                        "Wait for active operations before starting another operation".into(),
                    );
                }
                let request = if word == "/compact" {
                    json!({"type":"compact","customInstructions":(!args.is_empty()).then_some(args)})
                } else {
                    json!({"type":"resume_pending"})
                };
                self.start_operation(session, screen, request).await?;
            }
            "/queue" => {
                let state = session.command(json!({"type":"get_state"})).await?;
                let queue = &state["queue"];
                if !queue.is_object() {
                    return Err("Queue details are unavailable on this host".into());
                }
                let mut lines = Vec::new();
                for (key, label) in [("steering", "Steering"), ("followUp", "Follow-up")] {
                    for text in queue[key]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        lines.push(format!("{label} · {text}"));
                    }
                }
                if lines.is_empty() {
                    screen.notice("No queued messages");
                }
                for line in lines {
                    screen.notice(&line);
                }
            }
            "/dequeue" => self.dequeue(session, screen).await?,
            "/draft-next" => {
                if screen.has_prompt_draft() {
                    return Err("Finish the current draft before loading a recovered one".into());
                }
                if self.reclaimed.is_empty() && self.paged_reclaim {
                    self.recover_paged(session, screen).await?;
                    if screen.has_prompt_draft() {
                        return Ok(false);
                    }
                }
                if !self.load_reclaimed(screen) {
                    screen.notice("No recovered drafts");
                }
            }
            "/new" | "/clear" | "/session" | "/resume" | "/clone" | "/fork" | "/import" => {
                if !self.mode.can_switch() {
                    return Err("This connection owns one session. Open another terminal to change sessions.".into());
                }
                if !commands.is_empty() {
                    return Err("Wait for active operations before switching sessions".into());
                }
                if matches!(word, "/fork" | "/clone") && self.reject_fork(screen) {
                    return Ok(false);
                }
                if word == "/import" && !args.is_empty() {
                    if self.mode == SessionMode::Mini {
                        screen.error(MINI_RESTRICTION);
                        return Ok(false);
                    }
                    if let Session::Local { service, id, .. } = session {
                        let source = service::session_project(service, id).await?.root.join(args);
                        if !tokio::fs::metadata(&source)
                            .await
                            .is_ok_and(|info| info.is_file())
                        {
                            screen.error(&format!("Import source not found: {args}"));
                            return Ok(false);
                        }
                        if !args.ends_with(".jsonl") {
                            screen.error("Import source must be a .jsonl session file.");
                            return Ok(false);
                        }
                    }
                }
                let arg = (!args.is_empty()).then(|| args.to_owned());
                let action = match word {
                    "/new" | "/clear" => SessionAction::New,
                    "/session" | "/resume" => {
                        let Session::Local { service, id, .. } = session else {
                            return Ok(false);
                        };
                        let project = service::session_project(service, id).await?;
                        let menu = SessionMenu::open(service, project.id, None, false).await?;
                        // Only a known ID opts into the direct-open shortcut.
                        if word == "/resume" && self.mode != SessionMode::Mini
                            && native_id(args) && menu.contains_id(args)
                        {
                            if args == id {
                                return Ok(false);
                            }
                            SessionAction::Resume(args.to_owned())
                        } else {
                            self.sessions = Some(menu);
                            self.render_status(screen);
                            return Ok(false);
                        }
                    }
                    "/clone" => SessionAction::Fork(None),
                    "/import" => SessionAction::Import(arg.ok_or("Usage: /import <path-to-session.jsonl> — copies the file into the session dir and switches to it.")?),
                    _ => SessionAction::Fork(arg.filter(|id| native_id(id))),
                };
                return self.request_switch(action);
            }
            "/name" => {
                if args.is_empty() {
                    return Err(
                        "Usage: /name <display name> — sets the current session's name.".into(),
                    );
                }
                let native = session.supports("set_session_name");
                if native {
                    let reply = session
                        .command(json!({"type":"set_session_name","name":args}))
                        .await?;
                    self.session_name = display_name(&reply["sessionName"]);
                }
                if let Session::Local { service, id, .. } = session {
                    let reply = service::rename_session(
                        service,
                        id.clone(),
                        service::RenameRequest {
                            title: args.to_owned(),
                        },
                    )
                    .await;
                    if let Err(error) = checked(reply.kind, reply.value) {
                        if !native {
                            return Err(error);
                        }
                        screen.notice(&format!("Could not update the session picker: {error}"));
                    }
                }
                screen.notice(&format!("Session renamed to \"{args}\"."));
                self.render_status(screen);
            }
            "/help" | "/commands" => {
                let (commands, _) = self.commands(session, word == "/help", None).await;
                screen.help(&commands);
            }
            "/version" | "/v" => {
                let native = session.command(json!({"type":"get_state"})).await?;
                let version = native["rpiVersion"].as_str().unwrap_or("unavailable");
                screen.version(version);
            }
            "/changelog" => {
                if !matches!(args, "" | "all") {
                    screen.rows_text("Usage: /changelog [all]");
                    return Ok(false);
                }
                let markdown = crate::changelog::load(session, args == "all").await?;
                screen.heading(if args == "all" {
                    "Full Changelog"
                } else {
                    "Recent Changes"
                });
                screen.markdown(&markdown);
            }
            "/hotkeys" => screen.hotkeys(args == "extended"),
            "/tidy" => {
                match args.to_ascii_lowercase().as_str() {
                    "on" => save_tidy_mode(screen, true)?,
                    "off" => save_tidy_mode(screen, false)?,
                    "" => (),
                    _ => return Err("Usage: /tidy on|off".into()),
                }
                let mode = if screen.tidy_mode() { "on" } else { "off" };
                screen.notice(&format!("Tidy mode is {mode}."));
            }
            "/find" => screen.open_search(args),
            "/older" | "/history" => match args {
                "" | "older" => {
                    self.history_step(session, screen, HistoryStep::Older)
                        .await?
                }
                "newer" => {
                    self.history_step(session, screen, HistoryStep::Newer)
                        .await?
                }
                "latest" => {
                    self.history_step(session, screen, HistoryStep::Latest)
                        .await?
                }
                _ => screen.error("Usage: /history [older|newer|latest]"),
            },
            "/copy" => {
                screen.copy_last_reply(&self.messages)?;
                screen.notice("Copied last reply to the clipboard.");
            }
            "/export" => {
                let format = match args.to_ascii_lowercase().as_str() {
                    "" | "md" | "markdown" => "md",
                    "html" => "html",
                    "jsonl" => "jsonl",
                    _ => {
                        screen.error(&format!(
                            "Unknown export format: {args}. Supported: md, html, jsonl"
                        ));
                        return Ok(false);
                    }
                };
                if self.mode == SessionMode::Mini {
                    screen.error(MINI_RESTRICTION);
                    return Ok(false);
                }
                match Export::download(session, format, true)
                    .await
                    .and_then(Export::save)
                {
                    Ok(path) => screen.notice(&format!("Exported session to {}", path.display())),
                    Err(error) => screen.error(&format!("Could not write export: {error}")),
                }
            }
            "/share" => {
                if !matches!(args, "" | "clipboard" | "gist") {
                    return Err("Use /share [clipboard|gist]".into());
                }
                let export = Export::download(session, "md", false).await?;
                if args != "clipboard" {
                    match export.gist().await {
                        Ok(url) => {
                            screen.notice(&format!("Shared session: {url}"));
                            return Ok(false);
                        }
                        Err(error) if args == "gist" => return Err(error),
                        Err(error) => {
                            screen.notice(&format!("{error}. Falling back to the clipboard."))
                        }
                    }
                }
                screen.copy_text(&export.markdown()?)?;
                screen.notice("Session transcript copied to the clipboard");
            }
            "/usage" => screen.markdown(&usage_text(session).await?),
            "/context" if args.starts_with("browse ") => {
                let group = Group::parse(args["browse ".len()..].trim())
                    .ok_or("Use /context browse files|skills|templates")?;
                self.browse_resources(session, screen, group).await?;
            }
            "/context" if session.supports("get_context_inventory") => {
                self.resources =
                    Some(ResourceBrowser::overview(session, &self.skill_visibility).await?);
                self.render_status(screen);
            }
            "/context" => {
                let group = if args.is_empty() {
                    Group::Files
                } else {
                    Group::parse(args).ok_or("Use /context [files|skills|templates]")?
                };
                self.browse_resources(session, screen, group).await?;
            }
            "/skills" if args.is_empty() => {
                screen.note_lines(&ResourceBrowser::skills(session, &self.skill_visibility).await?);
            }
            "/prompts" if args.is_empty() => {
                self.browse_resources(session, screen, Group::Templates)
                    .await?
            }
            "/skills" => {
                let name = args
                    .split_whitespace()
                    .next()
                    .ok_or("Choose a skill name")?;
                self.submit_resource(
                    session,
                    screen,
                    Group::Skills,
                    name,
                    &format!(
                        "/skills {}",
                        args.split_whitespace().collect::<Vec<_>>().join(" ")
                    ),
                )
                .await?;
            }
            word if (word.starts_with("/skill:") || word.starts_with("/template:"))
                && !(session.is_local_terminal() && session.supports("get_context_inventory")) =>
            {
                let (prefix, name) = word.split_once(':').expect("resource command prefix");
                let group = if prefix == "/skill" {
                    Group::Skills
                } else {
                    Group::Templates
                };
                self.submit_resource(session, screen, group, name, trimmed)
                    .await?;
            }
            "/login" | "/logout" => {
                if !self.mode.can_switch() || !matches!(session, Session::Local { .. }) {
                    return Err("Provider credentials are managed by the session owner".into());
                }
                if self.running || !commands.is_empty() {
                    return Err(
                        "Wait for active operations before changing provider credentials".into(),
                    );
                }
                let logout = word == "/logout";
                let data = session.command(json!({"type":"get_auth_status"})).await?;
                let mut rows: Vec<_> = data["providers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|item| !logout || item["saved"] == true)
                    .filter_map(|item| {
                        let provider = item["provider"].as_str()?.to_owned();
                        let oauth = item["oauthAvailable"] == true;
                        let pick = if logout {
                            Pick::Logout {
                                provider: provider.clone(),
                                oauth: item["oauth"] == true,
                            }
                        } else if item["source"] == "anonymous" && !oauth {
                            return None;
                        } else {
                            Pick::Login {
                                provider: provider.clone(),
                                oauth,
                                description: provider_menu::login_description(item),
                            }
                        };
                        Some(OptionRow {
                            label: provider,
                            current: false,
                            pick,
                        })
                    })
                    .collect();
                if !logout && !args.is_empty() {
                    match provider_auth::inline_key(args, &rows) {
                        Ok((provider, key)) => {
                            match provider_auth::save_key(session, &provider, key).await {
                                Ok(()) => {
                                    screen.notice(&format!(
                                        "Saved credentials for {provider}; reloading providers…"
                                    ));
                                    reload_resources(commands, session, screen);
                                }
                                Err(error) => screen.error(&error),
                            }
                        }
                        Err(error) => screen.error(&error),
                    }
                } else if logout && args.is_empty() && rows.is_empty() {
                    screen.notice("No saved provider credentials found.");
                } else if logout
                    && !args.is_empty()
                    && !rows.iter().any(|row| row.label.eq_ignore_ascii_case(args))
                {
                    screen.notice(&format!("No saved credentials found for {args}."));
                } else if args.is_empty() {
                    self.options = Some(OptionsPicker::new(
                        if logout {
                            "Saved providers"
                        } else {
                            "Sign in to provider"
                        },
                        rows,
                    )?);
                } else {
                    let pick = rows
                        .drain(..)
                        .find(|row| row.label.eq_ignore_ascii_case(args))
                        .ok_or("Choose a provider from the credential selector")?
                        .pick;
                    self.select_provider_auth(session, screen, commands, pick)
                        .await?;
                }
                self.render_status(screen);
            }
            "/trust" => {
                let Session::Local { service, id, .. } = session else {
                    return Err("Project trust is set by the local workspace owner".into());
                };
                if !self.mode.can_switch() {
                    return Err("Project trust is set by the named Host owner".into());
                }
                let value = match args.to_ascii_lowercase().as_str() {
                    "" | "yes" | "y" | "true" => Some(true),
                    "no" | "n" | "false" => Some(false),
                    "clear" | "reset" | "none" => None,
                    _ => return Err("Usage: /trust [yes|no|clear]".into()),
                };
                service::set_project_trust(
                    service,
                    value,
                    Some(&service::session_project(service, id).await?.id),
                )
                .await
                .map_err(|(_, error)| {
                    error["error"]
                        .as_str()
                        .unwrap_or("Could not save project trust")
                        .to_owned()
                })?;
                screen.notice(match value {
                    Some(true) => "Current project marked trusted.",
                    Some(false) => "Current project marked untrusted.",
                    None => "Current project marked trust decision cleared.",
                });
            }
            "/tree" => {
                if self.running {
                    return Err("Wait for the current run before opening the session tree".into());
                }
                self.tree = Some(Tree::open(session).await?);
                self.render_status(screen);
            }
            "/reload" => {
                if self.running || !commands.is_empty() {
                    return Err("Wait for active operations before reloading resources".into());
                }
                // Native /reload acknowledges dispatch here. Both explicit
                // and provider-triggered reloads then announce the RPC start.
                screen.notice("Reloading extensions + resources…");
                reload_resources(commands, session, screen);
            }
            "/settings" => {
                self.timeout_choice = None;
                self.open_settings(session, screen, 0).await?;
                self.render_status(screen);
            }
            "/scoped-models" => {
                self.open_settings_page(session, screen, SettingsPage::Scope)
                    .await?
            }
            "/theme" if args.is_empty() => {
                self.open_settings_page(session, screen, SettingsPage::Theme)
                    .await?;
            }
            "/theme" => match appearance::command_theme(args, screen.theme_choices()) {
                Ok(choice) => apply_theme(screen, &choice, &choice.setting()),
                Err(error) => screen.error(&error),
            },
            "/images" => match args.to_ascii_lowercase().as_str() {
                "set on" | "set yes" => apply_images(screen, true),
                "set off" | "set no" => apply_images(screen, false),
                _ => {
                    self.open_settings_page(session, screen, SettingsPage::Images)
                        .await?
                }
            },
            "/detach-images" => screen.clear_attachments(),
            "/provider" if matches!(args, "add" | "new") => {
                self.open_provider_form(session, screen, commands)?;
            }
            "/provider" if args.starts_with("remove ") => {
                self.remove_provider(session, screen, commands, args["remove ".len()..].trim())
                    .await?;
            }
            "/provider" if args.is_empty() => {
                let rows =
                    provider_menu::provider_rows(session, self.can_edit_providers(session)).await?;
                self.options = Some(OptionsPicker::new("Providers", rows)?);
                self.render_status(screen);
            }
            "/provider" => {
                self.switch_provider(session, screen, args).await?;
            }
            "/model" if args.is_empty() => {
                self.open_settings_page(session, screen, SettingsPage::Model)
                    .await?;
            }
            "/models" => {
                let data = session
                    .command(json!({"type":"get_available_models"}))
                    .await?;
                let models = data["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|model| {
                        Some(format!(
                            "{}/{}",
                            model["provider"].as_str()?,
                            model["id"].as_str()?
                        ))
                    })
                    .collect::<Vec<_>>();
                screen.notice(&models.join(" · "));
            }
            "/model" => {
                let data = session
                    .command(json!({"type":"get_available_models"}))
                    .await?;
                if let Some((provider, id)) = exact_model(&data, args) {
                    crate::session::check_model_route(&data, provider, id)?;
                    session
                        .command(json!({"type":"set_model","modelId":id,"provider":provider}))
                        .await?;
                    self.update_model(session).await?;
                    screen.notice(&model_notice(&self.model, &Value::Null));
                } else {
                    self.options =
                        Some(model_picker(&data, &self.model, None, false)?.with_filter(args));
                }
                self.render_status(screen);
            }
            "/thinking" if args.is_empty() => {
                self.open_settings_page(session, screen, SettingsPage::Thinking)
                    .await?;
            }
            "/thinking" => {
                // Plain lowercase input needs no lookup. If a legacy host
                // cannot list its levels, preserve the original spelling.
                let advertised = if args.bytes().any(|b| b.is_ascii_uppercase()) {
                    session
                        .command(json!({"type":"get_available_thinking_levels"}))
                        .await
                        .unwrap_or_default()
                } else {
                    Value::Null
                };
                let Some(level) = thinking_label(args, &advertised) else {
                    screen.error("invalid thinking level label");
                    return Ok(false);
                };
                match session
                    .command(json!({"type":"set_thinking_level","level":level}))
                    .await
                {
                    Ok(reply) => {
                        self.thinking = reply["thinkingLevel"].as_str().map(str::to_owned);
                        let level = self.thinking.as_deref().unwrap_or(level);
                        screen.notice(&format!("Thinking set to {level}."));
                        self.render_status(screen);
                    }
                    Err(error) => screen.error(&error),
                }
            }
            "/tools" => {
                if session.supports("get_available_tools") {
                    let data = session.available_tools().await?;
                    let title = if args == "filter" {
                        "Filter tools"
                    } else {
                        "Tools"
                    };
                    self.options = Some(OptionsPicker::new(title, Self::tool_rows(&data)?)?);
                    self.render_status(screen);
                } else {
                    let state = session.command(json!({"type":"get_state"})).await?;
                    let tools = state["activeTools"]
                        .as_array()
                        .ok_or("This host does not report active tools")?;
                    screen.notice(
                        &tools
                            .iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" · "),
                    );
                }
            }
            word if word.starts_with('/') => {
                if !commands.is_empty() {
                    return Err("An extension command is already running".into());
                }
                let name = word.trim_start_matches('/');
                match self.slash_target(session, name).await? {
                    SlashTarget::Template => {
                        self.submit_prompt_or_restore(
                            session,
                            screen,
                            &format!("/template:{name} {args}"),
                            false,
                        )
                        .await?
                    }
                    SlashTarget::Prompt => {
                        self.submit_prompt_or_restore(session, screen, &text, false)
                            .await?
                    }
                    SlashTarget::Command(id) => spawn_command(commands, session, word, args, id),
                }
            }
            _ => {
                self.submit_prompt_or_restore(session, screen, &text, false)
                    .await?;
            }
        }
        Ok(false)
    }
    async fn browse_resources(
        &mut self,
        session: &Session,
        screen: &Screen,
        group: Group,
    ) -> Result<(), String> {
        match ResourceBrowser::open(session, group).await {
            Ok(browser) => {
                self.resources = Some(browser);
                self.render_status(screen);
            }
            Err(error) if matches!(group, Group::Files) => {
                let data = session
                    .command(json!({"type":"get_context_files"}))
                    .await
                    .map_err(|_| error)?;
                let files = data["files"]
                    .as_array()
                    .ok_or("Context files are unavailable on this host")?;
                if files.is_empty() {
                    screen.notice("No context files loaded");
                }
                for path in files.iter().filter_map(|file| file["path"].as_str()) {
                    screen.notice(path);
                }
            }
            Err(error) => return Err(error),
        }
        Ok(())
    }

    async fn submit_resource(
        &mut self,
        session: &Session,
        screen: &Screen,
        group: Group,
        name: &str,
        prompt: &str,
    ) -> Result<(), String> {
        if name.is_empty() {
            return Err("A loaded resource name is required".into());
        }
        if session.supports("get_context_inventory") {
            if !ResourceBrowser::contains(session, group, name).await? {
                if matches!(group, Group::Skills) {
                    screen.error(&format!(
                        "Unknown skill \"{name}\". Use /skills to list available skills."
                    ));
                    return Ok(());
                }
                return Err(format!("No loaded resource named {name}"));
            }
        } else if !prompt.starts_with("/skill:") {
            return Err("This RPC host cannot invoke loaded resources".into());
        }
        if prompt.starts_with("/skills ") {
            if self.running {
                screen.error("A run is already in progress. Press Esc to abort it first.");
                return Ok(());
            }
            screen.skill_activation(name);
        }
        self.submit_prompt_or_restore(session, screen, prompt, false)
            .await
    }

    async fn slash_target(&mut self, session: &Session, name: &str) -> Result<SlashTarget, String> {
        if name.is_empty()
            || (!session.supports("get_context_inventory") && !session.is_local_terminal())
        {
            return Ok(SlashTarget::Command(None));
        }
        // Only treat an unregistered slash line as chat when the owned native
        // host has explicitly identified both commands and loaded templates.
        // An absent catalog or RPC error must never turn a command into chat.
        let mut known_catalog = false;
        let selected = self.catalog.take_selection(name);
        if session.supports("get_commands") {
            let data = session
                .command(json!({"type":"get_commands","includeBuiltins":true,"checkCommand":name}))
                .await?;
            if let Some(id) = self.catalog.resolve(&data, name, selected)? {
                return Ok(SlashTarget::Command(Some(id)));
            }
            known_catalog = data["commands"].is_array() && data["builtins"].is_array();
            for group in ["commands", "builtins"] {
                if data[group]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|command| command["name"].as_str())
                    .any(|command| command.trim_start_matches('/') == name)
                {
                    return Ok(SlashTarget::Command(None));
                }
            }
        }
        if !session.supports("get_context_inventory") {
            return Ok(SlashTarget::Command(None));
        }
        match ResourceBrowser::contains(session, Group::Templates, name).await {
            Err(error) if error.contains("unknown command type") => Ok(SlashTarget::Command(None)),
            Err(error) => Err(error),
            // Native completion offers /NAME, but the harness expands only
            // /template:NAME. Preserve the exact line for the owned host,
            // including an unregistered /skill:NAME or /template:NAME.
            Ok(_) if known_catalog && session.is_local_terminal() => Ok(SlashTarget::Prompt),
            Ok(true) => Ok(SlashTarget::Template),
            Ok(false) => Ok(SlashTarget::Command(None)),
        }
    }

    async fn open_model_picker(
        &mut self,
        session: &Session,
        provider: Option<&str>,
        save_default: bool,
    ) -> Result<(), String> {
        let data = session
            .command(json!({"type":"get_available_models"}))
            .await?;
        self.options = Some(model_picker(&data, &self.model, provider, save_default)?);
        Ok(())
    }

    fn tool_rows(data: &Value) -> Result<Vec<OptionRow>, String> {
        let active = effective_tools(data)?;
        Ok(crate::session::selectable_tools(data)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|name| OptionRow {
                label: format!(
                    "{} {name}",
                    if active.iter().any(|tool| tool == name) {
                        "[x]"
                    } else {
                        "[ ]"
                    }
                ),
                current: false,
                pick: Pick::ToggleTool(
                    name.to_owned(),
                    data["toolRevision"].as_str().map(str::to_owned),
                ),
            })
            .collect())
    }

    async fn open_settings(
        &mut self,
        session: &Session,
        screen: &Screen,
        index: usize,
    ) -> Result<(), String> {
        let local = self.mode.can_switch() && matches!(session, Session::Local { .. });
        let mut defaults = None;
        if local && session.supports("set_model_defaults") {
            let (model, thinking) = appearance::model_defaults()?;
            let current = self
                .model
                .split_once('/')
                .map_or(self.model.as_str(), |(_, id)| id);
            defaults = Some((
                model.unwrap_or_else(|| current.to_owned()),
                thinking.unwrap_or_else(|| "(default)".into()),
            ));
        }
        let timeout = if local
            && session.supports("set_http_idle_timeout")
            && session.supports("get_http_idle_timeout")
        {
            // On opening the menu, the native host shows saved durations
            // in seconds. Within the same menu it keeps the selected label.
            if let Some(choice) = self.timeout_choice {
                Some(choice.to_owned())
            } else {
                session
                    .command(json!({"type":"get_http_idle_timeout"}))
                    .await
                    .ok()
                    .map(|data| match data["millis"].as_u64() {
                        None => "5m".into(),
                        Some(0) => "disabled".into(),
                        Some(ms) => format!("{}s", ms / 1000),
                    })
            }
        } else {
            None
        };
        self.options = Some(crate::options_picker::settings_menu(
            &Preferences::load()?,
            screen.thinking_hidden(),
            screen.images_visible(),
            defaults,
            timeout,
            index,
        ));
        Ok(())
    }

    async fn open_settings_page(
        &mut self,
        session: &Session,
        screen: &Screen,
        page: SettingsPage,
    ) -> Result<(), String> {
        let rows = match page {
            SettingsPage::Model | SettingsPage::DefaultModel => {
                self.open_model_picker(session, None, matches!(page, SettingsPage::DefaultModel))
                    .await?;
                self.render_status(screen);
                return Ok(());
            }
            SettingsPage::Thinking | SettingsPage::DefaultThinking => {
                let save_default = matches!(page, SettingsPage::DefaultThinking);
                let data = session
                    .command(json!({"type":"get_available_thinking_levels"}))
                    .await?;
                let rows = data["levels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|level| OptionRow {
                        current: self.thinking.as_deref() == Some(level),
                        label: level.to_owned(),
                        pick: Pick::Set(if save_default {
                            json!({"type":"set_model_defaults","thinkingLevel":level})
                        } else {
                            json!({"type":"set_thinking_level","level":level})
                        }),
                    })
                    .collect();
                (
                    if save_default {
                        "Default thinking"
                    } else {
                        "Thinking levels"
                    },
                    rows,
                )
            }
            SettingsPage::Scope => {
                let scope = Preferences::load()?.scoped_models;
                let data = session
                    .command(json!({"type":"get_available_models"}))
                    .await?;
                let rows = data["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|model| {
                        let (_, _, name) = model_identity(model)?;
                        let display = model["name"].as_str().unwrap_or_default();
                        Some(OptionRow {
                            label: display.into(),
                            current: false,
                            pick: Pick::ToggleScopedModel {
                                enabled: crate::options_picker::in_scope(&scope, &name),
                                name,
                            },
                        })
                    })
                    .collect();
                let mut picker = OptionsPicker::new("Cycle scope", rows)?;
                picker.scope = Some(scope);
                self.options = Some(picker);
                self.render_status(screen);
                return Ok(());
            }
            SettingsPage::Theme => {
                let current = screen.active_theme_spec();
                (
                    "Themes",
                    screen
                        .theme_choices()
                        .iter()
                        .cloned()
                        .map(|choice| OptionRow {
                            current: current.eq_ignore_ascii_case(choice.label()),
                            label: choice.label().to_owned(),
                            pick: Pick::Theme(choice),
                        })
                        .collect(),
                )
            }
            SettingsPage::Images => {
                let rows = [(true, "Inline images"), (false, "Placeholders")]
                    .into_iter()
                    .map(|(visible, label)| OptionRow {
                        current: screen.images_visible() == visible,
                        label: label.to_owned(),
                        pick: Pick::InlineImages(visible),
                    })
                    .collect();
                ("Images", rows)
            }
        };
        self.options = Some(OptionsPicker::new(rows.0, rows.1)?);
        self.render_status(screen);
        Ok(())
    }

    async fn commands(
        &mut self,
        session: &Session,
        help: bool,
        check: Option<&str>,
    ) -> (Vec<(String, Option<String>)>, HashSet<&'static str>) {
        const COMMANDS: &[&str] = &[
            "/changelog",
            "/clear",
            "/clone",
            "/compact",
            "/context",
            "/copy",
            "/exit",
            "/export",
            "/fork",
            "/help",
            "/history",
            "/hotkeys",
            "/images",
            "/import",
            "/login",
            "/logout",
            "/model",
            "/name",
            "/new",
            "/provider",
            "/quit",
            "/reload",
            "/resume",
            "/scoped-models",
            "/session",
            "/settings",
            "/share",
            "/skills",
            "/theme",
            "/thinking",
            "/tools",
            "/tree",
            "/trust",
            "/usage",
            "/version",
        ];
        // Native registration order breaks ties in fuzzy matches. Keep the
        // local catalog as a fallback for older hosts and frontend-only commands.
        let mut candidates = Vec::new();
        let mut seen = HashSet::new();
        let mut request = json!({"type":"get_commands","includeBuiltins":true});
        if let Some(name) = check {
            request["checkCommand"] = json!(name);
        }
        if let Ok(reply) = session.command(request).await {
            self.catalog.update(&reply);
            if let Some(name) = check {
                if self.catalog.withdrawn(name)
                    || reply["wasLiveCommand"] == true && !self.catalog.contains(name)
                {
                    return (Vec::new(), HashSet::new());
                }
            }
            for group in ["builtins", "commands"] {
                for row in reply[group].as_array().into_iter().flatten() {
                    if let Some(name) = row["name"].as_str() {
                        let name = format!("/{}", name.trim_start_matches('/'));
                        if seen.insert(name.clone()) {
                            candidates.push((name, row["description"].as_str().map(str::to_owned)));
                        }
                    }
                }
            }
        }
        if help && seen.contains("/help") {
            // RPC exposes aliases as separate completion candidates and
            // leaves hidden shortcuts out. The help page groups all aliases.
            let mut rows = Vec::new();
            for (name, description) in candidates {
                let label = match name.as_str() {
                    "/new" | "/quit" | "/resume" | "/?" | "/m" | "/q" | "/v" | "/think" => continue,
                    "/help" => "/help, /?",
                    "/clear" => "/clear, /new",
                    "/exit" => "/exit, /quit, /q",
                    "/version" => "/version, /v",
                    "/model" => "/model, /m",
                    "/thinking" => "/thinking, /think",
                    "/session" => "/session, /resume",
                    "/skills" => {
                        rows.push((
                            "/skill:<name>".into(),
                            Some("Invoke a skill with optional instructions".into()),
                        ));
                        "/skills"
                    }
                    _ => &name,
                };
                rows.push((label.to_owned(), description));
            }
            return (rows, HashSet::new());
        }
        for &name in COMMANDS {
            if seen.insert(name.to_owned()) {
                candidates.push((name.to_owned(), Some(String::new())));
            }
        }
        // A newer host can promote a frontend fallback to a built-in.
        // Only demote commands actually supplied by this client.
        let mut local = HashSet::new();
        for &(name, description) in FRONTEND_COMMANDS {
            if !seen.contains(name) {
                local.insert(name);
                candidates.push((name.to_owned(), Some(description.to_owned())));
            }
        }
        (candidates, local)
    }

    async fn command_matches(
        &mut self,
        session: &Session,
        prefix: &str,
    ) -> Vec<(String, Option<String>)> {
        let query = prefix.strip_prefix('/').unwrap_or(prefix);
        let (mut candidates, local) = self.commands(session, false, Some(query)).await;
        if candidates.is_empty() {
            return Vec::new();
        }
        if session.supports("get_context_inventory") {
            // Keep the unqualified inventory query compatible with older hosts.
            let groups: &[(&str, &str, &str)] = if let Some(name) = query.strip_prefix("skill:") {
                &[("skills", "/skill:", name)]
            } else if let Some(name) = query.strip_prefix("template:") {
                &[("templates", "/template:", name)]
            } else {
                &[("templates", "/", query), ("skills", "/skill:", query)]
            };
            for (group, command_prefix, filter) in groups {
                if let Ok(reply) = session
                    .command(json!({"type":"get_context_inventory","group":group,"query":filter,"limit":40,"forCompletion":true}))
                    .await
                {
                    for row in reply["items"].as_array().into_iter().flatten() {
                        if let Some(name) = row["name"].as_str() {
                            let description = row["description"]
                                .as_str()
                                .filter(|text| !text.trim().is_empty())
                                .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "));
                            candidates.push((format!("{command_prefix}{name}"), description));
                        }
                    }
                }
            }
        }
        let mut matches = ranked_commands(query, candidates);
        // Keep the native popup order while retaining exact matches for
        // frontend-specific commands such as /models and /queue.
        matches.sort_by_key(|(name, _)| {
            !name.trim_start_matches('/').eq_ignore_ascii_case(query)
                && local.contains(name.as_str())
        });
        matches
    }

    async fn command_completion(
        &mut self,
        session: &Session,
        draft: &str,
        cursor: usize,
    ) -> Option<Value> {
        let prefix = draft.get(..cursor)?;
        if !prefix.starts_with('/') || prefix.contains(char::is_whitespace) {
            return None;
        }
        let end = draft.find(char::is_whitespace).unwrap_or(draft.len());
        let matches = self.command_matches(session, prefix).await;
        self.catalog.observe_draft(draft);
        if self.catalog.withdrawn(draft[1..end].trim()) {
            return Some(Value::Null);
        }
        let items = matches
            .into_iter()
            .take(40)
            .map(|(name, description)| {
                json!({"text":name,"description":description,"space":false,
                "liveCommandId":self.catalog.binding_id(&name)})
            })
            .collect::<Vec<_>>();
        Some(json!({"start":0,"end":end,"items":items,"commandName":true}))
    }

    async fn completion_frame(
        &mut self,
        session: &Session,
        draft: &(String, usize),
    ) -> Result<Value, String> {
        self.catalog.observe_draft(&draft.0);
        if let Some((name, _)) = draft
            .0
            .strip_prefix('/')
            .and_then(|s| s.split_once(char::is_whitespace))
        {
            // A paste can skip the slash-name popup. Load the catalog only
            // when necessary, and never include argument text in this query.
            if name.contains('-') && self.catalog.dirty && session.supports("get_commands") {
                let data = session.command(json!({"type":"get_commands"})).await?;
                self.catalog.update(&data);
                self.catalog.observe_draft(&draft.0);
            }
            if let Some(frame) = self.catalog.arguments(&draft.0, draft.1) {
                return Ok(frame);
            }
        }
        let mut frame = Value::Null;
        if self.share_editor && session.supports("complete_editor") {
            frame = session
                .command(json!({"type":"complete_editor","text":draft.0,"cursor":draft.1}))
                .await?;
            // The RPC host filters path results against the token suffix.
            // Native shows all prefix matches, but only explicit navigation
            // can override a mismatched suffix. Keep both host decisions.
            if frame["path"] == true
                && frame["end"]
                    .as_u64()
                    .is_some_and(|end| end > draft.1 as u64)
            {
                if let Some(prefix) = draft.0.get(..draft.1) {
                    let candidates = session
                        .command(json!({"type":"complete_editor","text":prefix,"cursor":draft.1}))
                        .await?;
                    crate::ui::merge_path_candidates(&mut frame, candidates);
                }
            }
        }
        if frame["items"].is_null() {
            if let Some(commands) = self.command_completion(session, &draft.0, draft.1).await {
                return Ok(commands);
            }
        }
        Ok(frame)
    }

    async fn lookup_completion(
        &mut self,
        session: &Session,
        screen: &Screen,
    ) -> Result<(), String> {
        let draft = screen.editor_draft();
        if draft.0.len() > 65_536 || provider_auth::login_args(&draft.0).is_some() {
            screen.clear_completion();
            return Ok(());
        }
        let frame = self.completion_frame(session, &draft).await?;
        screen.prepare_completion(draft, &frame);
        Ok(())
    }

    async fn save_display(
        &self,
        session: &Session,
        preference: &str,
        enabled: bool,
    ) -> Result<(), String> {
        if self.mode.can_switch()
            && matches!(session, Session::Local { host, .. } if host.supports_command("set_session_display"))
        {
            session
                .command(
                    json!({"type":"set_session_display","preference":preference,"enabled":enabled}),
                )
                .await?;
        }
        Ok(())
    }

    async fn cycle_setting(
        &mut self,
        session: &Session,
        screen: &Screen,
        shortcut: Shortcut,
    ) -> Result<(), String> {
        if self.running {
            return Err("Wait for the current run before cycling model settings".into());
        }
        let request = match shortcut {
            Shortcut::Model { backwards } => {
                let scope = Preferences::load()?.scoped_models;
                let data = session
                    .command(json!({"type":"get_available_models"}))
                    .await?;
                let (provider, id) = cycle_model(&data, &scope, &self.model, backwards)
                    .ok_or("No scoped models are available for this session")?;
                crate::session::check_model_route(&data, provider, id)?;
                json!({"type":"set_model","provider":provider,"modelId":id})
            }
            Shortcut::Thinking => {
                let data = session
                    .command(json!({"type":"get_available_thinking_levels"}))
                    .await?;
                let levels = data["levels"]
                    .as_array()
                    .ok_or("Thinking levels are unavailable")?;
                let current = levels
                    .iter()
                    .position(|level| level.as_str() == self.thinking.as_deref());
                let level = levels
                    .get(cycle_index(levels.len(), current, false))
                    .ok_or("No thinking levels are available")?;
                json!({"type":"set_thinking_level","level":level})
            }
            _ => unreachable!("handled by the input dispatcher"),
        };
        session.command(request).await?;
        self.update_model(session).await?;
        self.render_status(screen);
        if matches!(shortcut, Shortcut::Model { .. }) {
            screen.notice(&model_notice(&self.model, &Value::Null));
        }
        Ok(())
    }

    fn can_edit_providers(&self, session: &Session) -> bool {
        self.mode.can_switch() && matches!(session, Session::Local { .. })
    }

    fn check_provider_configuration(
        &self,
        session: &Session,
        commands: &CommandTasks,
        kind: &str,
    ) -> Result<(), String> {
        if !self.can_edit_providers(session) || !session.supports(kind) {
            return Err("Provider configuration is managed by the session owner".into());
        }
        if self.running || !commands.is_empty() {
            return Err("Wait for active operations before changing providers".into());
        }
        Ok(())
    }

    async fn switch_provider(
        &mut self,
        session: &Session,
        screen: &Screen,
        provider: &str,
    ) -> Result<(), String> {
        if !self.can_edit_providers(session) || !session.supports("set_model_defaults") {
            self.open_model_picker(session, Some(provider), false)
                .await?;
        } else {
            self.options = None;
            match provider_menu::switch(session, provider, &self.model).await {
                Ok(note) => {
                    self.update_model(session).await?;
                    screen.notice(&note);
                }
                Err(error) => screen.error(&error),
            }
        }
        self.render_status(screen);
        Ok(())
    }

    async fn remove_provider(
        &mut self,
        session: &Session,
        screen: &Screen,
        commands: &mut CommandTasks,
        provider: &str,
    ) -> Result<(), String> {
        self.check_provider_configuration(session, commands, "delete_provider_config")?;
        self.options = None;
        let result = session
            .command(json!({"type":"delete_provider_config","provider":provider}))
            .await;
        match result {
            Ok(_) => {
                screen.notice(&format!("Removed models.json configuration for provider \"{provider}\" — restart rpi to apply. Installed provider packages remain available; use rpi package unlink to remove a package."));
                if session.supports("set_model_defaults") {
                    if let Err(error) = Preferences::clear_provider_default(provider) {
                        screen.error(&format!("Could not clear the default provider: {error}"));
                    }
                }
            }
            Err(error) if error.contains("has no models.json configuration") => {
                screen.error(&format!("Provider \"{provider}\" has no models.json configuration to remove. To remove an installed package, use rpi package unlink <name>."));
            }
            Err(error) => screen.error(&error),
        }
        Ok(())
    }

    fn open_provider_form(
        &mut self,
        session: &Session,
        screen: &Screen,
        commands: &CommandTasks,
    ) -> Result<(), String> {
        self.check_provider_configuration(session, commands, "set_provider_config")?;
        self.options = None;
        self.provider_form = Some(ProviderForm::default());
        self.render_status(screen);
        Ok(())
    }

    async fn select_provider_auth(
        &mut self,
        session: &Session,
        screen: &Screen,
        commands: &mut CommandTasks,
        pick: Pick,
    ) -> Result<(), String> {
        self.options = None;
        match pick {
            Pick::Login {
                provider,
                oauth: false,
                ..
            } => self.login = Some(Login::Key(provider)),
            Pick::Login {
                provider,
                oauth: true,
                ..
            } => {
                self.start_oauth(session, commands, provider, OAuthAction::Begin, "");
            }
            Pick::Logout {
                provider,
                oauth: true,
            } => {
                self.start_oauth(session, commands, provider, OAuthAction::Revoke, "");
            }
            Pick::Logout {
                provider,
                oauth: false,
            } => {
                match session
                    .command(json!({"type":"logout_provider","provider":provider}))
                    .await
                {
                    Ok(reply) if reply["removed"] == true => {
                        screen.notice(&format!(
                            "Removed saved credentials for {provider}; reloading providers…"
                        ));
                        reload_resources(commands, session, screen);
                    }
                    Ok(_) => screen.notice(&format!("No saved credentials found for {provider}.")),
                    Err(error) => {
                        screen.error(&format!("Could not remove {provider} credentials: {error}"))
                    }
                }
            }
            _ => unreachable!("provider picker item"),
        }
        Ok(())
    }

    fn start_oauth(
        &mut self,
        session: &Session,
        commands: &mut CommandTasks,
        provider: String,
        action: OAuthAction,
        value: &str,
    ) {
        let request = match action {
            OAuthAction::Begin => {
                json!({"type":"oauth","provider":provider,"action":"begin","input":{}})
            }
            OAuthAction::Exchange => {
                json!({"type":"oauth","provider":provider,"action":"exchange","input":{"value":value}})
            }
            OAuthAction::Revoke => json!({"type":"logout_provider","provider":provider}),
        };
        self.login = Some(Login::Waiting {
            provider,
            action,
            cancel: false,
        });
        spawn_request(commands, session, "oauth", request);
    }

    fn oauth_result(
        &mut self,
        session: &Session,
        screen: &Screen,
        commands: &mut CommandTasks,
        result: Result<Value, String>,
    ) {
        let Some(Login::Waiting {
            provider,
            action,
            cancel,
        }) = self.login.take()
        else {
            return;
        };
        match result {
            Ok(reply) if action == OAuthAction::Revoke => {
                if reply["removed"] == true {
                    screen.notice(&format!(
                        "OAuth credentials revoked for {provider}; reloading providers…"
                    ));
                    reload_resources(commands, session, screen);
                } else {
                    screen.notice(&format!("No saved credentials found for {provider}."));
                }
            }
            Ok(reply) if reply["status"] == "authenticated" => {
                screen.notice(&format!(
                    "OAuth credentials saved for {provider}; reloading providers…"
                ));
                reload_resources(commands, session, screen);
            }
            _ if cancel => screen.notice("OAuth flow cancelled."),
            Ok(reply) if reply["status"] == "interaction" => {
                self.login = Some(Login::interaction(provider, &reply["display"]));
            }
            Err(_) if action == OAuthAction::Revoke => {
                screen.error(&format!(
                    "OAuth revoke for {provider} did not succeed; local credentials were kept."
                ));
            }
            Err(error) if error.contains("OAuth provider rejected the request") => screen.error(
                &format!("OAuth login for {provider} did not return credentials."),
            ),
            Ok(_) => screen.error(&format!(
                "OAuth login for {provider} did not return credentials."
            )),
            Err(error) => {
                let name = if action == OAuthAction::Begin {
                    "begin"
                } else {
                    "exchange"
                };
                screen.error(&format!("OAuth {name} failed for {provider}: {error}"));
            }
        }
        self.render_status(screen);
    }

    async fn handle_options(
        &mut self,
        session: &Session,
        screen: &Screen,
        input: Input,
        commands: &mut CommandTasks,
    ) -> Result<(), String> {
        let setting_index = self.options.as_ref().and_then(|p| p.view.settings_index());
        let pick = match input {
            Input::Escape | Input::Interrupt => {
                if let Some(scope) = self
                    .options
                    .as_ref()
                    .and_then(|picker| picker.scope.as_ref())
                {
                    Preferences::update(|p| p.scoped_models = scope.clone())?;
                    if scope.is_empty() {
                        screen.notice("Ctrl+P cycles all models (scope cleared).");
                    } else {
                        screen.notice(&format!("Ctrl+P cycle scope: {}", scope.join(", ")));
                    }
                }
                self.options = None;
                None
            }
            Input::Submit { .. } => self.options.as_ref().and_then(OptionsPicker::selected),
            Input::History(_) | Input::Dequeue | Input::Shortcut(_) => unreachable!(),
        };
        let cycle = setting_index.filter(|_| !matches!(pick, None | Some(Pick::Settings(_))));
        match pick {
            Some(Pick::AddProvider) => self.open_provider_form(session, screen, commands)?,
            Some(Pick::RemoveProvider) => {
                self.check_provider_configuration(session, commands, "delete_provider_config")?;
                let rows: Vec<_> = appearance::configured_providers()?
                    .into_iter()
                    .map(
                        |appearance::ConfiguredProvider { id, count, .. }| OptionRow {
                            label: id.clone(),
                            current: false,
                            pick: Pick::DeleteProvider { id, count },
                        },
                    )
                    .collect();
                if rows.is_empty() {
                    self.options = None;
                    screen.notice("No removable providers. Only providers defined in ~/.rpi/agent/models.json can be removed.");
                } else {
                    self.options = Some(OptionsPicker::new("Remove provider", rows)?);
                }
            }
            Some(Pick::DeleteProvider { id, .. }) => {
                self.remove_provider(session, screen, commands, &id).await?
            }
            Some(Pick::Provider { id: provider, .. }) => {
                self.switch_provider(session, screen, &provider).await?
            }
            Some(Pick::HttpTimeout { label, millis }) => {
                session
                    .command(json!({"type":"set_http_idle_timeout","millis":millis}))
                    .await?;
                self.timeout_choice = Some(label);
            }
            Some(Pick::Model {
                request,
                display,
                ambiguous: true,
            }) => {
                self.options = None;
                let title = crate::options_picker::model_title(&request, &display);
                if request["type"] == "set_model_defaults" {
                    screen.notice(&format!("Model {title} not found."));
                } else {
                    screen.notice(&format!("Model {title} not found in catalog."));
                }
            }
            Some(
                Pick::Set(request)
                | Pick::Model {
                    request,
                    ambiguous: false,
                    ..
                },
            ) => {
                let model = request["modelId"].is_string();
                let reply = session.command(request).await?;
                self.options = None;
                self.update_model(session).await?;
                if reply["requiresRestart"] == true {
                    screen.notice("Preference saved for the next native session");
                } else if model {
                    screen.notice(&model_notice(&self.model, &reply));
                } else if let Some(name) = &self.thinking {
                    if reply["saved"] == true {
                        screen.notice(&format!("Default thinking set to {name} (saved)."));
                    } else if let Some(error) = reply["saveError"].as_str() {
                        screen.notice(&format!(
                            "Thinking set to {name}. Could not save default: {error}"
                        ));
                    } else {
                        screen.notice(&format!("Thinking set to {name}."));
                    }
                }
            }
            Some(pick @ (Pick::Login { .. } | Pick::Logout { .. })) => {
                self.select_provider_auth(session, screen, commands, pick)
                    .await?;
            }
            Some(Pick::Settings(page)) => self.open_settings_page(session, screen, page).await?,
            Some(Pick::ToggleScopedModel { name, enabled }) => {
                if let Some(picker) = &mut self.options {
                    picker.toggle_scope(&name)?;
                    let change = if enabled { "removed" } else { "added" };
                    screen.notice(&format!("{name} {change} — Esc to save"));
                }
            }
            Some(Pick::HideThinking(hide)) => {
                Preferences::update(|preferences| preferences.hide_thinking = hide)?;
                screen.set_hide_thinking(hide);
                screen.notice(if hide {
                    "Thinking blocks hidden."
                } else {
                    "Thinking blocks shown."
                });
                self.options = None;
            }
            Some(Pick::CopyOnSelect(copy)) => {
                Preferences::update(|preferences| preferences.copy_on_select = copy)?;
                screen.set_copy_on_select(copy);
                screen.notice(if copy {
                    "Copy on select enabled."
                } else {
                    "Copy on select disabled."
                });
                self.options = None;
            }
            Some(Pick::DoubleEscape(choice)) => {
                Preferences::update(|preferences| preferences.double_escape = choice)?;
                self.options = None;
            }
            Some(Pick::TerminalProgress(progress)) => {
                Preferences::update(|preferences| preferences.terminal_progress = progress)?;
                self.options = None;
            }
            Some(Pick::QuietStartup(quiet)) => {
                Preferences::update(|preferences| preferences.quiet_startup = quiet)?;
                self.options = None;
            }
            Some(Pick::CollapseChangelog(collapse)) => {
                Preferences::update(|preferences| preferences.collapse_changelog = collapse)?;
                self.options = None;
            }
            Some(Pick::TidyMode(enabled)) => {
                save_tidy_mode(screen, enabled)?;
                self.options = None;
            }
            Some(Pick::CacheMissNotices(show)) => {
                Preferences::update(|preferences| preferences.cache_miss_notices = show)?;
                self.cache_miss_notices = show;
                screen.notice(if show {
                    "Cache miss notices enabled."
                } else {
                    "Cache miss notices disabled."
                });
                self.options = None;
            }
            Some(Pick::AutocompleteItems(count)) => {
                Preferences::update(|preferences| preferences.autocomplete_items = count)?;
                self.options = None;
            }
            Some(Pick::EditorPadding(padding)) => {
                Preferences::update(|preferences| preferences.editor_padding = padding)?;
                self.options = None;
            }
            Some(Pick::Theme(choice)) => {
                apply_theme(screen, &choice, choice.label());
                self.options = None;
            }
            Some(Pick::InlineImages(visible)) => {
                apply_images(screen, visible);
                self.options = None;
            }
            Some(Pick::ToggleTool(name, revision)) => {
                let data = session.available_tools().await?;
                if revision.as_deref() != data["toolRevision"].as_str() {
                    if let Some(picker) = &mut self.options {
                        picker.update_tools(Self::tool_rows(&data)?)?;
                    }
                    return Err(
                        "Tools changed. Review the refreshed list before selecting again.".into(),
                    );
                }
                if data["toolsEditable"] == false {
                    return Err("This session has fixed tool permissions.".into());
                }
                let mut tools = effective_tools(&data)?.clone();
                if let Some(index) = tools.iter().position(|tool| tool == &name) {
                    if tools.len() == 1 {
                        return Err(
                            "Keep at least one tool enabled. An empty selection restores defaults."
                                .into(),
                        );
                    }
                    tools.remove(index);
                } else {
                    tools.push(json!(name));
                }
                let result = session
                    .command(crate::session::tool_selection_request(&data, &tools))
                    .await;
                let confirmed = session.available_tools().await;
                if let (Some(picker), Ok(updated)) = (&mut self.options, &confirmed) {
                    picker.update_tools(Self::tool_rows(updated)?)?;
                }
                result?;
                confirmed?;
            }
            None => {}
        }
        if let Some(i) = cycle {
            self.open_settings(session, screen, i).await?;
        }
        self.render_status(screen);
        Ok(())
    }

    async fn start_user_shell(
        &mut self,
        session: &Session,
        screen: &mut Screen,
        command: &str,
        excluded: bool,
    ) -> Result<(), String> {
        if self.user_shell.is_some() {
            screen.error("A bash command is already running. Press Esc to cancel it first.");
            return Ok(());
        }
        if !matches!(session, Session::Local { host, .. } if host.supports_command("run_user_shell"))
        {
            return Err(
                "User shell commands require an owned local session with shell support".into(),
            );
        }
        let receipt = session
            .command(
                json!({"type":"run_user_shell","command":command,"excludeFromContext":excluded}),
            )
            .await?;
        let id = receipt["shellId"]
            .as_str()
            .ok_or("Native RPC omitted the shell execution ID")?;
        self.user_shell = Some(id.to_owned());
        screen.start_user_shell(command, excluded);
        self.render_status(screen);
        Ok(())
    }

    async fn start_operation(
        &mut self,
        session: &Session,
        screen: &Screen,
        request: Value,
    ) -> Result<(), String> {
        let reply = session.command(request).await?;
        if reply["resumed"] == false {
            self.pending_resume = false;
            self.render_status(screen);
            screen.notice("No interrupted run to resume");
        } else if reply["accepted"] == true {
            self.running = true;
            self.render_status(screen);
        }
        Ok(())
    }

    async fn abort(&mut self, session: &Session, screen: &Screen) -> Result<(), String> {
        if let Some(id) = self.user_shell.as_ref().filter(|_| !self.running) {
            session
                .command(json!({"type":"abort_user_shell","shellId":id}))
                .await?;
            return Ok(());
        }
        if self.aborting {
            return Ok(());
        }
        self.aborting = self.running;
        self.retry = None;
        self.render_status(screen);
        let result = self.abort_and_recover(session, screen).await;
        if result.is_err() {
            self.aborting = false;
            self.render_status(screen);
        }
        result
    }

    async fn abort_and_recover(
        &mut self,
        session: &Session,
        screen: &Screen,
    ) -> Result<(), String> {
        if self.paged_reclaim {
            self.recover_paged(session, screen).await?;
            session.abort(true).await?;
            return self.recover_paged(session, screen).await;
        }
        let receipt = session.abort(false).await?;
        let restored = ["steer", "followUp"]
            .into_iter()
            .flat_map(|key| receipt[key].as_array().into_iter().flatten())
            .map(Draft::from_reclaimed)
            .collect::<Result<Vec<_>, _>>()?;
        self.store_reclaimed(screen, restored);
        Ok(())
    }

    async fn dequeue(&mut self, session: &Session, screen: &Screen) -> Result<(), String> {
        if !self.paged_reclaim {
            return Err("This RPC host cannot return dequeued drafts with attachments".into());
        }
        self.recover_paged(session, screen).await?;
        let reply = session
            .command(json!({"type":"clear_queue","reclaimDrafts":true}))
            .await?;
        self.queue_visible = false;
        screen.pending_queue(&Value::Null);
        if reply["cleared"] == 0 {
            screen.notice("No queued messages to restore");
        }
        self.recover_paged(session, screen).await
    }

    async fn recover_paged(&mut self, session: &Session, screen: &Screen) -> Result<(), String> {
        let manifest = session
            .command(json!({"type":"get_reclaimed_draft"}))
            .await?;
        if manifest.is_null() {
            return Ok(());
        }
        let id = manifest["batchId"]
            .as_str()
            .ok_or("Missing recalled draft batch ID")?;
        if self.last_recovered_batch.as_deref() != Some(id) {
            let count = manifest["count"]
                .as_u64()
                .and_then(|count| usize::try_from(count).ok())
                .ok_or("Invalid recalled draft count")?;
            let mut drafts = Vec::new();
            for index in 0..count {
                drafts.push(Draft::from_reclaimed(
                    &session.read_reclaimed_draft(id, index).await?,
                )?);
            }
            self.last_recovered_batch = Some(id.to_owned());
            self.store_reclaimed(screen, drafts);
        }
        session
            .command(json!({"type":"release_reclaimed_drafts","batchId":id}))
            .await?;
        Ok(())
    }

    fn store_reclaimed(&mut self, screen: &Screen, restored: Vec<Draft>) {
        if restored.is_empty() {
            return;
        }
        // A switch requested while streaming predates the newly recovered
        // editor content. Cancel it even for a single draft loaded immediately.
        let cancelled = self.after_turn.take_if(|action| !action.carries_drafts());
        screen.notice(&format!("Recovered {} queued draft(s)", restored.len()));
        self.reclaimed.extend(restored);
        if !screen.has_prompt_draft() {
            self.load_reclaimed(screen);
        } else {
            screen.notice("Recovered drafts are available via /draft-next");
        }
        if cancelled.is_some() {
            screen.notice("Session switch cancelled. Review recovered drafts before switching.");
        }
    }

    fn load_reclaimed(&mut self, screen: &Screen) -> bool {
        let Some(draft) = self.reclaimed.pop_front() else {
            return false;
        };
        screen.load_draft(draft);
        if !self.reclaimed.is_empty() {
            screen.notice(&format!(
                "{} more recovered draft(s) · /draft-next",
                self.reclaimed.len()
            ));
        }
        true
    }

    async fn submit_prompt_or_restore(
        &mut self,
        session: &Session,
        screen: &Screen,
        text: &str,
        follow_up: bool,
    ) -> Result<(), String> {
        // Trim only the wire prompt. A rejected submission must restore
        // the full draft, including indentation and trailing spaces.
        if let Err(error) = self
            .submit_prompt(session, screen, text.trim(), follow_up)
            .await
        {
            screen.restore_prompt_text(text);
            return Err(error);
        }
        Ok(())
    }

    async fn submit_prompt(
        &mut self,
        session: &Session,
        screen: &Screen,
        text: &str,
        follow_up: bool,
    ) -> Result<(), String> {
        let delivery = self
            .running
            .then_some(if follow_up { "followUp" } else { "steer" });
        let result = session
            .submit_prompt(screen.prompt(text)?, delivery)
            .await?;
        let activation = text.starts_with("/skills ");
        if !activation {
            screen.remember_prompt(text);
        }
        if result["disposition"] != "queued" && session.is_local_terminal() {
            self.resource_echo = if activation {
                Some(ResourceEcho::Activation)
            } else if text.starts_with("/skill:") || text.starts_with("/template:") {
                Some(ResourceEcho::Typed(text.to_owned()))
            } else {
                None
            };
        }
        screen.clear_attachments();
        self.load_reclaimed(screen);
        if result["disposition"] == "queued" {
            self.refresh_queue(session, screen).await;
            if !self.queue_visible {
                screen.notice(if follow_up {
                    "Queued follow-up message"
                } else {
                    "Queued steering message"
                });
            }
        } else {
            self.running = true;
            self.render_status(screen);
        }
        Ok(())
    }
}

fn ranked_commands(
    query: &str,
    candidates: Vec<(String, Option<String>)>,
) -> Vec<(String, Option<String>)> {
    // Keep the first registration on a collision and preserve dispatch order
    // on ties. Use the same matcher as the built-in terminal.
    let mut seen = HashSet::new();
    let mut ranked: Vec<_> = candidates
        .into_iter()
        .filter_map(|item| {
            let rank = rpi_tui::autocomplete::slash_command_rank(query, item.0.strip_prefix('/')?)?;
            seen.insert(item.0.clone()).then_some((rank, item))
        })
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, item)| item).collect()
}

fn reload_resources(commands: &mut CommandTasks, session: &Session, screen: &Screen) {
    if session.supports("reload_resources") {
        screen.notice("Reloading extensions + resources…");
        spawn_request(
            commands,
            session,
            "/reload",
            json!({"type":"reload_resources"}),
        );
    } else {
        screen.notice("Reopen the session to refresh the provider catalog");
    }
}

async fn usage_text(session: &Session) -> Result<String, String> {
    let state = session.command(json!({"type":"get_state"})).await?;
    let overview = session
        .command(json!({"type":"get_branch_overview"}))
        .await
        .unwrap_or_default();
    if !overview["input"].is_i64() && !state["stats"]["totalTokens"].is_i64() {
        return Err("Session usage is unavailable on this host".into());
    }
    Ok(usage_markdown(&state, &overview))
}

fn usage_markdown(state: &Value, overview: &Value) -> String {
    let metrics = crate::footer::Metrics::read(state, overview);
    let usage = metrics.usage;
    let cached = usage.cache_read;
    let uncached = usage.input.saturating_add(usage.cache_write);
    let total_input = cached.saturating_add(uncached);
    let tokens = total_input.saturating_add(usage.output);
    let count = overview["messageCount"]
        .as_u64()
        .or_else(|| state["stats"]["messageCount"].as_u64())
        .unwrap_or_default();
    let ratio = if total_input == 0 {
        "n/a (no input yet)".into()
    } else {
        let pct = cached as f64 * 100.0 / total_input as f64;
        match metrics.hit_rate {
            Some(latest) if (pct - latest).abs() >= 0.05 => {
                format!("{pct:.1}% (latest: {latest:.1}%)")
            }
            _ => format!("{pct:.1}%"),
        }
    };
    let mut lines = vec![
        "## Usage".into(),
        String::new(),
        format!("- messages: {count}"),
        format!("- total tokens: {tokens}"),
        format!("- cached tokens: {cached}"),
        format!("- uncached tokens: {uncached}"),
        format!("- cost: ${:.4}", usage.cost),
        format!("- cache hit ratio: {ratio}"),
        String::new(),
        format!("- input / output: {} / {}", usage.input, usage.output),
    ];
    let active = &state["activeOperation"];
    let name = |value: &Value, fallback: &str| {
        crate::options_picker::clean(value.as_str().unwrap_or(fallback)).replace('`', "")
    };
    if state.get("leafId").is_some() {
        lines.push(String::new());
        lines.push(format!("- lane: `{}`", name(&active["lane"], "main")));
        lines.push(format!("- leaf: `{}`", name(&state["leafId"], "(empty)")));
    }
    if active.is_object() {
        lines.push(format!(
            "- active operation: {} (`{}`)",
            name(&active["kind"], "unknown"),
            name(&active["runId"], "unknown")
        ));
    }
    lines.join("\n")
}

fn effective_tools(data: &Value) -> Result<&Vec<Value>, String> {
    data["effectiveActiveTools"]
        .as_array()
        .or_else(|| data["activeTools"].as_array())
        .ok_or_else(|| "This host does not report active tools".to_owned())
}

fn retry_indicator(event: &Value) -> Option<rpi_tui::StatusIndicator> {
    let attempt = u32::try_from(event["attempt"].as_u64()?).ok()?;
    let limit = u32::try_from(event["maxRetries"].as_u64()?).ok()?;
    let delay = Duration::from_millis(event["delayMs"].as_u64()?);
    std::time::Instant::now().checked_add(delay)?;
    Some(rpi_tui::StatusIndicator::retry(attempt, limit, delay))
}

fn settled_status(event: &Value) -> ProgramState {
    match event["outcome"].as_str() {
        Some("aborted" | "suspended") => ProgramState::Idle,
        _ if event["aborted"] == true => ProgramState::Idle,
        Some("failed") => ProgramState::Error,
        _ if event["error"].is_string() => ProgramState::Error,
        Some("completed") => ProgramState::Done,
        _ => ProgramState::Idle,
    }
}

/// Suggestions are requested only after a run settled successfully: a
/// cancelled, compacted, failed or suspended turn gives no useful next
/// prompt, and compaction rewrote the context the suggestion would quote.
fn settled_for_suggestion(event: &Value) -> bool {
    event["outcome"] == "completed" && event["error"].is_null() && event["aborted"] != true
}

fn page_cursor(data: &Value) -> Option<String> {
    (data["hasMore"] == true)
        .then(|| data["firstId"].as_str().map(str::to_owned))
        .flatten()
}

fn spawn_command(
    commands: &mut CommandTasks,
    session: &Session,
    name: &str,
    args: &str,
    id: Option<String>,
) {
    let request = crate::live_commands::execute(name, args, id.as_deref());
    spawn_request(commands, session, name, request);
}

fn spawn_request(commands: &mut CommandTasks, session: &Session, name: &str, request: Value) {
    let session = session.clone();
    let name = name.to_owned();
    let id = request["liveCommandId"].as_str().map(str::to_owned);
    commands.spawn(async move { (name, id, session.command(request).await) });
}

struct CommandDialog {
    live_id: Option<String>,
    name: String,
    value: Value,
    selector: Option<Arc<crate::options_picker::PickerView>>,
}

impl CommandDialog {
    fn title(&self) -> &str {
        self.value["title"]
            .as_str()
            .filter(|title| !title.is_empty())
            .unwrap_or(match self.value["kind"].as_str() {
                Some("selector") => "Select",
                Some("editor") => "Editor",
                _ => "Input",
            })
    }
    fn answer(&self, input: Input) -> Result<Value, String> {
        let Input::Submit { text, .. } = input else {
            return Ok(json!({"action":"cancel"}));
        };
        match self.value["kind"].as_str() {
            Some("selector") => {
                let choice = self
                    .selector
                    .as_ref()
                    .and_then(|view| view.index())
                    .and_then(|index| self.value["items"].get(index))
                    .and_then(|item| item.as_str().or_else(|| item["value"].as_str()))
                    .ok_or("Choose a listed option")?;
                Ok(json!({"action":"select","value":choice}))
            }
            Some("editor") => Ok(json!({"action":"edit","text":text})),
            _ => Ok(json!({"action":"input","value":text,"text":text})),
        }
    }
}

fn required_id(value: &Value) -> Result<String, String> {
    value["sessionId"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "native RPC session has no ID".into())
}

fn checked(kind: ReplyKind, value: Value) -> Result<Value, String> {
    match kind {
        ReplyKind::Success | ReplyKind::Created => Ok(value),
        _ => Err(value["error"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("native RPC request failed ({kind:?})"))),
    }
}

fn index(text: &str) -> Option<usize> {
    text.parse::<usize>().ok()?.checked_sub(1)
}

fn dialog_ui(raw: &Value) -> Value {
    let mut ui = raw.clone();
    if let Some(question) = raw["questions"]
        .as_array()
        .and_then(|questions| questions.first())
    {
        for key in [
            "question",
            "summary",
            "title",
            "header",
            "context",
            "options",
            "suggest",
            "allowMultiple",
            "allowFreeform",
            "allowComment",
        ] {
            if let Some(value) = question.get(key).filter(|value| !value.is_null()) {
                ui[key] = value.clone();
            }
        }
    }
    if ui["kind"] == "confirm" {
        ui["allowMultiple"] = json!(false);
        ui["allowFreeform"] = json!(false);
    }
    ui
}

fn dialog_response(dialog: &Value, input: Input, freeform: bool) -> Result<Value, String> {
    let id = dialog["requestId"]
        .as_str()
        .ok_or("dialog has no request ID")?;
    let ui = &dialog_ui(&dialog["ui"]);
    let Input::Submit { text, .. } = input else {
        return Ok(rpi_extcore::dialogs::answer(
            id,
            ui,
            &json!({"cancelled":true}),
        ));
    };
    let options = rpi_extcore::dialogs::titles(ui).ok_or("unsupported dialog options")?;
    let (text, comment) = if !freeform && !options.is_empty() && ui["allowComment"] == true {
        text.split_once('|')
            .map_or((text.as_str(), None), |(choice, comment)| {
                (choice, Some(comment.trim()))
            })
    } else {
        (text.as_str(), None)
    };
    let selections = text
        .split(',')
        .map(|v| index(v.trim()).and_then(|index| options.get(index).copied()))
        .collect::<Option<Vec<_>>>();
    let values = if freeform {
        vec![text]
    } else {
        selections.unwrap_or_else(|| vec![text.trim()])
    };
    let mut input = json!({"answer":{"values":values}});
    if let Some(comment) = comment {
        input["answer"]["text"] = json!(comment);
    }
    let answer = rpi_extcore::dialogs::answer(id, ui, &input);
    if answer["cancelled"] == true {
        return Err("Enter a valid dialog answer or press Esc to cancel".into());
    }
    Ok(answer)
}

#[cfg(test)]
mod command_tests {
    use super::{json, ranked_commands, settled_for_suggestion, settled_status, ProgramState};

    #[test]
    fn a_turn_starting_during_the_countdown_disarms_auto_send() {
        let mut view = super::ViewState {
            auto_submit: Some((tokio::time::Instant::now(), "voice draft".into())),
            ..Default::default()
        };
        // The entire turn may settle before the next input poll.
        view.update_lifecycle(&json!({"type":"agent_start"}));
        view.update_lifecycle(&json!({"type":"agent_settled", "outcome":"completed"}));
        assert!(view.auto_submit.is_none());
    }

    #[test]
    fn retry_display_tracks_attempts_without_finishing_the_run() {
        let mut view = super::ViewState::default();
        let start = json!({"type":"agent_start"});
        let retry = json!({"type":"retry_scheduled", "attempt":1,"maxRetries":2,"delayMs":3000});
        view.update_lifecycle(&start);
        view.update_lifecycle(&json!({"type":"agent_end"}));
        view.update_lifecycle(&retry);
        assert!(view.running && view.retry.is_some());
        view.update_lifecycle(&start);
        assert!(view.retried && view.retry.is_none());
        view.update_lifecycle(
            &json!({"type":"retry_scheduled", "attempt":-1, "maxRetries":2, "delayMs":100}),
        );
        assert!(view.retry.is_none());
        view.aborting = true;
        view.update_lifecycle(&retry);
        assert!(view.retry.is_none());
        view.update_lifecycle(&json!({"type":"agent_settled", "outcome":"aborted"}));
        view.update_lifecycle(&retry);
        assert!(!view.running && !view.aborting && view.retry.is_none());
    }

    #[test]
    fn terminal_outcomes_distinguish_completion_from_cancellation_and_failure() {
        assert_eq!(
            settled_status(&json!({"outcome":"completed"})),
            ProgramState::Done
        );
        assert_eq!(
            settled_status(&json!({"outcome":"aborted", "error":"cancelled"})),
            ProgramState::Idle
        );
        assert_eq!(
            settled_status(&json!({"outcome":"suspended"})),
            ProgramState::Idle
        );
        assert_eq!(
            settled_status(&json!({"outcome":"failed"})),
            ProgramState::Error
        );
    }

    #[test]
    fn suggestions_fire_only_after_a_successful_settle() {
        // A cancelled or compacted turn must not request a next prompt.
        assert!(settled_for_suggestion(&json!({"outcome":"completed"})));
        assert!(settled_for_suggestion(
            &json!({"outcome":"completed","error":null})
        ));
        assert!(!settled_for_suggestion(&json!({"outcome":"compacted"})));
        assert!(!settled_for_suggestion(&json!({"outcome":"aborted"})));
        assert!(!settled_for_suggestion(&json!({"outcome":"failed"})));
        assert!(!settled_for_suggestion(&json!({"outcome":"suspended"})));
        assert!(!settled_for_suggestion(
            &json!({"outcome":"completed","error":"boom"})
        ));
        assert!(!settled_for_suggestion(
            &json!({"outcome":"completed","aborted":true})
        ));
        assert!(!settled_for_suggestion(&json!({})));
    }

    #[test]
    fn skill_short_names_and_explicit_commands_share_the_host_matcher() {
        let names = |query| {
            let items = ["/help", "/help", "/skill:help", "/skill:context-check"]
                .into_iter()
                .map(|name| (name.to_owned(), None))
                .collect();
            ranked_commands(query, items)
                .into_iter()
                .map(|item| item.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(names("help"), ["/help", "/skill:help"]);
        assert_eq!(names("ctchk"), ["/skill:context-check"]);
        assert_eq!(names("skill:con"), ["/skill:context-check"]);
    }
}

#[cfg(test)]
mod parity_tests {
    use super::*;

    #[test]
    fn thinking_input_prefers_exact_provider_labels_over_standard_spelling() {
        let levels = json!({"levels":["off", "high", "HIGH", "CaseLabel"]});
        assert_eq!(thinking_label("OFF", &levels), Some("off"));
        assert_eq!(thinking_label("HIGH", &levels), Some("HIGH"));
        assert_eq!(thinking_label("HiGh", &levels), Some("high"));
        assert_eq!(thinking_label("XHIGH", &levels), Some("xhigh"));
        assert_eq!(thinking_label("CaseLabel", &levels), Some("CaseLabel"));
        assert_eq!(thinking_label("caselabel", &levels), Some("caselabel"));
        assert_eq!(thinking_label("HIGH", &Value::Null), Some("HIGH"));
    }

    #[test]
    fn thinking_input_checks_native_utf8_byte_and_character_limits() {
        for invalid in ["", "two words", "a\u{3000}b", "a\u{7f}"] {
            assert_eq!(thinking_label(invalid, &Value::Null), None);
        }
        let limit = "高".repeat(21) + "x";
        assert!(thinking_label(&limit, &Value::Null).is_some());
        assert!(thinking_label(&(limit + "x"), &Value::Null).is_none());
    }

    #[test]
    fn recovered_drafts_survive_failed_switches_and_new_sessions() {
        let mut state = ViewState {
            mode: SessionMode::Local,
            last_recovered_batch: Some("batch".into()),
            ..Default::default()
        };
        let draft = Draft::from_reclaimed(&json!({
            "text":"second draft",
            "images":[{
                "mediaType":"image/gif",
                "data":"R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw=="
            }]
        }))
        .unwrap();
        state.reclaimed.push_back(draft);
        state.reset_after_switch(None);
        assert_eq!(state.reclaimed.len(), 1);
        assert_eq!(state.last_recovered_batch.as_deref(), Some("batch"));
        for action in [
            SessionAction::Fork(None),
            SessionAction::Fork(Some("missing".into())),
            SessionAction::Resume("other".into()),
            SessionAction::Selected("other".into(), "/project".into(), "other.jsonl".into()),
            SessionAction::Import("other.jsonl".into()),
        ] {
            let notice = state.request_switch(action).unwrap_err();
            assert!(notice.contains("/draft-next"));
            assert!(state.next_session.is_none() && state.after_turn.is_none());
        }
        assert!(state.request_switch(SessionAction::New).unwrap());
        state.reset_after_switch(Some(&SessionAction::New));
        assert_eq!(state.reclaimed.len(), 1);
        assert!(state.last_recovered_batch.is_none());
        assert!(state.mode.can_switch());
    }

    #[test]
    fn forks_keep_lane_choices_with_or_without_an_entry() {
        let id = "12345678-0000-0000-0000-000000000000";
        assert!(SessionAction::Fork(Some(id.into())).carries_lane_choices());
        assert!(SessionAction::Fork(None).carries_lane_choices());
        assert!(SessionAction::New.carries_lane_choices());
        assert!(!SessionAction::Resume(id.into()).carries_lane_choices());
        assert!(!SessionAction::Import("saved.jsonl".into()).carries_lane_choices());
    }

    #[test]
    fn resume_hint_only_quotes_safe_local_arguments() {
        let id = "12345678-0000-0000-0000-000000000000";
        let command = |path: &str| resume_command(id, Some(std::path::Path::new(path)));
        assert_eq!(
            resume_command(id, None),
            Some(format!("rpi --session {id}"))
        );
        assert_eq!(
            command("/tmp/my sessions"),
            Some(format!(
                "rpi --session-dir \"/tmp/my sessions\" --session {id}"
            ))
        );
        assert_eq!(
            command("/tmp/$x's"),
            Some(format!("rpi --session-dir '/tmp/$x'\\''s' --session {id}"))
        );
        assert_eq!(command("/tmp/\u{1b}[31m"), None);
        assert_eq!(resume_command("ephemeral", None), None);
        assert_eq!(resume_command(&"x".repeat(36), None), None);
    }

    #[test]
    fn compatible_model_alias_requires_one_gateway_and_prefers_exact_matches() {
        let mut data = json!({"models":[
            {"provider":"gateway","id":"Code","api":"anthropic-messages"},
            {"provider":"other","id":"Code","api":"openai-completions"}
        ]});
        assert_eq!(
            exact_model(&data, "Anthropic/CODE"),
            Some(("gateway", "Code"))
        );
        assert_eq!(exact_model(&data, "code"), None);
        data["models"][1]["api"] = json!("anthropic-messages");
        assert_eq!(exact_model(&data, "anthropic/code"), None);
        data["models"][1]["provider"] = json!("anthropic");
        assert_eq!(
            exact_model(&data, "anthropic/code"),
            Some(("anthropic", "Code"))
        );
    }

    #[test]
    fn model_cycle_retains_off_scope_current_in_both_directions() {
        let data = json!({"models":[{"provider":"p","id":"b"},{"provider":"p","id":"a"},{"provider":"p","id":"c"}]});
        for backwards in [false, true] {
            assert_eq!(
                cycle_model(&data, &["missing".into()], "p/a", backwards),
                Some(("p", "a"))
            );
        }
        let scope = ["b".into(), "p/c".into()];
        assert_eq!(cycle_model(&data, &scope, "p/a", false), Some(("p", "b")));
        assert_eq!(cycle_model(&data, &scope, "p/a", true), Some(("p", "c")));
    }

    #[test]
    fn model_ids_are_not_parsed_as_current_markers() {
        let data = json!({"models":[
            {"provider":"p","id":"tag (current)"},
            {"provider":"p","id":"live"}
        ]});
        for save in [true, false] {
            let picker = model_picker(&data, "P/LIVE", None, save).unwrap();
            let Some(Pick::Model { request, .. }) = picker.selected() else {
                panic!()
            };
            assert_eq!(request["modelId"], "live");
            let picker = picker.with_filter("current");
            let Some(Pick::Model { request, .. }) = picker.selected() else {
                panic!()
            };
            assert_eq!(request["modelId"], "tag (current)");
        }
    }

    #[test]
    fn model_picker_hides_case_duplicates_but_rejects_ambiguous_selection() {
        let data = json!({"models":[
            {"provider":"First","id":"one","api":"a","name":"Visible"},
            {"provider":"first","id":"ONE","api":"a","name":"Hidden"},
            {"provider":"other","id":"two","api":"a"}
        ], "exactProviderMatch": true});
        assert_eq!(exact_model(&data, "First/one"), None);
        assert_eq!(exact_model(&data, "one"), None);
        for save in [false, true] {
            let picker = model_picker(&data, "first/ONE", None, save).unwrap();
            assert!(matches!(picker.selected(),
                Some(Pick::Model { display, ambiguous: true, .. }) if display == "Visible"
            ));
            assert!(picker.with_filter("Hidden").selected().is_none());
            let picker = model_picker(&data, "two", None, save).unwrap();
            assert!(matches!(picker.selected(),
                Some(Pick::Model { request, ambiguous: false, .. }) if request["provider"] == "other"
            ));
        }
        assert_eq!(
            cycle_model(&data, &[], "First/one", false),
            Some(("first", "ONE"))
        );
    }

    #[test]
    fn unfiltered_picker_sends_provider_for_duplicate_model_ids() {
        let data = json!({"models":[{"provider":"a","id":"same"},{"provider":"b","id":"same"}]});
        let picker = model_picker(&data, "b/same", None, false).unwrap();
        let Some(Pick::Model { request, .. }) = picker.selected() else {
            panic!()
        };
        assert_eq!(
            request,
            json!({"type":"set_model","provider":"b","modelId":"same"})
        );
    }

    #[test]
    fn usage_keeps_branch_and_latest_cache_rates_separate() {
        let text = usage_markdown(
            &json!({"leafId":"x"}),
            &json!({"messageCount":1,"cacheRead":500,"input":400,"cacheWrite":100,"output":8,"cacheHitRate":60.0}),
        );
        assert!(text.contains("total tokens: 1008"));
        assert!(text.contains("cache hit ratio: 50.0% (latest: 60.0%)"));
    }
}
