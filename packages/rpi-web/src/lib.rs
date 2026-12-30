//! Capability-driven Web bridge for the native `rpi --mode rpc` host.

#![forbid(unsafe_code)]
#![allow(clippy::not_unsafe_ptr_arg_deref)]

// Use mimalloc inside the Web extension itself: this cdylib is loaded into the
// host process and otherwise allocates on glibc arenas.
#[cfg(all(unix, not(target_env = "musl")))]
#[global_allocator]
static GLOBAL_ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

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
