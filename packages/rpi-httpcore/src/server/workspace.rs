//! The public workspace contract. Both hosts install the same method/path pairs.
//! Only the owner of a workspace can open sessions or interpret commands.
use super::{children, events, projects, sessions, system, AppState};
use axum::{
    extract::{DefaultBodyLimit, Request, State},
    handler::Handler,
    response::Response,
    routing, Router,
};
use std::future::Future;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Access {
    Observe,
    Preview,
    Manage,
}

pub(crate) trait WorkspaceBackend: Clone + Send + Sync + 'static {
    fn allows(&self, access: Access, operation: Operation) -> bool;
    fn execute(
        self,
        operation: Operation,
        request: Request,
    ) -> impl Future<Output = Response> + Send;
}

// Bind the existing typed extractors to the in-process implementation. A remote
// implementation receives only operations explicitly included in its grant.
macro_rules! workspace {
    ($($scope:ident $method:ident $name:ident $path:literal => $handler:path;)+) => {
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub(crate) enum Operation { $($name,)+ }

        impl WorkspaceBackend for AppState {
            fn allows(&self, _: Access, _: Operation) -> bool { true }
            async fn execute(self, operation: Operation, request: Request) -> Response {
                match operation {
                    $(Operation::$name => $handler.call(request, self).await,)+
                }
            }
        }

        pub(crate) fn routes<B: WorkspaceBackend>(backend: &B) -> Router<B> {
            let mut router = Router::new();
            $(if backend.allows(Access::$scope, Operation::$name) {
                let operation = Operation::$name;
                let endpoint = routing::$method(move |State(state): State<B>, request: Request| {
                    state.execute(operation, request)
                });
                let endpoint = if operation == Operation::Upload {
                    endpoint.layer(DefaultBodyLimit::max(projects::UPLOAD_BODY_LIMIT))
                } else { endpoint };
                router = router.route(concat!("/api/v1/", $path), endpoint);
            })+
            router
        }
    };
}

workspace! {
    Observe get Capabilities "capabilities" => system::capabilities;
    Observe get Projects "projects" => projects::list_projects;
    Observe get Sessions "sessions" => sessions::list_sessions;
    Observe get Session "sessions/{id}" => sessions::get_session;
    Observe get Snapshot "sessions/{id}/snapshot" => sessions::snapshot;
    Observe get Summaries "sessions/{id}/message-summaries" => sessions::message_summaries;
    Observe get Window "sessions/{id}/message-window" => sessions::message_window;
    Observe post Timings "sessions/{id}/run-timings/query" => sessions::run_timings;
    Observe get Events "sessions/{id}/events" => events::events;
    Manage get SessionSocket "sessions/{id}/socket" => events::socket;
    Manage get Inventory "live/events" => events::live_events;
    Manage get InventorySocket "live/socket" => events::live_socket;
    Manage get ChildEvents "sessions/{id}/tool-program/events" => children::child_events;
    Manage get SavedPreview "sessions/{id}/preview" => sessions::session_preview;
    Preview get Files "projects/{id}/files" => projects::project_files;
    Preview get File "projects/{id}/file" => projects::project_file;
    Preview get Image "projects/{id}/image" => projects::project_image;
    Preview get Document "projects/{id}/document" => projects::project_document;
    Preview get Download "projects/{id}/download" => projects::project_download;
    Preview get Related "projects/{id}/related-files" => projects::project_related_files;
    Preview get GitStatus "projects/{id}/git/status" => projects::project_status;
    Preview get GitDiff "projects/{id}/git/diff" => projects::project_diff;
    Manage post CreateProject "projects" => projects::create_project;
    Manage post RenameProject "projects/{id}/rename" => projects::rename_project;
    Manage post ProjectMetadata "projects/{id}/metadata" => projects::project_metadata;
    Manage get ResourceCatalog "projects/{id}/resources" => projects::project_resources;
    Manage post Create "sessions" => sessions::create_session;
    Manage post Open "sessions/{id}/open" => sessions::open_session;
    Manage post Rename "sessions/{id}/rename" => sessions::rename_session;
    Manage post Metadata "sessions/{id}/metadata" => sessions::session_metadata;
    Manage delete Delete "sessions/{id}" => sessions::delete_session;
    Manage post Fork "sessions/{id}/fork" => sessions::fork_session;
    Manage post Clone "sessions/{id}/clone" => sessions::clone_session;
    Manage post Command "sessions/{id}/commands" => sessions::command;
    Manage post Upload "projects/{id}/upload" => projects::upload_project_file;
    Manage post Children "sessions/{id}/tool-program/children/query" => children::child_summaries;
    Manage post Phases "sessions/{id}/tool-program/phases/query" => children::child_phases;
    Manage post ChildBody "sessions/{id}/tool-program/body/query" => children::child_body;
    Manage post ChildSnapshot "sessions/{id}/tool-program/snapshot" => children::child_snapshot;
    Manage post Speech "tts" => system::tts;
}
