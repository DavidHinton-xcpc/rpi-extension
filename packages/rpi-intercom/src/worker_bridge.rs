//! Per-child loopback transport for the worker-only extension entry point.
use rpi_plugin_sdk::{
    callbacks::free_string, guard_or, handles::ToolHandles, PluginApi, StableToolSchema, StbString,
    StbStringRef, StepHandle, StepResult, ToolPartialCb,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    path::PathBuf,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream as AsyncStream},
};
use uuid::Uuid;

pub const ENV: &str = "RPI_INTERCOM_WORKER_BRIDGE";
pub const TOOL: &str = "intercom_worker";
pub const MAX_CALLS: usize = 16;
const FRAME_LIMIT: usize = 24 * 1024;
const DEADLINE: Duration = Duration::from_secs(2);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    port: u16,
    secrets: [Uuid; 2],
}

impl Binding {
    fn identity(&self, challenge: &[u8; 16]) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"rpi-intercom/worker-server/v1");
        for secret in &self.secrets {
            hash.update(secret.as_bytes());
        }
        hash.update(challenge);
        hash.finalize().into()
    }
}

/// Operator-owned path. It is never taken from model arguments or project files.
pub fn library() -> Result<PathBuf, String> {
    let path = std::env::var_os("RPI_INTERCOM_WORKER_EXTENSION").map(PathBuf::from)
        .filter(|path| path.is_absolute()).ok_or("liveTools requires RPI_INTERCOM_WORKER_EXTENSION with the absolute trusted Intercom library path")?;
    let path = path
        .canonicalize()
        .map_err(|_| "worker extension library unavailable")?;
    if !path.is_file() || path.to_str().is_none() {
        return Err("expected a regular worker extension library with a UTF-8 path".into());
    }
    Ok(path)
}

pub struct Bridge {
    listener: TcpListener,
    binding: Binding,
}

impl Bridge {
    pub async fn open() -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| "cannot open worker bridge")?;
        let port = listener
            .local_addr()
            .map_err(|_| "worker bridge address unavailable")?
            .port();
        Ok(Self {
            listener,
            binding: Binding {
                port,
                secrets: [Uuid::new_v4(), Uuid::new_v4()],
            },
        })
    }

    pub fn environment(&self) -> Result<String, String> {
        serde_json::to_string(&self.binding)
            .map_err(|_| "cannot encode worker bridge binding".into())
    }

    pub async fn accept(&self) -> io::Result<AsyncStream> {
        self.listener.accept().await.map(|(stream, _)| stream)
    }

    pub async fn request(&self, stream: &mut AsyncStream) -> io::Result<Value> {
        tokio::time::timeout(DEADLINE, async {
            let mut challenge = [0; 16];
            stream.read_exact(&mut challenge).await?;
            stream.write_all(&self.binding.identity(&challenge)).await?;
            let mut supplied = [0; 32];
            stream.read_exact(&mut supplied).await?;
            let mut difference = 0;
            for (index, secret) in self.binding.secrets.iter().enumerate() {
                for (left, right) in secret.as_bytes().iter().zip(&supplied[index * 16..]) {
                    difference |= left ^ right;
                }
            }
            if difference != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "invalid worker binding",
                ));
            }
            let size = check_size(stream.read_u32().await? as usize)?;
            let mut bytes = vec![0; size];
            stream.read_exact(&mut bytes).await?;
            serde_json::from_slice(&bytes).map_err(io::Error::other)
        })
        .await
        .map_err(io::Error::other)?
    }

    pub async fn respond(mut stream: AsyncStream, result: Result<Value, String>) {
        let response = match result {
            Ok(data) => json!({"data": data}),
            Err(error) => json!({"error": error}),
        };
        if let Ok(bytes) = serde_json::to_vec(&response) {
            if check_size(bytes.len()).is_ok() {
                let _ = tokio::time::timeout(DEADLINE, async {
                    stream.write_u32(bytes.len() as u32).await?;
                    stream.write_all(&bytes).await
                })
                .await;
            }
        }
    }
}

fn check_size(size: usize) -> io::Result<usize> {
    if (1..=FRAME_LIMIT).contains(&size) {
        Ok(size)
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid worker bridge frame size",
        ))
    }
}

fn invoke(binding: &Binding, json: &str) -> io::Result<Value> {
    check_size(json.len())?;
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, binding.port);
    let mut stream = TcpStream::connect_timeout(&address.into(), DEADLINE)?;
    stream.set_read_timeout(Some(DEADLINE))?;
    stream.set_write_timeout(Some(DEADLINE))?;
    let challenge = Uuid::new_v4();
    stream.write_all(challenge.as_bytes())?;
    let mut proof = [0; 32];
    stream.read_exact(&mut proof)?;
    if proof != binding.identity(challenge.as_bytes()) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "invalid parent binding",
        ));
    }
    for secret in &binding.secrets {
        stream.write_all(secret.as_bytes())?;
    }
    stream.write_all(&(json.len() as u32).to_be_bytes())?;
    stream.write_all(json.as_bytes())?;
    let mut size = [0; 4];
    stream.read_exact(&mut size)?;
    let mut response = vec![0; check_size(u32::from_be_bytes(size) as usize)?];
    stream.read_exact(&mut response)?;
    serde_json::from_slice(&response).map_err(io::Error::other)
}

static CALLS: ToolHandles<Option<String>> = ToolHandles::new();

extern "C" fn execute(
    _: StbStringRef,
    params: StbString,
    free: Option<rpi_plugin_sdk::FreeStringFn>,
) -> StepHandle {
    guard_or(std::ptr::null_mut(), || {
        let args = rpi_plugin_sdk::stb_take!(params, free);
        CALLS.insert(Some(args))
    })
}

extern "C" fn poll(handle: StepHandle, _: Option<ToolPartialCb>, _: *mut c_void) -> StepResult {
    guard_or(StepResult::err(StbString::empty()), || {
        let error = |message: &str| StepResult::err(StbString::from_string(message.into()));
        let Some(item) = CALLS.get(handle) else {
            return error("invalid worker tool handle");
        };
        let Some(raw) = item.lock().take() else {
            return error("worker tool cancelled or finished");
        };
        let Some(binding) = std::env::var(ENV)
            .ok()
            .and_then(|v| serde_json::from_str::<Binding>(&v).ok())
        else {
            return error("worker bridge unavailable");
        };
        let Ok(mut args) = serde_json::from_str::<Value>(&raw) else {
            return error("invalid worker tool arguments");
        };
        // The host supplies invocation metadata. Only business arguments go to the parent.
        if args["__rpi"]["independentRun"] != false {
            return error("worker tool requires its native root run");
        }
        if let Some(map) = args.as_object_mut() {
            map.remove("__rpi");
        }
        let Ok(result) = invoke(&binding, &args.to_string()) else {
            return error("worker action unconfirmed; inspect state before repeating it");
        };
        if let Some(message) = result["error"].as_str() {
            return error(message);
        }
        let data = &result["data"];
        StepResult::done(StbString::from_string(
            json!({"content":[{"type":"text","text":data.to_string()}],"details":data}).to_string(),
        ))
    })
}

extern "C" fn cancel(handle: StepHandle) {
    if let Some(item) = CALLS.get(handle) {
        item.lock().take();
    }
}
extern "C" fn destroy(handle: StepHandle) {
    drop(CALLS.remove(handle));
}

pub fn register(api: &PluginApi) -> i32 {
    let Some(register) = api.register_tool else {
        return 1;
    };
    let schema = StableToolSchema {
        name: StbString::from_string(TOOL.into()),
        description: StbString::from_string("Use list for authorized peers, report_status for a silent runtime observation, message or question with to and text, reply with replyTo and text, report with status, subject and summary, clear to retire a report, or handoff with jobId and summary on request. Questions are asynchronous. Continue authorized work after the receipt. Never disclose secrets.".into()),
        parameters: StbString::from_string(json!({"type":"object","additionalProperties":false,"required":["kind"],"properties":{
            "kind":{"type":"string","enum":["list","message","question","reply","report","report_status","clear","handoff"]},
            "to":{"type":"string"}, "text":{"type":"string","maxLength":2000}, "replyTo":{"type":"string"},
            "status":{"type":"string","enum":["blocked","needs_decision","ready_for_review"]},
            "subject":{"type":"string","maxLength":60}, "summary":{"type":"string","maxLength":2000},
            "jobId":{"type":"string"}
        }}).to_string()),
    };
    register(&schema, execute, poll, cancel, destroy, free_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn authenticates_the_worker_and_parent_before_exchanging_data() {
        let bridge = Bridge::open().await.unwrap();
        let binding: Binding = serde_json::from_str(&bridge.environment().unwrap()).unwrap();
        let driver = async {
            let mut invalid = bridge.accept().await.unwrap();
            assert_eq!(
                bridge.request(&mut invalid).await.unwrap_err().kind(),
                io::ErrorKind::PermissionDenied
            );
            drop(invalid);
            let mut stream = bridge.accept().await.unwrap();
            assert_eq!(
                bridge.request(&mut stream).await.unwrap(),
                json!({"kind":"list"})
            );
            Bridge::respond(stream, Ok(json!({"peers":[]}))).await;
        };
        let peer = tokio::task::spawn_blocking(move || {
            let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, binding.port);
            let mut invalid = TcpStream::connect(address).unwrap();
            invalid.write_all(&[0; 16]).unwrap();
            invalid.read_exact(&mut [0; 32]).unwrap();
            invalid.write_all(&[0; 32]).unwrap();
            drop(invalid);
            invoke(&binding, r#"{"kind":"list"}"#).unwrap()
        });
        let (reply, ()) = tokio::join!(peer, driver);
        assert_eq!(reply.unwrap()["data"], json!({"peers":[]}));
    }
}
