use super::{App, DatabaseError, Error, Store};
use crate::store::{A2aScope, A2aTask};
use axum::Router;
use rpi_a2a_core::{AgentConfig, BackendError, SendText, Task, TaskBackend, TaskState};
use rpi_mess::wire::TaskState as MessTaskState;
use std::sync::Arc;
use url::Url;
use uuid::Uuid;

pub(crate) struct A2aConfig {
    scope: A2aScope,
    agent: AgentConfig,
}

impl A2aConfig {
    pub(crate) fn new(
        store: &Store,
        scope: A2aScope,
        mut origin: Url,
        bearer_token: String,
    ) -> Result<Self, String> {
        let agent = store
            .a2a_agent(scope, &bearer_token)
            .map_err(|error| match error {
                Error::Missing => {
                    "A2A requires an active human sender and an active Agent in the selected room"
                        .into()
                }
                _ => error.to_string(),
            })?;
        origin.set_path("/a2a");
        Ok(Self {
            scope,
            agent: AgentConfig {
                name: agent.name,
                description: "Queue and retrieve text tasks for a Mess Agent.".into(),
                endpoint: origin,
                bearer_token,
            },
        })
    }

    pub(super) fn router(self, app: App) -> Result<Router, String> {
        rpi_a2a_core::router(
            self.agent,
            Arc::new(MessBackend {
                app,
                scope: self.scope,
            }),
        )
        .map_err(|error| format!("A2A configuration: {error}"))
    }
}

struct MessBackend {
    app: App,
    scope: A2aScope,
}

#[async_trait::async_trait]
impl TaskBackend for MessBackend {
    async fn submit(&self, request: SendText) -> Result<Task, BackendError> {
        let scope = self.scope;
        self.app
            .database(move |store| store.a2a_submit(scope, &request.message_id, request.text))
            .await
            .map(Task::from)
            .map_err(backend_error)
    }

    async fn get(&self, task_id: &str) -> Result<Task, BackendError> {
        let id = Uuid::parse_str(task_id).map_err(|_| BackendError::NotFound)?;
        let scope = self.scope;
        self.app
            .database(move |store| store.a2a_get(scope, id))
            .await
            .map(Task::from)
            .map_err(backend_error)
    }
}

impl From<A2aTask> for Task {
    fn from(task: A2aTask) -> Self {
        Self {
            id: task.id.to_string(),
            state: match task.state {
                MessTaskState::Queued => TaskState::Submitted,
                MessTaskState::Running => TaskState::Working,
                MessTaskState::Completed => TaskState::Completed,
                MessTaskState::Failed => TaskState::Failed,
            },
            text: task.text,
        }
    }
}

fn backend_error(error: DatabaseError) -> BackendError {
    match error {
        DatabaseError::Busy => BackendError::Busy,
        DatabaseError::Store(Error::Input(_)) => BackendError::InvalidInput,
        DatabaseError::Store(Error::Missing | Error::Denied) => BackendError::NotFound,
        DatabaseError::Store(Error::Conflict) => BackendError::Conflict,
        DatabaseError::Store(Error::Database(error)) => {
            if matches!(
                error.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
            ) {
                return BackendError::Busy;
            }
            eprintln!("rpi-mess storage: {error}");
            BackendError::Internal
        }
        DatabaseError::Unavailable | DatabaseError::Store(Error::CursorConflict) => {
            BackendError::Internal
        }
    }
}
