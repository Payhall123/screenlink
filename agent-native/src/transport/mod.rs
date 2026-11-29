//! Transport: engine.io v4 / socket.io v5 client over WebSocket, with
//! reconnection. This is milestone M1 of the native agent rewrite.
//!
//! The public surface mirrors what `agent/agent.js` gets from
//! socket.io-client, narrowed to what the agent actually uses:
//!
//! * connect to `${SERVER}/agent` with an auth object
//! * receive events (JSON, with binary attachments)
//! * emit events (JSON, with binary attachments)
//! * automatic reconnection with backoff 1500ms -> 8s (socket.io defaults)
//! * engine.io v4 server-initiated ping cycle
//!
//! Deliberately omitted: polling transport, ACK packet types (the agent
//! never uses socket.io acknowledgements — verified in `agent/agent.js`),
//! multiple namespaces (only `/agent` is used).

pub mod engine;
pub mod sio;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::Uri;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

use engine::EnginePacket;
use sio::{SioPacket, AGENT_NS};

/// Default `--server` when nothing is configured (matches agent.js).
pub const DEFAULT_SERVER: &str = "http://localhost:3000";

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Knobs for the transport. Defaults mirror `agent/agent.js`:
/// `io(..., { reconnectionDelay: 1500, reconnectionDelayMax: 8000, timeout: 15000 })`.
#[derive(Debug, Clone)]
pub struct TransportConfig {
    /// Base URL, e.g. `https://screenlink.diveru.ink` or `http://localhost:3000`.
    pub server: String,
    /// socket.io namespace. Always `/agent` for this protocol.
    pub namespace: String,
    /// The socket.io `auth` object sent in the namespace CONNECT packet.
    pub auth: Value,
    /// Skip TLS certificate verification (`--insecure`).
    pub insecure: bool,
    /// Time allowed for TCP + TLS + engine.io OPEN + namespace connect.
    pub connect_timeout: Duration,
    pub initial_reconnect_delay: Duration,
    pub max_reconnect_delay: Duration,
    /// Fraction the delay is jittered by (socket.io default 0.5).
    pub randomization_factor: f64,
}

impl TransportConfig {
    pub fn new(server: impl Into<String>, auth: Value) -> Self {
        Self {
            server: server.into(),
            namespace: AGENT_NS.to_string(),
            auth,
            insecure: false,
            connect_timeout: Duration::from_secs(15),
            initial_reconnect_delay: Duration::from_millis(1500),
            max_reconnect_delay: Duration::from_secs(8),
            randomization_factor: 0.5,
        }
    }
}

/// What the supervisor reports to the agent layer.
#[derive(Debug)]
pub enum TransportEvent {
    /// The namespace CONNECT was acknowledged (first connect or reconnect).
    /// `agent.js` re-emits `hello` every time this fires.
    Connected { sid: String },
    /// The connect attempt failed: network error, timeout, or the server
    /// rejected the handshake (`44/agent,{...}`). Mirrors socket.io
    /// `connect_error`; `main` decides whether it is fatal.
    ConnectError { message: String },
    /// An established connection was lost. The supervisor will keep
    /// reconnecting (unless this came from a server namespace disconnect).
    Disconnected { reason: String },
    /// A socket.io event; `attachments` holds the decoded binary payloads
    /// for `45<n>` packets (payload keeps its `_placeholder` markers).
    Event {
        name: String,
        payload: Value,
        attachments: Vec<Vec<u8>>,
    },
}

/// Commands the agent layer sends into the transport.
#[derive(Debug)]
pub enum TransportCommand {
    Emit {
        name: String,
        payload: Value,
    },
    EmitBinary {
        name: String,
        payload: Value,
        attachments: Vec<Vec<u8>>,
    },
    /// Replace the handshake auth object. agent.js mutates `socket.auth` in
    /// place after `agent:registered` / `agent:ready` (set token, drop the
    /// consumed enroll token) so reconnects authenticate with the device
    /// token; takes effect on the next connect attempt.
    SetAuth {
        auth: Value,
    },
    Shutdown,
}

/// Handle to the running transport supervisor task.
pub struct Transport {
    cmd_tx: mpsc::Sender<TransportCommand>,
    events: mpsc::Receiver<TransportEvent>,
    connected: Arc<AtomicBool>,
    frame_busy: Arc<AtomicBool>,
    frame_ms: Arc<AtomicU32>,
    task: JoinHandle<()>,
}

impl Transport {
    /// Spawn the supervisor. It keeps connecting/reconnecting until
    /// [`Transport::shutdown`] is called or every handle is dropped.
    pub fn spawn(cfg: TransportConfig) -> Transport {
        let (cmd_tx, cmd_rx) = mpsc::channel(256);
        let (ev_tx, events) = mpsc::channel(1024);
        let connected = Arc::new(AtomicBool::new(false));
        let frame_busy = Arc::new(AtomicBool::new(false));
        let frame_ms = Arc::new(AtomicU32::new(0));
        let task = tokio::spawn(supervise(
            cfg,
            cmd_rx,
            ev_tx,
            Arc::clone(&connected),
            Arc::clone(&frame_busy),
            Arc::clone(&frame_ms),
        ));
        Transport {
            cmd_tx,
            events,
            connected,
            frame_busy,
            frame_ms,
            task,
        }
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    /// Emit a JSON event. Queued while disconnected; drained on reconnect
    /// (fresh commands only — see `supervise`).
    pub async fn emit(&self, name: impl Into<String>, payload: Value) {
        let _ = self
            .cmd_tx
            .send(TransportCommand::Emit {
                name: name.into(),
                payload,
            })
            .await;
    }

    /// Emit an event carrying binary attachments. `payload` must reference
    /// them via [`sio::placeholder`] markers.
    pub async fn emit_binary(
        &self,
        name: impl Into<String>,
        payload: Value,
        attachments: Vec<Vec<u8>>,
    ) {
        let _ = self
            .cmd_tx
            .send(TransportCommand::EmitBinary {
                name: name.into(),
                payload,
                attachments,
            })
            .await;
    }

    /// Replace the handshake auth object (the Rust analogue of agent.js
    /// assigning into `socket.auth` after registration). The next connect
    /// attempt uses the new value.
    pub async fn set_auth(&self, auth: Value) {
        let _ = self.cmd_tx.send(TransportCommand::SetAuth { auth }).await;
    }

    /// Await the next transport event. `None` once the supervisor exits.
    pub async fn next(&mut self) -> Option<TransportEvent> {
        self.events.recv().await
    }

    /// Stop reconnecting and end the supervisor task.
    pub async fn shutdown(self) {
        let _ = self.cmd_tx.send(TransportCommand::Shutdown).await;
        let _ = self.task.await;
    }

    /// A cloneable sender for background tasks (capture loop, consent prompt)
    /// that must emit without owning the transport.
    pub fn handle(&self) -> TransportHandle {
        TransportHandle {
            cmd_tx: self.cmd_tx.clone(),
            connected: Arc::clone(&self.connected),
            frame_busy: Arc::clone(&self.frame_busy),
            frame_ms: Arc::clone(&self.frame_ms),
        }
    }
}

/// Cloneable transport sender. Commands are queued into the supervisor; a
/// disconnected transport drops them (see `supervise`), so callers gate on
/// [`TransportHandle::is_connected`] for high-rate streams.
#[derive(Clone)]
pub struct TransportHandle {
    cmd_tx: mpsc::Sender<TransportCommand>,
    connected: Arc<AtomicBool>,
    frame_busy: Arc<AtomicBool>,
    frame_ms: Arc<AtomicU32>,
}

impl TransportHandle {
    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    /// True while a screen frame is still waiting to go out. The capture loop
    /// uses this to skip encoding frames nobody would ever see, which keeps the
    /// endpoint's CPU free while the link is saturated.
    pub fn frame_pending(&self) -> bool {
        self.frame_busy.load(Ordering::Relaxed)
    }

    /// How long the last screen frame took to go out. The capture loop uses it
    /// to trade resolution for latency on a saturated link instead of letting
    /// the viewer fall seconds behind.
    pub fn frame_send_ms(&self) -> u32 {
        self.frame_ms.load(Ordering::Relaxed)
    }

    pub async fn emit(&self, name: impl Into<String>, payload: Value) {
        let _ = self
            .cmd_tx
            .send(TransportCommand::Emit {
                name: name.into(),
                payload,
            })
            .await;
    }

    pub async fn emit_binary(
        &self,
        name: impl Into<String>,
        payload: Value,
        attachments: Vec<Vec<u8>>,
    ) {
        let _ = self
            .cmd_tx
            .send(TransportCommand::EmitBinary {
                name: name.into(),
                payload,
                attachments,
            })
            .await;
    }

    /// Emit a binary event only if the transport queue has room. Returns
    /// `false` when the frame was dropped because the supervisor is still
    /// flushing to a slow link — a viewer that cannot keep up is better served
    /// by skipping stale frames than by queueing tens of megabytes. Non-frame
    /// events keep using the awaiting [`Self::emit`] / [`Self::emit_binary`].
    pub fn try_emit_binary(
        &self,
        name: impl Into<String>,
        payload: Value,
        attachments: Vec<Vec<u8>>,
    ) -> bool {
        let name = name.into();
        let is_frame = name == "frame";
        let queued = self
            .cmd_tx
            .try_send(TransportCommand::EmitBinary {
                name,
                payload,
                attachments,
            })
            .is_ok();
        if queued && is_frame {
            self.frame_busy.store(true, Ordering::Relaxed);
        }
        queued
    }

    pub async fn set_auth(&self, auth: Value) {
        let _ = self.cmd_tx.send(TransportCommand::SetAuth { auth }).await;
    }
}

/* ------------------------------------------------------------------ */
/* Supervisor                                                          */
/* ------------------------------------------------------------------ */

async fn supervise(
    mut cfg: TransportConfig,
    mut cmd_rx: mpsc::Receiver<TransportCommand>,
    ev_tx: mpsc::Sender<TransportEvent>,
    connected: Arc<AtomicBool>,
    frame_busy: Arc<AtomicBool>,
    frame_ms: Arc<AtomicU32>,
) {
    let mut backoff = Backoff::new(&cfg);
    loop {
        frame_busy.store(false, Ordering::Relaxed);
        match connect_and_auth(&cfg).await {
            Ok((ws, open, sid)) => {
                connected.store(true, Ordering::Relaxed);
                backoff.reset();
                // Drop emits queued while offline *before* announcing the new
                // connection: they were emitted against a connection that no
                // longer exists. (socket.io buffers packets, but every emit in
                // agent.js is guarded by connection state or idempotent, so
                // dropping stale ones is the safer contract here.) A SetAuth
                // queued meanwhile is applied, not dropped — auth changes are
                // never stale. This must run before `Connected` is sent, or the
                // handler's first emit (hello) can be drained as if stale.
                while let Ok(cmd) = cmd_rx.try_recv() {
                    if let TransportCommand::SetAuth { auth } = cmd {
                        cfg.auth = auth;
                    }
                }
                let _ = ev_tx.send(TransportEvent::Connected { sid }).await;
                let outcome = session(
                    ws,
                    &open,
                    &mut cfg.auth,
                    &mut cmd_rx,
                    &ev_tx,
                    Arc::clone(&frame_busy),
                    Arc::clone(&frame_ms),
                )
                .await;
                connected.store(false, Ordering::Relaxed);
                match outcome {
                    Outcome::Shutdown => break,
                    Outcome::ServerDisconnected(reason) => {
                        // Namespace-level DISCONNECT from the server: socket.io
                        // does not auto-reconnect after this.
                        let _ = ev_tx.send(TransportEvent::Disconnected { reason }).await;
                        break;
                    }
                    Outcome::Lost(reason) => {
                        let _ = ev_tx.send(TransportEvent::Disconnected { reason }).await;
                    }
                }
            }
            Err(msg) => {
                // Handshake-phase failure of any kind surfaces as
                // connect_error, exactly like socket.io-client.
                let _ = ev_tx
                    .send(TransportEvent::ConnectError { message: msg })
                    .await;
            }
        }
        // Fixed stop between attempts even after errors, so a dead server
        // cannot spin the CPU (socket.io retries with backoff too). Shutdown
        // must be honored here too — otherwise a client that never gets a
        // successful connect (e.g. auth always rejected) could never stop.
        tokio::select! {
            _ = tokio::time::sleep(backoff.next()) => {}
            cmd = cmd_rx.recv() => match cmd {
                None | Some(TransportCommand::Shutdown) => break,
                // Auth changes are applied even while offline; they take
                // effect on the next connect attempt.
                Some(TransportCommand::SetAuth { auth }) => cfg.auth = auth,
                // Emits queued while offline are dropped here as well (they
                // are drained again at session start).
                Some(_) => {}
            }
        }
    }
}

enum Outcome {
    Shutdown,
    /// Server sent `41/agent` — no auto-reconnect (socket.io semantics).
    ServerDisconnected(String),
    /// Transport-level loss — reconnect.
    Lost(String),
}

/// Send one socket.io packet as an engine.io MESSAGE: wire form is
/// `"4" + <sio packet>` where the sio packet already starts with its own
/// type char (`0`, `2`, `5`, ...). Binary attachment frames follow
/// separately.
async fn send_sio(
    ws: &mut Ws,
    packet: &SioPacket,
) -> Result<(), tokio_tungstenite::tungstenite::Error> {
    ws.send(Message::text(format!("4{}", packet.encode())))
        .await
}

/* ------------------------------------------------------------------ */
/* Connect                                                             */
/* ------------------------------------------------------------------ */

/// One connect attempt: WebSocket + engine.io OPEN + namespace CONNECT
/// with auth, bounded by the configured connect timeout.
async fn connect_and_auth(
    cfg: &TransportConfig,
) -> Result<(Ws, engine::OpenPacket, String), String> {
    let url = build_ws_url(&cfg.server)?;
    let request = url
        .as_str()
        .into_client_request()
        .map_err(|e| format!("bad server URL: {e}"))?;
    let connector = if cfg.insecure {
        Some(Connector::Rustls(insecure_client_config()))
    } else {
        None
    };

    let connect = tokio_tungstenite::connect_async_tls_with_config(request, None, false, connector);
    let (mut ws, _resp) = tokio::time::timeout(cfg.connect_timeout, connect)
        .await
        .map_err(|_| "connect timeout".to_string())?
        .map_err(|e| format!("connection failed: {e}"))?;

    // engine.io OPEN arrives as the first text frame.
    let open = match ws.next().await {
        Some(Ok(Message::Text(t))) => match EnginePacket::decode(t.as_str()) {
            Ok(EnginePacket::Open(open)) => open,
            other => return Err(format!("unexpected first packet: {other:?}")),
        },
        Some(Ok(other)) => return Err(format!("unexpected first frame: {other:?}")),
        Some(Err(e)) => return Err(format!("handshake read failed: {e}")),
        None => return Err("connection closed before OPEN".to_string()),
    };

    // socket.io namespace CONNECT carrying the auth object.
    let connect = SioPacket::Connect {
        ns: cfg.namespace.clone(),
        payload: Some(serde_json::to_string(&cfg.auth).expect("auth serializes")),
    };
    send_sio(&mut ws, &connect)
        .await
        .map_err(|e| format!("send CONNECT failed: {e}"))?;

    // The server answers `40/agent,{...}` on success or `44/agent,{...}` on
    // rejection (auth middleware `next(new Error(...))`). Pings may interleave.
    loop {
        let text = match ws.next().await {
            Some(Ok(Message::Text(t))) => t,
            Some(Ok(other)) => return Err(format!("expected CONNECT ack, got frame {other:?}")),
            Some(Err(e)) => return Err(format!("handshake read failed: {e}")),
            None => return Err("connection closed during handshake".to_string()),
        };
        match EnginePacket::decode(text.as_str())
            .map_err(|e| format!("bad handshake packet: {e}"))?
        {
            EnginePacket::Ping => {
                ws.send(Message::text(EnginePacket::Pong.encode()))
                    .await
                    .map_err(|e| format!("pong failed: {e}"))?;
            }
            EnginePacket::Message(sio) => match SioPacket::decode(&sio) {
                Ok(SioPacket::Connect { ns, payload }) => {
                    if ns != cfg.namespace {
                        return Err(format!("server connected unexpected namespace {ns:?}"));
                    }
                    let sid = payload
                        .and_then(|p| serde_json::from_str::<Value>(&p).ok())
                        .and_then(|v| v.get("sid").and_then(Value::as_str).map(str::to_string))
                        .unwrap_or_default();
                    return Ok((ws, open, sid));
                }
                Ok(SioPacket::ConnectError { data, .. }) => {
                    return Err(format!(
                        "handshake rejected: {}",
                        data.get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("unauthorized")
                    ))
                }
                other => return Err(format!("expected CONNECT ack, got {other:?}")),
            },
            EnginePacket::Close => return Err("transport closed during handshake".to_string()),
            EnginePacket::Open(_) | EnginePacket::Pong => continue,
        }
    }
}

/// `http(s)://host[:port]` -> `ws(s)://host[:port]/socket.io/?EIO=4&transport=websocket`.
///
/// Like socket.io-client, only the origin is honored; any path in the server
/// URL is dropped (the engine.io path is always `/socket.io/`). A bare
/// `host:port` is treated as http, matching the agent.js default form.
pub fn build_ws_url(server: &str) -> Result<String, String> {
    // Scheme split first, then agent.js's single-trailing-slash strip.
    let raw = server.trim();
    let (scheme, rest_full) = match raw.split_once("://") {
        Some((sc, r)) => (sc, r),
        None => ("http", raw),
    };
    let rest = rest_full.strip_suffix('/').unwrap_or(rest_full);
    if rest.is_empty() {
        return Err(format!("no host in server URL {server:?}"));
    }
    let ws_scheme = match scheme {
        "https" | "wss" => "wss",
        "http" | "ws" => "ws",
        other => return Err(format!("unsupported scheme {other:?} in {server:?}")),
    };
    // Validate origin via the URI parser tungstenite itself uses.
    let uri: Uri = format!("{ws_scheme}://{rest}")
        .parse()
        .map_err(|_| format!("invalid server URL {server:?}"))?;
    let host = uri
        .host()
        .ok_or_else(|| format!("no host in server URL {server:?}"))?;
    let host_port = match uri.port_u16() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    };
    Ok(format!(
        "{ws_scheme}://{host_port}/socket.io/?EIO=4&transport=websocket"
    ))
}

/* ------------------------------------------------------------------ */
/* Session loop                                                        */
/* ------------------------------------------------------------------ */

/// Drive an established connection until it drops or shuts down. `auth` is
/// the live handshake object: a `SetAuth` command rewrites it so the next
/// reconnect authenticates with the updated credentials.
async fn session(
    ws: Ws,
    open: &engine::OpenPacket,
    auth: &mut Value,
    cmd_rx: &mut mpsc::Receiver<TransportCommand>,
    ev_tx: &mpsc::Sender<TransportEvent>,
    frame_busy: Arc<AtomicBool>,
    frame_ms: Arc<AtomicU32>,
) -> Outcome {
    let ping_budget = Duration::from_millis(open.ping_interval_ms + open.ping_timeout_ms);
    let mut watchdog = tokio::time::interval(Duration::from_secs(1));
    watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_activity = tokio::time::Instant::now();

    // Writes are decoupled from reads. Screen frames are large; if a frame
    // were written inline in the select loop a congested uplink would stall
    // the loop, engine.io pings would go unanswered, and the server would drop
    // the agent (the viewer freezes for seconds and then reconnects). Control
    // packets go through `ctl`, frames through a single slot that only ever
    // holds the newest frame.
    let (mut sink, mut incoming) = ws.split();
    let (ctl_tx, mut ctl_rx) = mpsc::unbounded_channel::<Message>();
    let frame_slot: Arc<Mutex<Option<(String, Vec<u8>)>>> = Arc::new(Mutex::new(None));

    let writer = {
        let frame_slot = Arc::clone(&frame_slot);
        let frame_busy = Arc::clone(&frame_busy);
        let frame_ms = Arc::clone(&frame_ms);
        async move {
            let mut tick = tokio::time::interval(Duration::from_millis(5));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    biased;
                    msg = ctl_rx.recv() => match msg {
                        Some(m) => {
                            if let Err(e) = sink.send(m).await {
                                return Err(format!("send failed: {e}"));
                            }
                        }
                        None => return Ok(()),
                    },
                    _ = tick.tick() => {
                        let next = frame_slot
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .take();
                        if let Some((text, bytes)) = next {
                            // Cleared before the send so the capture loop can
                            // start on the next frame while this one is in
                            // flight; the slot keeps only the newest.
                            frame_busy.store(false, Ordering::Relaxed);
                            let started = tokio::time::Instant::now();
                            let sent = tokio::time::timeout(Duration::from_secs(30), async {
                                sink.send(Message::text(text)).await?;
                                sink.send(Message::binary(bytes)).await
                            })
                            .await;
                            frame_ms.store(
                                started.elapsed().as_millis().min(u32::MAX as u128) as u32,
                                Ordering::Relaxed,
                            );
                            match sent {
                                Ok(Ok(())) => {}
                                Ok(Err(e)) => return Err(format!("send failed: {e}")),
                                // A wedged TCP window never clears on its own;
                                // reconnect instead of freezing the viewer.
                                Err(_) => return Err("send timed out".to_string()),
                            }
                        }
                    }
                }
            }
        }
    };
    tokio::pin!(writer);
    // A BINARY_EVENT being assembled: payload is complete once all of its
    // attachment frames have arrived.
    let mut pending: Option<(String, Value, u8, Vec<Vec<u8>>)> = None;

    loop {
        tokio::select! {
            biased;

            // Any writer failure means this connection is unusable.
            res = &mut writer => {
                return Outcome::Lost(res.err().unwrap_or_else(|| "writer stopped".to_string()));
            }

            cmd = cmd_rx.recv() => match cmd {
                None | Some(TransportCommand::Shutdown) => {
                    let _ = ctl_tx.send(Message::Close(None));
                    return Outcome::Shutdown;
                }
                Some(TransportCommand::SetAuth { auth: new_auth }) => {
                    // Applied in place; the current connection is unaffected
                    // (agent.js mutates socket.auth the same way).
                    *auth = new_auth;
                }
                Some(TransportCommand::Emit { name, payload }) => {
                    let p = SioPacket::Event { ns: AGENT_NS.into(), name, payload };
                    let _ = ctl_tx.send(Message::text(format!("4{}", p.encode())));
                }
                Some(TransportCommand::EmitBinary { name, payload, attachments }) => {
                    if name == "frame" && attachments.len() == 1 {
                        // Latest-frame-wins: overwriting the slot drops a stale
                        // frame instead of queueing megabytes behind it.
                        let p = SioPacket::BinaryEvent {
                            ns: AGENT_NS.into(),
                            name,
                            payload,
                            attachment_count: 1,
                        };
                        let mut slot = frame_slot.lock().unwrap_or_else(|e| e.into_inner());
                        *slot = Some((format!("4{}", p.encode()), attachments.into_iter().next().unwrap_or_default()));
                    } else {
                        let count = attachments.len() as u8;
                        let p = SioPacket::BinaryEvent { ns: AGENT_NS.into(), name, payload, attachment_count: count };
                        let _ = ctl_tx.send(Message::text(format!("4{}", p.encode())));
                        for frame in attachments {
                            let _ = ctl_tx.send(Message::binary(frame));
                        }
                    }
                }
            },

            frame = incoming.next() => {
                last_activity = tokio::time::Instant::now();
                let msg = match frame {
                    None => return Outcome::Lost("connection closed".to_string()),
                    Some(Err(e)) => return Outcome::Lost(format!("read failed: {e}")),
                    Some(Ok(m)) => m,
                };
                match msg {
                    Message::Text(t) => {
                        let packet = match EnginePacket::decode(t.as_str()) {
                            Ok(p) => p,
                            Err(e) => {
                                // Malformed traffic is logged and skipped rather
                                // than fatal: a proxy injection glitch must not
                                // take the agent offline.
                                let _ = ev_tx.send(TransportEvent::ConnectError { message: format!("bad packet: {e}") }).await;
                                continue;
                            }
                        };
                        match packet {
                            EnginePacket::Ping => {
                                // Queued ahead of any pending frame, so a pong
                                // never waits behind a large screen update.
                                let _ = ctl_tx.send(Message::text(EnginePacket::Pong.encode()));
                            }
                            EnginePacket::Pong | EnginePacket::Open(_) => {}
                            EnginePacket::Close => {
                                // Server is closing the transport; drain the
                                // close frame and let the next read end the loop.
                                let _ = incoming.next().await;
                                return Outcome::Lost("transport closed by server".to_string());
                            }
                            EnginePacket::Message(sio) => match SioPacket::decode(&sio) {
                                Ok(SioPacket::Connect { .. }) => {}
                                Ok(SioPacket::Disconnect { .. }) => {
                                    return Outcome::ServerDisconnected("io server disconnect".to_string());
                                }
                                Ok(SioPacket::ConnectError { data, .. }) => {
                                    let _ = ev_tx.send(TransportEvent::ConnectError { message: data.to_string() }).await;
                                }
                                Ok(SioPacket::Event { name, payload, .. }) => {
                                    let _ = ev_tx.send(TransportEvent::Event { name, payload, attachments: Vec::new() }).await;
                                }
                                Ok(SioPacket::BinaryEvent { name, payload, attachment_count, .. }) => {
                                    pending = Some((name, payload, attachment_count, Vec::new()));
                                }
                                Err(e) => {
                                    let _ = ev_tx.send(TransportEvent::ConnectError { message: format!("bad socket.io packet: {e}") }).await;
                                }
                            },
                        }
                    }
                    Message::Binary(data) => {
                        let done = if let Some((_, _, count, attachments)) = pending.as_mut() {
                            attachments.push(data.as_ref().to_vec());
                            attachments.len() >= *count as usize
                        } else {
                            false
                        };
                        if done {
                            let (name, payload, _, attachments) = pending.take().expect("pending binary event");
                            let _ = ev_tx.send(TransportEvent::Event { name, payload, attachments }).await;
                        }
                    }
                    // WS-level keepalives are answered by tungstenite itself.
                    Message::Ping(_) | Message::Pong(_) => {}
                    Message::Close(_) => return Outcome::Lost("connection closed".to_string()),
                    Message::Frame(_) => {}
                }
            }

            _ = watchdog.tick() => {
                if last_activity.elapsed() > ping_budget + Duration::from_secs(2) {
                    // Half-open connection: the server stopped pinging well
                    // past its own interval + timeout. Reconnect.
                    return Outcome::Lost("ping timeout".to_string());
                }
            }
        }
    }
}

/* ------------------------------------------------------------------ */
/* Backoff                                                             */
/* ------------------------------------------------------------------ */

/// socket.io reconnection backoff: `min(initial * 2^attempt, max)`, jittered
/// by the randomization factor (backo2 semantics, default 0.5).
struct Backoff {
    initial: Duration,
    max: Duration,
    randomization: f64,
    attempts: u32,
    rng: u64,
}

impl Backoff {
    fn new(cfg: &TransportConfig) -> Self {
        Self {
            initial: cfg.initial_reconnect_delay,
            max: cfg.max_reconnect_delay,
            randomization: cfg.randomization_factor,
            attempts: 0,
            // Seeded from the clock: good enough for jitter.
            rng: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0x9E3779B97F4A7C15)
                ^ std::process::id() as u64,
        }
    }

    fn reset(&mut self) {
        self.attempts = 0;
    }

    fn next(&mut self) -> Duration {
        self.attempts += 1;
        let exp = self.attempts.min(10) as f64;
        let mut base = self.initial.as_millis() as f64 * 2f64.powf(exp);
        if base > self.max.as_millis() as f64 {
            base = self.max.as_millis() as f64;
        }
        let jitter = 1.0 + self.randomization * (2.0 * self.next_rand01() - 1.0);
        let ms = (base * jitter).clamp(1.0, self.max.as_millis() as f64 * 3.0) as u64;
        Duration::from_millis(ms)
    }

    /// xorshift64* -> [0,1).
    fn next_rand01(&mut self) -> f64 {
        if self.rng == 0 {
            self.rng = 0x9E3779B97F4A7C15;
        }
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        let r = x.wrapping_mul(0x2545F4914F6CDD1D);
        (r >> 11) as f64 / (1u64 << 53) as f64
    }
}

/* ------------------------------------------------------------------ */
/* TLS                                                                 */
/* ------------------------------------------------------------------ */

/// Client config that accepts any server certificate (`--insecure`).
/// Parity with agent.js `rejectUnauthorized: false`.
fn insecure_client_config() -> Arc<rustls::ClientConfig> {
    let config = rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyServerCert))
        .with_no_client_auth();
    Arc::new(config)
}

#[derive(Debug)]
struct AcceptAnyServerCert;

impl rustls::client::danger::ServerCertVerifier for AcceptAnyServerCert {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .mapping
            .iter()
            .map(|(scheme, _)| *scheme)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ws_url_building() {
        assert_eq!(
            build_ws_url("https://screenlink.diveru.ink").unwrap(),
            "wss://screenlink.diveru.ink/socket.io/?EIO=4&transport=websocket"
        );
        assert_eq!(
            build_ws_url("http://localhost:3000/").unwrap(),
            "ws://localhost:3000/socket.io/?EIO=4&transport=websocket"
        );
        assert_eq!(
            build_ws_url("localhost:3000").unwrap(),
            "ws://localhost:3000/socket.io/?EIO=4&transport=websocket"
        );
        assert_eq!(
            build_ws_url("https://host:8443/base").unwrap(),
            "wss://host:8443/socket.io/?EIO=4&transport=websocket"
        );
        assert!(build_ws_url("https://").is_err());
    }

    #[test]
    fn backoff_grows_and_caps() {
        let cfg = TransportConfig::new("http://x", serde_json::json!({}));
        let mut b = Backoff::new(&cfg);
        b.randomization = 0.0; // deterministic
        let mut seen = Vec::new();
        for _ in 0..8 {
            seen.push(b.next().as_millis());
        }
        assert_eq!(seen[0], 3000); // initial * 2^1
        assert_eq!(seen[1], 6000);
        assert_eq!(seen[2], 8000); // capped
        assert_eq!(seen[7], 8000);
    }

    #[test]
    fn backoff_stays_in_jitter_bounds() {
        let cfg = TransportConfig::new("http://x", serde_json::json!({}));
        let mut b = Backoff::new(&cfg);
        for _ in 0..50 {
            let d = b.next();
            assert!(d <= cfg.max_reconnect_delay * 3);
            assert!(d >= Duration::from_millis(1));
        }
    }
}
