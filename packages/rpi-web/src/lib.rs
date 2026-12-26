//! Capability-driven Web bridge for the native `rpi --mode rpc` host.

#![forbid(unsafe_code)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

mod assets;
pub mod config;
mod desktop;
mod file_links;
mod plugin;
mod server;
mod startup;
mod web_docs;
mod web_extensions;
mod web_file;

pub use server::{run, run_with_host_area, AppConfig};
