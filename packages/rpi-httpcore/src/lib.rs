//! HTTP/SSE adapter for rpi-extcore; does not embed a frontend or load plugins.
#![forbid(unsafe_code)]
pub mod access;
pub mod config;
pub mod desktop;
pub mod node;
pub mod security;
pub mod server;
pub mod transport;
pub use config::AppConfig;
pub use node::node_discovery_router;
pub use rpi_extcore::external_tools::{ClientTool, ClientToolFuture, ClientTools};
pub use rpi_extcore::workspace::{image_at, resolve_project_file, Project};
pub use server::extensions::backend::{
    ExtensionApiFuture, ExtensionApiMethod, ExtensionApiRequest, ExtensionApiResponse,
    WebExtensionBackend, DEFAULT_EXTENSION_API_BODY_BYTES, MAX_EXTENSION_API_BODY_BYTES,
};
pub use server::extensions::{web_extensions_root, WebExtensionManifest, WebExtensionRegistry};
pub use server::{
    router, rpi_routes, rpi_routes_with_node_discovery, run, serve_headless_until, serve_until,
    serve_until_with_client_tools, serve_until_with_host_area, serve_until_with_local_host_socket,
    Listening,
};
