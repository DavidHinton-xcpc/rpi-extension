//! Shared node connection code. The desktop plugin and mobile adapter own
//! their respective listeners, SDK handles and shutdown.
pub mod binding;
pub mod easytier;
pub mod routing;

#[cfg(feature = "mobile")]
#[allow(unsafe_code)]
mod mobile;
