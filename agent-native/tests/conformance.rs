//! M1 conformance tests against a real socket.io 4.8.x server (the same
//! version deployed in production), driven over WebSocket exactly like
//! `agent/agent.js` connects.
//!
//! Covers the plan §4 gate, minus the live-VPS leg (which needs a server
//! URL + enrollment token; run manually — see M0-HANDOFF.md):
//!
//! * engine.io v4 OPEN handshake (sid, pingInterval, pingTimeout)
//! * namespace CONNECT with auth (object arrives intact server-side)
//! * auth rejection surfaces as a ConnectError carrying the server message
//! * JSON events both ways
//! * binary attachments both ways (45<n> packets + binary frames)
//! * server ping cycle survival (fast interval: 200ms)
//! * forced transport disconnect -> automatic reconnect -> re-hello
//! * namespace disconnect -> no auto-reconnect (socket.io semantics)

use std::process::{Child, Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

use screenlink_agent::transport::sio;
use screenlink_agent::transport::{Transport, TransportConfig, TransportEvent};

struct MockServer {
    child: Child,
    port: u16,
}

impl MockServer {
    fn start() -> MockServer {
        // Script location resolves node_modules from the repo root.
        let script = concat!(env!("CARGO_MANIFEST_DIR"), r"\tests\mock-server.mjs");
        let mut child = Command::new("node")
            .arg(script)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("node must be on PATH to run conformance tests");
        let ready = {
            let mut out = String::new();
            use std::io::Read;
            let mut stdout = child.stdout.take().expect("piped stdout");
            // Read until newline: `READY <port>`.
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            loop {
                let mut byte = [0u8; 1];
                match stdout.read(&mut byte) {
                    Ok(0) => panic!("mock server exited before READY"),
                    Ok(_) => {
                        out.push(byte[0].into());
                        if byte[0] == b'\n' {
                            break;
                        }
                    }
                    Err(e) => panic!("reading mock server stdout: {e}"),
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "mock server did not report READY"
                );
            }
            out
        };
        let port: u16 = ready
            .trim()
            .strip_prefix("READY ")
            .expect("READY line from mock server")
            .parse()
            .expect("port number");
        MockServer { child, port }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Await one transport event, with timeout and context for failures.
async fn next_event(t: &mut Transport, ctx: &str) -> TransportEvent {
    tokio::time::timeout(Duration::from_secs(10), t.next())
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for event: {ctx}"))
        .expect("transport still running")
}

fn auth(code: &str) -> Value {
    json!({
        "code": code,
        "info": {
            "name": "ConformanceBox",
            "kind": "native",
            "os": "Windows_NT 10.0.26100",
            "arch": "x64",
        },
    })
}

#[tokio::test]
async fn handshake_json_binary_ping_and_reconnect() {
    let server = MockServer::start();
    let mut cfg = TransportConfig::new(server.url(), auth("TEST01"));
    // Tighter than defaults so failures surface quickly.
    cfg.connect_timeout = Duration::from_secs(5);
    let mut t = Transport::spawn(cfg);

    // --- engine.io OPEN + namespace CONNECT with auth -------------------
    let ev = next_event(&mut t, "initial connect").await;
    let TransportEvent::Connected { sid } = ev else {
        panic!("expected Connected, got {ev:?}");
    };
    assert!(!sid.is_empty(), "server should provide a socket id");

    // agent:ready echoes the handshake auth: proves the auth object
    // survived the CONNECT packet byte-exactly.
    let ev = next_event(&mut t, "agent:ready").await;
    let TransportEvent::Event { name, payload, .. } = ev else {
        panic!("expected agent:ready, got {ev:?}")
    };
    assert_eq!(name, "agent:ready");
    assert_eq!(payload["authEcho"]["code"], "TEST01");
    assert_eq!(payload["authEcho"]["info"]["kind"], "native");

    // --- JSON round-trip -------------------------------------------------
    t.emit("hello", json!({"name": "ConformanceBox", "cpus": 8}))
        .await;
    let ev = next_event(&mut t, "echo:hello").await;
    let TransportEvent::Event { name, payload, .. } = ev else {
        panic!("expected echo:hello, got {ev:?}")
    };
    assert_eq!(name, "echo:hello");
    assert_eq!(payload["cpus"], 8);

    // --- server -> client binary attachment ------------------------------
    t.emit("srv-bin", json!({})).await;
    let ev = next_event(&mut t, "srv:bin").await;
    let TransportEvent::Event {
        name,
        payload,
        attachments,
    } = ev
    else {
        panic!("expected srv:bin, got {ev:?}")
    };
    assert_eq!(name, "srv:bin");
    assert_eq!(payload["marker"], "server-binary");
    assert_eq!(
        payload["blob"],
        sio::placeholder(0),
        "placeholder must stay in payload"
    );
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0], vec![0xde, 0xad, 0xbe, 0xef, 0x00, 0x42]);

    // --- client -> server binary attachment (echoed back) ----------------
    let blob: Vec<u8> = (0usize..1024).map(|i| (i * 7 + 3) as u8).collect();
    t.emit_binary(
        "bin",
        json!({ "blob": sio::placeholder(0), "note": "roundtrip" }),
        vec![blob],
    )
    .await;
    let ev = next_event(&mut t, "echo:bin").await;
    let TransportEvent::Event {
        name,
        payload,
        attachments,
    } = ev
    else {
        panic!("expected echo:bin, got {ev:?}")
    };
    assert_eq!(name, "echo:bin");
    assert_eq!(payload["size"], 1024);
    assert_eq!(payload["firstByte"], 3);
    assert_eq!(
        attachments.len(),
        1,
        "echoed blob must come back as an attachment"
    );
    assert_eq!(attachments[0].len(), 1024);
    assert_eq!(attachments[0][0], 3);
    assert_eq!(attachments[0][1023], (1023 * 7 + 3) as u8);

    // --- ping cycle survival ----------------------------------------------
    // Mock interval is 200ms; surviving 2s means ~10 completed cycles.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(t.is_connected(), "connection must survive the ping cycle");
    // Still functional afterwards.
    t.emit("hello", json!({"after": "pings"})).await;
    let ev = next_event(&mut t, "echo:hello after pings").await;
    let TransportEvent::Event { name, payload, .. } = ev else {
        panic!("expected echo:hello, got {ev:?}")
    };
    assert_eq!(name, "echo:hello");
    assert_eq!(payload["after"], "pings");

    // --- forced disconnect -> automatic reconnect --------------------------
    t.emit("kill", json!({})).await;
    let ev = next_event(&mut t, "disconnect after kill").await;
    let TransportEvent::Disconnected { reason } = ev else {
        panic!("expected Disconnected after kill, got {ev:?}")
    };
    // Reconnect must happen (initial backoff ~1.5s +/- jitter).
    let ev = next_event(&mut t, "reconnect").await;
    assert!(
        matches!(ev, TransportEvent::Connected { .. }),
        "expected reconnect after transport loss, got {ev:?} (reason was {reason})"
    );
    // The mock (like the real server) re-emits agent:ready on the fresh
    // connection; consume it before the round-trip check.
    let ev = next_event(&mut t, "agent:ready after reconnect").await;
    assert!(
        matches!(ev, TransportEvent::Event { ref name, .. } if name == "agent:ready"),
        "got {ev:?}"
    );
    // The reconnected socket still round-trips (fresh session, new hello).
    t.emit("hello", json!({"round": 2})).await;
    let ev = next_event(&mut t, "echo after reconnect").await;
    let TransportEvent::Event { name, payload, .. } = ev else {
        panic!("expected echo:hello, got {ev:?}")
    };
    assert_eq!(name, "echo:hello");
    assert_eq!(payload["round"], 2);

    // --- set_auth applies to the NEXT handshake ----------------------------
    // agent.js swaps `socket.auth` after agent:registered (token set, enroll
    // token removed) so a reconnect never re-redeems a consumed token. The
    // transport must honor that on reconnect.
    let mut swapped = auth("TEST01");
    swapped["token"] = json!("device-token-from-registration");
    swapped.as_object_mut().unwrap().remove("enrollToken");
    t.set_auth(swapped).await;
    t.emit("kill", json!({})).await;
    let ev = next_event(&mut t, "disconnect after auth swap").await;
    assert!(
        matches!(ev, TransportEvent::Disconnected { .. }),
        "got {ev:?}"
    );
    let ev = next_event(&mut t, "reconnect after auth swap").await;
    assert!(matches!(ev, TransportEvent::Connected { .. }), "got {ev:?}");
    let ev = next_event(&mut t, "agent:ready after auth swap").await;
    let TransportEvent::Event { name, payload, .. } = ev else {
        panic!("expected agent:ready, got {ev:?}")
    };
    assert_eq!(name, "agent:ready");
    assert_eq!(
        payload["authEcho"]["token"], "device-token-from-registration",
        "reconnect must use the swapped auth"
    );
    assert!(
        payload["authEcho"].get("enrollToken").is_none(),
        "swapped auth must not carry an enroll token"
    );

    t.shutdown().await;
}

#[tokio::test]
async fn auth_rejection_surfaces_as_connect_error() {
    let server = MockServer::start();
    let mut cfg = TransportConfig::new(server.url(), json!({ "reject": true }));
    cfg.connect_timeout = Duration::from_secs(5);
    let mut t = Transport::spawn(cfg);

    let ev = next_event(&mut t, "connect error").await;
    let TransportEvent::ConnectError { message } = ev else {
        panic!("expected ConnectError, got {ev:?}")
    };
    assert!(
        message.contains("mock rejection for test"),
        "server's rejection message must reach the caller: {message}"
    );

    // The supervisor keeps retrying (agent.js reconnects on connect_error);
    // prove it by waiting for a second, also-failing attempt.
    let ev = next_event(&mut t, "second connect error").await;
    assert!(
        matches!(ev, TransportEvent::ConnectError { .. }),
        "expected a second ConnectError, got {ev:?}"
    );

    t.shutdown().await;
}

#[tokio::test]
async fn namespace_disconnect_stops_reconnection() {
    let server = MockServer::start();
    let mut cfg = TransportConfig::new(server.url(), auth("NSOFF"));
    cfg.connect_timeout = Duration::from_secs(5);
    let mut t = Transport::spawn(cfg);

    let ev = next_event(&mut t, "connect").await;
    assert!(matches!(ev, TransportEvent::Connected { .. }), "got {ev:?}");

    // Consume the connect-time agent:ready before driving the
    // namespace-disconnect path.
    let ev = next_event(&mut t, "agent:ready").await;
    assert!(
        matches!(ev, TransportEvent::Event { ref name, .. } if name == "agent:ready"),
        "got {ev:?}"
    );

    // Server-side socket.disconnect() sends `41/agent`: socket.io does not
    // auto-reconnect after that, and neither do we.
    t.emit("ns-disconnect", json!({})).await;
    let ev = next_event(&mut t, "namespace disconnect").await;
    let TransportEvent::Disconnected { reason } = ev else {
        panic!("expected Disconnected, got {ev:?}")
    };
    assert_eq!(reason, "io server disconnect");

    // The supervisor exits: the event channel closes.
    let closed = tokio::time::timeout(Duration::from_secs(5), t.next())
        .await
        .expect("supervisor should exit after namespace disconnect")
        .is_none();
    assert!(closed, "no further events after namespace disconnect");

    t.shutdown().await;
}
