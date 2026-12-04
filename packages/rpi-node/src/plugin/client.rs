//! Client-side LAN browsing and single-destination TCP transport.
use super::{service, wait_for_stdin_close, write_stdout, WorkerError};
use crate::{DiscoveryProvider, MdnsDiscoveryProvider, MDNS_SERVICE_TYPE};
use rpi_node_core::{PROTOCOL, VERSION};
use serde_json::json;
use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::watch,
    task::JoinSet,
    time::timeout,
};

pub(super) async fn browse(stop: &mut watch::Receiver<bool>) -> Result<(), WorkerError> {
    let provider = MdnsDiscoveryProvider::new()?;
    let observations = tokio::select! {
        _ = stop.changed() => return Ok(()),
        result = provider.discover(MDNS_SERVICE_TYPE) => result?,
    };
    let frame = json!({"type":"node_browse","protocol":PROTOCOL,"version":VERSION,"observations":observations});
    write_stdout(&format!("{frame}\n"), stop).await
}

const HANDSHAKE: Duration = Duration::from_secs(5);
const MAX_CONNECTIONS: usize = 64;

pub(super) async fn connect(stop: &mut watch::Receiver<bool>) -> Result<(), WorkerError> {
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        return Err("--node=connect requires a control pipe".into());
    }
    let host = std::env::var("RPI_NODE_CONNECT_HOST")?;
    let port = std::env::var("RPI_NODE_CONNECT_PORT")?.parse::<u16>()?;
    if port == 0 || !valid_host(&host) {
        return Err("invalid node connection target".into());
    }
    let token = tokio::select! {
        biased;
        _ = stop.changed() => return Ok(()),
        token = timeout(HANDSHAKE, service::read_handoff()) => token??,
    };
    let Some(token) = token else { return Ok(()) };
    let target = Arc::new((host, port, token.trim_end().to_owned()));
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let frame = json!({"type":"node_connect","protocol":PROTOCOL,"version":VERSION,"port":listener.local_addr()?.port()});
    write_stdout(&format!("{frame}\n"), stop).await?;
    tokio::select! {
        biased;
        _ = stop.changed() => Ok(()),
        eof = wait_for_stdin_close() => eof,
        result = accept(listener, target) => Ok(result?),
    }
}

fn valid_host(host: &str) -> bool {
    host.parse::<IpAddr>().is_ok()
        || (!host.is_empty()
            && host.len() <= 253
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')))
}

type Target = (String, u16, String);

async fn accept(listener: TcpListener, target: Arc<Target>) -> io::Result<()> {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            result = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                let (mut peer, _) = result?;
                let target = Arc::clone(&target);
                connections.spawn(async move {
                    if let Ok(Ok(mut remote)) = timeout(HANDSHAKE, handshake(&mut peer, &target)).await {
                        let _ = tokio::io::copy_bidirectional(&mut peer, &mut remote).await;
                    }
                });
            }
            _ = connections.join_next(), if !connections.is_empty() => {}
        }
    }
}

async fn handshake(peer: &mut TcpStream, (host, port, token): &Target) -> io::Result<TcpStream> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "invalid node proxy request",
        )
    };
    if peer.read_u8().await? != 5 || !read_bytes(peer).await?.contains(&2) {
        peer.write_all(&[5, 255]).await?;
        return Err(invalid());
    }
    peer.write_all(&[5, 2]).await?;
    if peer.read_u8().await? != 1
        || read_bytes(peer).await? != b"work"
        || read_bytes(peer).await? != token.as_bytes()
    {
        peer.write_all(&[1, 1]).await?;
        return Err(invalid());
    }
    peer.write_all(&[1, 0]).await?;
    let mut request = [0; 4];
    peer.read_exact(&mut request).await?;
    let requested = match request {
        [5, 1, 0, 1] => Ipv4Addr::from(peer.read_u32().await?).to_string(),
        [5, 1, 0, 4] => Ipv6Addr::from(peer.read_u128().await?).to_string(),
        [5, 1, 0, 3] => String::from_utf8(read_bytes(peer).await?).map_err(|_| invalid())?,
        _ => return Err(invalid()),
    };
    let requested_port = peer.read_u16().await?;
    let remote = if requested.eq_ignore_ascii_case(host) && requested_port == *port {
        TcpStream::connect((host.as_str(), *port)).await
    } else {
        Err(invalid())
    };
    let status = match &remote {
        Ok(_) => 0,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => 2,
        Err(_) => 4,
    };
    peer.write_all(&[5, status, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    remote
}

async fn read_bytes(peer: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; usize::from(peer.read_u8().await?)];
    peer.read_exact(&mut bytes).await?;
    Ok(bytes)
}
