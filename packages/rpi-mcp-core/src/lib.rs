#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]
pub mod config;
mod configured;
pub mod connection;
pub mod control;
pub mod http;
pub mod jsonrpc;
mod kit;
mod modern;
pub use modern::MODERN_PROTOCOL_VERSION;
mod process;
/// Owned platform primitives for trusted local native operations.
pub use process::{ProcessTree, SharedFileLock};
mod runtime;
mod schema;
pub use schema::valid_form;
pub mod transport;
pub use config::{Exposure, HttpServer, McpConfig, McpServerConfig, StdioServer};
pub use configured::{ConfiguredHttp, ConfiguredStdio, DiscoveryLimits};
pub use connection::{
    initialize_request, initialized_notification, parse_initialize, parse_tools_call,
    parse_tools_list, tools_call_request, tools_list_request, ServerInfo, PROTOCOL_VERSION,
};
pub use control::Control;
pub use http::validate_configured_http;
pub use jsonrpc::{
    call_result_text, tool_list, ErrorObject, Notification, Request, Response, Tool,
};
pub use runtime::{
    CatalogLease, ClientIdentity, CoreRequestContext, DiscoveredServer, InputHandler, McpRuntime,
    ResourceUpdate, ResourceUpdateBatch,
};
pub use transport::{http_request, StdioTransport};

#[cfg(test)]
mod configured_http_tests;
