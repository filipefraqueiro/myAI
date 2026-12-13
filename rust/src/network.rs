use std::{
    sync::{
        Arc,
        Mutex,
    },
    time::Duration,
    fs::{
        File,
    },
    path::{
        Path,
    },
    io::BufReader,
    collections::HashMap,
    pin::Pin,
};
use anyhow::{anyhow, bail, Context};
use futures::{SinkExt, StreamExt};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpListener, TcpStream},
    sync::{
        mpsc,
        Semaphore,
    },
    time::{sleep, timeout},
};
use tokio_util::codec::{Framed, LengthDelimitedCodec};
use tokio_util::bytes::Bytes;
use tokio_openssl::SslStream;
use openssl::ssl::{Ssl, SslAcceptor, SslConnector, SslFiletype, SslMethod};
use serde::{Deserialize, Serialize};
use rusqlite::Connection;

// mine
use crate::structs::{
    NodeMessage,
    NodesServer,
    NodeEntry,
    NodeRemote,
};
use crate::utils::{
    app_dir,
    out,
};
use crate::db;

const AUTH_OK: u8 = 1;
const AUTH_DENIED: u8 = 0;
const MAX_API_KEY_LEN: usize = 256;
const PROTOCOL_VERSION: u8 = 1;
const MAX_FRAME: usize = 1 << 20; // 1 MiB
// const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
// const BACKOFF_MIN: Duration = Duration::from_millis(500);
// const BACKOFF_MAX: Duration = Duration::from_secs(30);
const MAX_CONNECTIONS: usize = 100;

// #[derive(Serialize, Deserialize)]
// pub struct Request<'a> {
//     pub api_key: &'a str,
//     pub text: &'a str,
// }

// client -> server
#[derive(Serialize, Deserialize)]
pub enum Frame<'a> {
    Auth { api_key: &'a str }, // must be the first frame
    Msg { text: &'a str },
}

// server -> client
// #[derive(Serialize, Deserialize)]
// pub enum Reply {
//     AuthOk,
//     AuthDenied,
//     Text(String),
// }

pub fn encode<T: Serialize>(v: &T) -> anyhow::Result<bytes::Bytes> {
    Ok(bytes::Bytes::from(postcard::to_stdvec(v)?))
}

// NodeMessage must derive serde::{Serialize, Deserialize}.
// Wire format = variant order: only append new variants, never reorder.
fn codec() -> LengthDelimitedCodec {
    LengthDelimitedCodec::builder()
        .max_frame_length(MAX_FRAME)
        .new_codec()
}

fn load_clients_config() -> anyhow::Result<HashMap<String, NodeRemote>> {
    let file_path: &Path = &app_dir().join("nodes_remote.json");
    let file = File::open(file_path)
        .with_context(|| format!("opening {}", file_path.display()))?;
    let remote_nodes: HashMap<String, NodeRemote> = serde_json::from_reader(BufReader::new(file))
        .with_context(|| format!("parsing {}", file_path.display()))?;
    Ok(remote_nodes)
}

impl NodeMessage {
    /// Only text variants can go over the wire.
    fn to_wire(&self) -> Option<&str> {
        match self {
            NodeMessage::Input(t, _a) | NodeMessage::RemoteInput(t, _a) => Some(t),
            _ => None,
        }
    }
}

fn build_connector() -> anyhow::Result<SslConnector> {
    let file_path = app_dir().join("cert.pem");
    let mut b = SslConnector::builder(SslMethod::tls())?;
    b.set_ca_file(&file_path).with_context(|| format!("failed to load CA file {}", file_path.display()))?; // CA (or the self-signed cert) that signed the server cert
    // mTLS (only if the server requires client certs):
    // b.set_certificate_chain_file("client.pem")?;
    // b.set_private_key_file("client.key", SslFiletype::PEM)?;
    // b.check_private_key()?;
    Ok(b.build()) // verification stays ON (default)
}

pub async fn start_node_clients() -> anyhow::Result<HashMap<String, mpsc::Sender<NodeMessage>>> {
    let remote_nodes: HashMap<String, NodeRemote> = load_clients_config()?;

    let mut remote_node_senders = HashMap::new();
    let mut tasks = tokio::task::JoinSet::new();

    for (node_name, node_details) in remote_nodes {
        let (tx, mut rx) = mpsc::channel::<NodeMessage>(32);
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        
        let addr = format!("{}:{}", node_details.host, node_details.port);
        let addr_task = addr.clone();
        let api_key = node_details.api_key.clone();
        let node_name_task = node_name.clone();

        // Spawn the actual connection handler
        tokio::spawn(async move {
            if let Err(e) = handle_client_conn(
                &addr_task,
                &api_key,
                &node_name_task,
                &mut rx,
                &mut None,
                ready_tx,
            )
            .await
            {
                out(&node_name_task, "error", format!("{addr_task} {e:#}"));
            }
        });

        // Concurrent task waiting for this node's readiness
        tasks.spawn(async move {
            match ready_rx.await {
                Ok(Ok(())) => Ok((node_name, tx, addr)),
                Ok(Err(e)) => Err((node_name, addr, e)),
                Err(_) => Err((
                    node_name,
                    addr,
                    "Connection task exited before readiness".to_string(),
                )),
            }
        });
    }

    // Collect tasks as they finish
    while let Some(result) = tasks.join_next().await {
        match result {
            Ok(Ok((node_name, tx, addr))) => {
                out(&node_name, "info", format!("{addr} connected"));
                remote_node_senders.insert(node_name, tx);
            }
            Ok(Err((node_name, addr, error))) => {
                out(&node_name, "error", format!("{addr} {error}"));
            }
            Err(e) => {
                out("remote_nodes", "error", format!("Remote node initialization task failed: {e}"));
            }
        }
    }

    Ok(remote_node_senders)
}

async fn handle_client_conn(addr: &str, api_key: &str, node_name: &str, rx: &mut mpsc::Receiver<NodeMessage>, pending: &mut Option<NodeMessage>, ready_tx: tokio::sync::oneshot::Sender<Result<(), String>>) -> anyhow::Result<()> {
    // host part of "host:port", needed for certificate hostname verification
    let host = addr
        .rsplit_once(':')
        .map(|(h, _)| h.trim_start_matches('[').trim_end_matches(']'))
        .unwrap_or(addr);

    // TCP connection
    let stream = match timeout(Duration::from_secs(5), TcpStream::connect(addr)).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            let _ = ready_tx.send(Err(format!("TCP connection failed: {e}")));
            return Ok(());
        }
        Err(_) => {
            let _ = ready_tx.send(Err("TCP connection timeout".to_string()));
            return Ok(());
        }
    };

    stream.set_nodelay(true)?;

    // TLS
    let tls_result: anyhow::Result<SslStream<TcpStream>> = async {
        let connector = build_connector()?;
        let ssl = connector.configure()?.into_ssl(host)?; // sets SNI + hostname check
        let mut tls = SslStream::new(ssl, stream)?;
        timeout(TLS_HANDSHAKE_TIMEOUT, Pin::new(&mut tls).connect())
            .await
            .context("TLS handshake timeout")??;
        Ok(tls)
    }
    .await;

    let tls = match tls_result {
        Ok(t) => t,
        Err(e) => {
            let _ = ready_tx.send(Err(format!("TLS failed: {e:#}")));
            return Ok(());
        }
    };

    let mut framed = Framed::new(tls, codec());

    // Handshake: [PROTOCOL_VERSION][utf8 node name]
    let mut hello = Vec::with_capacity(1 + node_name.len());
    hello.push(PROTOCOL_VERSION);
    hello.extend_from_slice(node_name.as_bytes());

    if let Err(e) = framed.send(Bytes::from(hello)).await {
        let _ = ready_tx.send(Err(format!("Handshake send failed: {e}")));
        return Ok(());
    }
    let _ = ready_tx.send(Ok(()));

    // Flush a message left over from a previous failed connection
    if let Some(m) = pending.as_ref() {
        if let Some(text) = m.to_wire() {
            framed.send(Bytes::from(postcard::to_stdvec(text)?)).await?;
        } else {
            out(node_name, "assistant", format!("not sendable to a remote node: {m:?}"));
        }
        *pending = None;
    }

    // authentication
    framed.send(Bytes::copy_from_slice(api_key.as_bytes())).await?;

    let resp = framed.next().await.context("server closed during authentication")??;
    if resp.first() != Some(&AUTH_OK) {
        return Err(anyhow!("authentication rejected"));
    }

    // comunication loop
    loop {
        tokio::select! {
            incoming = framed.next() => {
                let Some(frame) = incoming else { return Ok(()) };
                let frame = frame?;
                let reply: String = postcard::from_bytes(&frame[..])?;
                out(node_name, "assistant", reply);
            }
            outgoing = rx.recv() => {
                let Some(m) = outgoing else { return Ok(()) };
                *pending = Some(m);
                match pending.as_ref().unwrap().to_wire() {
                    Some(text) => framed.send(Bytes::from(postcard::to_stdvec(&text)?)).await?,
                    None => out(node_name, "assistant", "not sendable to a remote node".to_string()),
                }
                *pending = None;
            }
        }
    }
}

fn load_server_config() -> anyhow::Result<NodesServer> {
    let file_path: &Path = &app_dir().join("server.json");
    let file = File::open(file_path)
        .with_context(|| format!("opening {}", file_path.display()))?;
    let server_config: NodesServer = serde_json::from_reader(BufReader::new(file))
        .with_context(|| format!("parsing {}", file_path.display()))?;
    Ok(server_config)
}

fn build_acceptor() -> anyhow::Result<SslAcceptor> {
    let mut acceptor = SslAcceptor::mozilla_intermediate_v5(SslMethod::tls())?;
    acceptor.set_private_key_file("cert.key", SslFiletype::PEM).context("cert.key")?;
    acceptor.set_certificate_chain_file("cert.pem").context("cert.pem")?;
    acceptor.check_private_key().context("key does not match certificate")?;
    Ok(acceptor.build())
}

pub async fn start_server(node_senders: HashMap<String, NodeEntry>, conn: Connection) -> anyhow::Result<()> {
    // TLS
    let acceptor = Arc::new(build_acceptor()?);
    let db = Arc::new(Mutex::new(conn));

    let server_config: NodesServer = load_server_config()?;
    let addr = format!("{}:{}", server_config.host, server_config.port);
    let listener = TcpListener::bind(&addr).await?;
    out("server", "debug", format!("Server started at {addr}"));

    let node_senders = Arc::new(node_senders);
    let semaphore = Arc::new(Semaphore::new(MAX_CONNECTIONS));

    loop {
        let (tcp, peer) = match listener.accept().await {
            Ok(v) => v,
            Err(e) => {
                out("server", "error", format!("accept failed: {e}"));
                sleep(Duration::from_millis(100)).await;
                continue;
            }
        };

        let permit = match semaphore.clone().try_acquire_owned() {
            Ok(p) => p,
            Err(_) => {
                out("server", "error", format!("Connection limit reached: {peer}"));
                continue; // tcp dropped here
            }
        };

        let _ = tcp.set_nodelay(true);
        let acceptor = acceptor.clone();
        let node_senders = node_senders.clone();
        let db = db.clone();

        tokio::spawn(async move {
            let _permit = permit;

            let res: anyhow::Result<()> = async {
                // TLS handshake is async and time-limited, inside the task
                let ssl = Ssl::new(acceptor.context())?;
                let mut tls = SslStream::new(ssl, tcp)?;
                timeout(TLS_HANDSHAKE_TIMEOUT, Pin::new(&mut tls).accept())
                    .await
                    .context("tls handshake timeout")??;

                handle_server_conn(tls, node_senders, db).await
            }
            .await;

            if let Err(e) = res {
                out("server", "error", format!("{peer}: dropped: {e:#}"));
            }
        });
    }
}

async fn handle_server_conn<S>(sock: S, node_senders: Arc<HashMap<String, NodeEntry>>, db: Arc<Mutex<Connection>>) -> anyhow::Result<()> where S: AsyncRead + AsyncWrite + Unpin {
    let mut framed = Framed::new(sock, codec());

    // Frame 1: [PROTOCOL_VERSION][utf8 node name]
    let hello = timeout(TLS_HANDSHAKE_TIMEOUT, framed.next())
        .await
        .context("handshake timeout")?
        .context("closed before handshake")??;

    let (&version, node_name) = hello.split_first().context("empty handshake")?;
    let node_name = std::str::from_utf8(node_name).context("node name not utf-8")?;

    out(node_name, "debug", format!("New connection for {node_name:#} version {version}"));

    if version != PROTOCOL_VERSION {
        bail!("unsupported protocol version: {version}");
    }

    // Frame 2: utf8 API key, verified once for this connection
    let auth = timeout(TLS_HANDSHAKE_TIMEOUT, framed.next())
        .await
        .context("authentication timeout")?
        .context("closed before authentication")??;

    if auth.is_empty() || auth.len() > MAX_API_KEY_LEN {
        bail!("invalid API key frame");
    }
    let api_key = std::str::from_utf8(&auth).context("api key not utf-8")?.to_owned();
    let agent = node_name.to_owned();

    let authorized = tokio::task::spawn_blocking(move || -> anyhow::Result<bool> {
        let conn = db.lock().map_err(|_| anyhow::anyhow!("db lock poisoned"))?;
        let Some(user_id) = db::verify_api_key(&conn, &api_key).map_err(|e| anyhow::anyhow!("{e}"))?
        else {
            return Ok(false); // unknown key
        };
        db::has_access(&conn, user_id, &agent).map_err(|e| anyhow::anyhow!("{e}"))
    })
    .await??;

    if !authorized {
        framed.send(Bytes::from_static(&[AUTH_DENIED])).await?;
        bail!("authentication failed for node {node_name}");
    }
    framed.send(Bytes::from_static(&[AUTH_OK])).await?;

    let node_entry = node_senders
        .get(node_name)
        .with_context(|| format!("unknown node: {node_name}"))?;

    let tx = node_entry.tx.clone();

    // One connection per node: the lock guard is held until this function returns
    let mut out_rx = node_entry
        .out_rx
        .clone()
        .try_lock_owned()
        .map_err(|_| anyhow::anyhow!("node {node_name} already has a connection"))?;

    loop {
        tokio::select! {
            incoming = framed.next() => {
                let Some(frame) = incoming else { break }; // client closed
                let frame = frame?;

                let msg: String = postcard::from_bytes(&frame[..])?;
                if msg.is_empty() {
                    continue;
                }
                if tx.send(NodeMessage::RemoteInput(msg, None)).await.is_err() {
                    break; // node loop ended
                }
            }
            outgoing = out_rx.recv() => {
                let Some(outgoing) = outgoing else { break }; // node loop ended
                framed.send(Bytes::from(postcard::to_stdvec(&outgoing)?)).await?;
            }
        }
    }

    out(node_name, "debug", "connection closed");
    Ok(())
}