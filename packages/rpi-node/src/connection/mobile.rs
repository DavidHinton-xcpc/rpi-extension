//! Bounded, synchronous mobile API. No network handles or credentials retained.
//! The caller owns the buffers and treats the returned schedule as opaque.
use super::{
    binding::Binding,
    easytier::{local_forward, Forward},
    routing::{Event, Schedule, DIRECT_MS, ROAM_MS},
};
use rpi_node_discovery::RemoteRoute;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Request {
    Defaults,
    Discover {
        binding: Binding,
        directory_id: String,
        routes: Vec<RemoteRoute>,
    },
    Next {
        schedule: Schedule,
        event: Event,
        elapsed_ms: u32,
    },
    Forward {
        profile: Forward,
    },
    LocalForward {
        local_port: u16,
        port: u16,
    },
}

fn respond(input: &[u8]) -> Option<String> {
    match serde_json::from_slice(input).ok()? {
        Request::Defaults => Some(json!({"directMs":DIRECT_MS, "roamMs":ROAM_MS}).to_string()),
        Request::Discover {
            binding,
            directory_id,
            routes,
        } => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs();
            let resolved = binding.discover(&directory_id, &routes, now).ok()?;
            serde_json::to_string(resolved).ok()
        }
        Request::Next {
            mut schedule,
            event,
            elapsed_ms,
        } => {
            let action = schedule.next(event, elapsed_ms);
            Some(json!({"schedule":schedule, "action":action}).to_string())
        }
        Request::Forward { profile } => profile.config().ok(),
        Request::LocalForward { local_port, port } => local_forward(local_port, port).ok(),
    }
}

/// # Safety
/// The caller must provide non-overlapping, valid input and writable output
/// buffers of the specified byte lengths, alive until this call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rpi_node_mobile_v1(
    input: *const u8,
    len: usize,
    output: *mut u8,
    capacity: usize,
) -> usize {
    if input.is_null() || output.is_null() || !(1..=16384).contains(&len) {
        return 0;
    }
    // SAFETY: The caller keeps this buffer alive for the call.
    let bytes = unsafe { std::slice::from_raw_parts(input, len) };
    let Some(response) = respond(bytes).filter(|s| s.len() <= capacity) else {
        return 0;
    };
    // SAFETY: Length was checked above. Response is independently allocated.
    unsafe { std::ptr::copy_nonoverlapping(response.as_ptr(), output, response.len()) };
    response.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_bounded_and_invalid_calls_do_not_echo_secrets() {
        for input in [br#"{"op":"defaults"}"#.as_slice(), b"bad-secret", &[]] {
            let mut out = [0; 2];
            // SAFETY: Both buffers have the stated lengths.
            assert_eq!(
                unsafe {
                    rpi_node_mobile_v1(input.as_ptr(), input.len(), out.as_mut_ptr(), out.len())
                },
                0
            );
            assert_eq!(out, [0; 2]);
        }
    }
}
