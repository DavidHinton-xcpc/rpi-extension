//! Explicit user command. Saved workflow definitions remain tool-only.
use rpi_plugin_sdk::{plugin_services as services, PluginApi, StbStringRef};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    ffi::c_void,
    sync::{LazyLock, Mutex},
};

type Clients = HashMap<usize, (PluginApi, i64)>;
static CLIENTS: LazyLock<Mutex<Clients>> = LazyLock::new(Default::default);
extern "C" fn stop(owner: *mut c_void) {
    CLIENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&(owner as usize));
}
extern "C" fn finish(_owner: *mut c_void) -> i32 {
    0
}

pub(super) fn install(api: &PluginApi) -> Result<(), i32> {
    let (Some(cleanup), Some(command)) = (api.register_plugin_lifecycle, api.register_command)
    else {
        return Ok(());
    };
    let Ok(token) = services::require(api, "todo.create", 1) else {
        return Ok(());
    };
    if cleanup(stop, finish, api.user_data) != 0 {
        return Err(1);
    }
    CLIENTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(api.user_data as usize, (*api, token));
    if command(
        StbStringRef::from_str("workflow-todo"),
        StbStringRef::from_str(
            "Create one Todo via an authorized plugin service: /workflow-todo <request-id> <text>",
        ),
        invoke,
    ) != 0
    {
        return Err(1);
    }
    Ok(())
}

rpi_plugin_sdk::string_handler! {
    fn invoke(input, out, owner) {
        let client = CLIENTS.lock().unwrap_or_else(|e| e.into_inner()).get(&(owner as usize)).copied();
        let Some((api, token)) = client else { return 1; };
        let Ok(request) = serde_json::from_str::<Value>(input) else { return 1; };
        let result = run(&api, token, request["args"].as_str().unwrap_or_default());
        i32::from(!out.write(result.to_string()))
    }
}
fn run(api: &PluginApi, token: i64, args: &str) -> Value {
    let Some((id, text)) = args.trim().split_once(char::is_whitespace) else {
        return json!({"kind":"message","text":"用法 /workflow-todo <请求 ID> <任务内容>","status":"invalid"});
    };
    if text.trim().is_empty() || text.len() > 4096 {
        return json!({"kind":"message","text":"任务内容必须为 1 到 4096 字节","status":"invalid"});
    }
    if !services::available(api, token) {
        return json!({"kind":"message","text":"未连接 todo.create 服务","status":"unavailable"});
    }
    let result = services::call(
        api,
        token,
        id,
        &json!({"text":text.trim()}).to_string(),
        5000,
    );
    let (status, message) = match result {
        Ok(reply) => {
            if let Some(task) = serde_json::from_str::<Value>(&reply)
                .ok()
                .and_then(|v| v["id"].as_u64())
            {
                return json!({"kind":"message","status":"created","id":task,"text":format!("已创建 Todo #{task}")});
            }
            ("unknown", "结果未确认，请先用 /todos 核对")
        }
        Err(services::DUPLICATE) => ("duplicate", "请求 ID 已受理，请用 /todos 核对"),
        Err(services::INVALID) => ("invalid", "请求 ID 格式无效"),
        Err(services::DENIED | services::UNAVAILABLE) => ("unavailable", "服务已断开"),
        Err(services::BUSY) => ("busy", "服务已达调用上限"),
        Err(_) => ("unknown", "结果未确认，请先用 /todos 核对"),
    };
    json!({"kind":"message","status":status,"text":message})
}
