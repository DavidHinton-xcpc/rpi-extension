#![forbid(unsafe_code)]

mod engine;
#[cfg(any(test, rpi_loadout))]
mod loadout;
use engine::{Action, Request};
use rpi_plugin_sdk::handles::ToolHandles;
#[cfg(test)]
use rpi_plugin_sdk::StbStringRef;
use rpi_plugin_sdk::{
    FreeStringFn, RuntimeActionFn, RuntimeActionId, StbString, StepHandle, StepResult,
    ToolPartialCb,
};
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

#[derive(Clone, Copy)]
struct RuntimeFns {
    action: RuntimeActionFn,
    free: FreeStringFn,
}
// Process-lifetime functions only, never registration user_data or capabilities.
static HOST: Mutex<Option<RuntimeFns>> = Mutex::new(None);
static JOBS: ToolHandles<Job> = ToolHandles::new();
struct Job {
    receiver: Receiver<Result<Value, String>>,
    worker: Option<JoinHandle<()>>,
    completed: bool,
}

fn bind(host: Option<RuntimeFns>, params: &Value) -> Result<Arc<Action>, String> {
    let host = host
        .ok_or("ToolProgram host bridge unavailable; upgrade to an action-30 host (no fallback)")?;
    let metadata = &params["__rpi"];
    let handle = metadata["runtimeHandle"].as_u64().and_then(|n|usize::try_from(n).ok()).filter(|n|*n != 0)
        .ok_or("ToolProgram requires a host-provided invocation runtimeHandle; upgrade the host (no fallback)")?;
    let key = metadata["runtimeKey"].as_str().filter(|k|!k.is_empty())
        .ok_or("ToolProgram requires a host-provided invocation runtimeKey; upgrade the host (no fallback)")?.to_owned();
    Ok(Arc::new(move |mut args: Value| {
        args["__rpiRuntimeKey"] = json!(key);
        let request_id = args
            .get("requestId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let encoded = args.to_string();
        struct RuntimeCall {
            runtime_action: RuntimeActionFn,
            free_string: FreeStringFn,
            user_data: *mut std::ffi::c_void,
        }
        let call = RuntimeCall {
            runtime_action: host.action,
            free_string: host.free,
            user_data: handle as *mut std::ffi::c_void,
        };
        let (rc, text) = rpi_plugin_sdk::call_action!(call, RuntimeActionId::ToolProgram, &encoded);
        // Never echo malformed host frames or authentication capabilities.
        if text.len() > engine::MAX_JSON {
            return Err("ToolProgram response exceeds 1 MiB".into());
        }
        let mut value: Value = serde_json::from_str(&text).map_err(|_| {
            format!(
                "invalid ToolProgram response (status {rc}); host action 30 / protocol v1 required"
            )
        })?;
        redact(&mut value, &key);
        if let Some(error) = value
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_owned)
        {
            // The numeric handle is not a credential. Replacing its digits
            // corrupts ordinary diagnostics (e.g. handle 3 and "32 MiB").
            // Actual invocation credentials were already guarded above.
            let mut error = error;
            if let Some(id) = &request_id {
                error = error.replace(id, "[request]");
            }
            value["error"] = json!(error);
        }
        if rc != 0 {
            return Err(format!(
                "ToolProgram action 30 failed: {}",
                engine::bounded(
                    value
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("unsupported host or expired invocation; upgrade host"),
                    4096
                )
            ));
        }
        Ok(value)
    }))
}
fn redact(value: &mut Value, key: &str) {
    match value {
        Value::String(s) => *s = s.replace(key, "[redacted]"),
        Value::Object(m) => {
            // Never rename credential-bearing names: replacement could collide
            // with a legitimate sibling and silently overwrite its business data.
            m.retain(|name, _| !name.contains(key));
            for v in m.values_mut() {
                redact(v, key);
            }
        }
        Value::Array(a) => {
            for v in a {
                redact(v, key);
            }
        }
        _ => {}
    }
}
fn tool_result(mut value: Value) -> String {
    if matches!(value["status"].as_str(), Some("completed" | "terminated")) {
        if let Some(reference) = value
            .as_object_mut()
            .and_then(|v| v.remove("nativeResultReference"))
        {
            if reference["version"].as_u64() == Some(1)
                && reference["id"].as_str().is_some_and(|id| !id.is_empty())
            {
                return json!({"$rpiToolResult":1,"isError":value["isError"] == true,
                    "resultReference":reference})
                .to_string();
            }
        }
    }
    let exact = value.as_object_mut().and_then(|v| v.remove("nativeResult"));
    let parts = value
        .as_object_mut()
        .and_then(|v| v.remove("nativeContentParts"));
    let content = value
        .as_object_mut()
        .and_then(|v| v.remove("nativeContent"));
    let is_error = value["isError"] == true
        || (value.get("status").is_some()
            && !matches!(value["status"].as_str(), Some("completed" | "terminated")));
    let terminate = value["terminate"] == true;
    let content = match content {
        Some(Value::Array(mut blocks)) => {
            if is_error {
                let reason = value["error"].as_str().unwrap_or("codemode failed");
                blocks.push(json!({"type":"text","text":format!("codemode error: {}", engine::bounded(reason, 512))}));
            }
            Value::Array(blocks)
        }
        Some(content) => content,
        None => json!([{"type":"text","text":value.to_string()}]),
    };
    // Exact selection carries the child payload and trusted error state.
    // Keep diagnostics in the internal summary, not in native selected details.
    let native = if let Some(exact) = exact.filter(|_| value["status"] == "completed") {
        let mut result =
            json!({"content":exact["content"],"details":exact["details"],"terminate":terminate});
        if let Some(output) = exact.get("structuredContent") {
            result["structuredContent"] = output.clone();
        }
        result
    } else {
        json!({"content":content,"details":value,"terminate":terminate})
    };
    let encoded = if let Some(Value::Array(mut parts)) = parts {
        if is_error {
            let reason = value["error"].as_str().unwrap_or("codemode failed");
            parts.push(json!({"content":[{"type":"text","text":format!("codemode error: {}", engine::bounded(reason, 512))}]}));
        }
        json!({"$rpiToolResult":1,"isError":is_error,
            "result":{"details":value,"terminate":terminate},"contentParts":parts})
        .to_string()
    } else {
        json!({"$rpiToolResult":1,"isError":is_error,"result":native}).to_string()
    };
    if encoded.len() <= engine::MAX_JSON {
        return encoded;
    }
    // Compact without losing error or termination. No child usage/name rollup:
    // finalized accounting and descendant drain are exclusively host-owned.
    let mut summary = json!({"status":"error","result":null,
        "error":"encoded codemode output exceeds 1 MiB (including text/structured framing)",
        "logs":value.get("logs"),"calls":value.get("calls"),
        "durationMs":value.get("durationMs"),"terminate":terminate});
    if summary.to_string().len() > engine::MAX_JSON / 4 {
        summary["logs"] = json!([]);
        summary["calls"] = json!([]);
    }
    json!({"$rpiToolResult":1,"isError":true,"result":{
        "content":[{"type":"text","text":summary.to_string()}],
        "details":summary,"terminate":terminate}})
    .to_string()
}

rpi_plugin_sdk::execute_handler!(fn execute(_tool_call_id, params) {
    rpi_plugin_sdk::guard(|| {
        let text = params.to_string_lossy();
        drop(params);
        let params: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let request = engine::parse_request(&params);
        let host = *HOST.lock().unwrap_or_else(|e|e.into_inner());
        let cancelled = Arc::new(AtomicBool::new(false));
        let token = cancelled.clone();
        let (sender,receiver) = mpsc::channel();
        let worker = thread::spawn(move || {
            let result = rpi_plugin_sdk::guard(|| {
                let request = request?;
                let action = bind(host,&params)?;
                match request {
                    Request::List { offset,limit } => engine::list_page(&*action,offset,limit),
                    Request::Execute { code,timeout_ms } => {
                        // Negotiate before guest execution. Infrastructure failures stay ABI Err;
                        // never feed this envelope to an older lenient action-30 host.
                        let discovery_started = std::time::Instant::now();
                        engine::list_page(&*action,0,32)?;
                        let remaining = timeout_ms.saturating_sub(discovery_started.elapsed().as_millis().min(u64::MAX as u128) as u64);
                        Ok(engine::execute(&code,remaining,action,token))
                    },
                }
            }).unwrap_or_else(|_|Err("codemode worker panicked; no calls retried".into()));
            let _ = sender.send(result);
        });
        JOBS.insert_with_cancel(Job { receiver,worker:Some(worker),completed:false },cancelled)
    }).unwrap_or(std::ptr::null_mut())
});

extern "C" fn poll(
    handle: StepHandle,
    _: Option<ToolPartialCb>,
    _: *mut std::ffi::c_void,
) -> StepResult {
    rpi_plugin_sdk::guard(|| {
        let Some(entry) = JOBS.get(handle) else {
            return StepResult::err(StbString::from_string("invalid codemode handle".into()));
        };
        let mut job = entry.lock();
        if job.completed {
            return StepResult::err(StbString::from_string(
                "codemode polled after completion".into(),
            ));
        }
        match job.receiver.try_recv() {
            Ok(Ok(value)) => {
                job.completed = true;
                StepResult::done(StbString::from_string(tool_result(value)))
            }
            Ok(Err(e)) => {
                job.completed = true;
                StepResult::err(StbString::from_string(e))
            }
            Err(TryRecvError::Empty) => StepResult::pending(StbString::empty()),
            Err(TryRecvError::Disconnected) => {
                job.completed = true;
                StepResult::err(StbString::from_string(
                    "codemode worker disconnected".into(),
                ))
            }
        }
    })
    .unwrap_or_else(|_| StepResult::err(StbString::from_string("codemode poll panicked".into())))
}
extern "C" fn cancel(handle: StepHandle) {
    let _ = rpi_plugin_sdk::guard(|| JOBS.cancel(handle));
}
extern "C" fn destroy(handle: StepHandle) {
    let _ = rpi_plugin_sdk::guard(|| {
        if let Some(entry) = JOBS.remove(handle) {
            let worker = entry.lock().worker.take();
            if let Some(worker) = worker {
                let _ = worker.join();
            }
        }
    });
}

fn schema() -> rpi_plugin_sdk::StableToolSchema {
    rpi_plugin_sdk::StableToolSchema {
        name: StbString::from_string("codemode".into()),
        description: StbString::from_string(concat!(
            "Batch calls or filter results in async JS. ",
            "Use await tools.name(args) or tools.call(name,args) with exact names from tools.list(). ",
            "Discover via await api(name) or searchTools(query,{namespace}). ",
            "Promise.all supports up to 8 active calls. ",
            "128 calls per tree. Return compact JSON (1 MiB max). Top-level content selects native output. ",
            "print and console share 256 entries and 64 KiB of UTF-8 text. ",
            "Exceeding either limit fails the program. Fresh JS, 32 MiB heap. ",
            "No RegExp, regex literals or implicit regex (match/search/matchAll). ",
            "Plain string replace/split work. No direct filesystem/network/process. Host approvals apply. ",
            "Errors/cancellation never roll back or retry calls. ",
            "tools.result(r) forwards one exact native result (error.result for caught tool errors). ",
            "Do not mix it with emit or returned content. ",
            "tools.emit(r, indices?) forwards selected text/images alongside a summary. ",
            "Results over 1 MiB are lazy read-only receipts (16 retained, 64 MiB per tree). ",
            "Field access loads the whole receipt. Forward without reading. ",
            "tools.release(r) frees unselected receipts. ",
            "Native output up to 128 blocks/32 MiB, inline up to 1 MiB. ",
            "Use tools.call for a tool named release.",
        ).into()),
        parameters: StbString::from_string(json!({
            "type":"object", "x-rpi-execution-mode":"sequential", "x-rpi-result-envelope":1, "x-rpi-codemode":1, "properties": {
                "action":{"type":"string","enum":["list","execute"],"default":"execute","description":"execute (default) runs code; list pages the effective invocation catalog without running code. Follow nextOffset until null."},
                "code":{"type":"string","minLength":1,"description":"JavaScript async function body, not TypeScript; required for execute. 1..65536 UTF-8 bytes. Return a JSON-compatible value (up to 1 MiB)."},
                "timeoutMs":{"type":"integer","minimum":1,"maximum":120000,"default":30000,"description":"Execute-only total deadline in milliseconds, including catalog discovery; default 30000, range 1..120000. Invalid values are rejected. Timeout does not undo tool effects."},
                "offset":{"type":"integer","minimum":0,"maximum":1024,"default":0,"description":"List-only entry offset, default 0, range 0..1024. Use the previous nextOffset; catalogs above the extension limit fail explicitly."},
                "limit":{"type":"integer","minimum":1,"maximum":128,"default":32,"description":"List-only maximum entries per page, default 32, range 1..128; not a total catalog limit. nextOffset indicates more entries."}
            }, "additionalProperties":true,
            "allOf":[{"if":{"properties":{"action":{"const":"execute"}}},"then":{"required":["code"]}}]
        }).to_string()),
    }
}
// The worker owns its invocation capability and QuickJS runtime. Destroy
// cancels and joins it while the host still keeps this image loaded.
rpi_plugin_sdk::export_shared_plugin!(|api| {
    let Some(register) = api.register_tool else {
        return 1;
    };
    *HOST.lock().unwrap_or_else(|e| e.into_inner()) = Some(RuntimeFns {
        action: api.runtime_action,
        free: api.free_string,
    });
    #[cfg(rpi_loadout)]
    {
        let _ =
            rpi_plugin_sdk::register_prepare_loadout(api, loadout::callback, std::ptr::null_mut());
    }
    let schema = schema();
    register(
        &schema,
        execute,
        poll,
        cancel,
        destroy,
        rpi_plugin_sdk::callbacks::free_string,
    )
});

#[cfg(test)]
mod tests;
