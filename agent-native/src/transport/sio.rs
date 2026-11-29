//! socket.io v5 packet codec (namespace-aware).
//!
//! Rides inside engine.io MESSAGE packets. Packet types used by this client:
//!
//! | Type | Packet         | Wire form                        |
//! |------|----------------|----------------------------------|
//! | `0`  | CONNECT        | `40/ns,{"auth":...}` (client)    |
//! | `1`  | DISCONNECT     | `41/ns`                          |
//! | `2`  | EVENT          | `42/ns,["name",{...}]`            |
//! | `4`  | CONNECT_ERROR  | `44/ns,{"message":"..."}`        |
//! | `5`  | BINARY_EVENT  | `45<n>-/ns,["name",{...}]` + n binary frames |
//!
//! The ACK types (`3`, `6`) are intentionally absent: the Node agent never
//! uses socket.io ack callbacks, so the rewrite omits them too (plan §4).

use serde_json::Value;

/// Default namespace for the agent connection.
pub const AGENT_NS: &str = "/agent";

/// A socket.io packet decoded from an engine.io MESSAGE payload (i.e. the
/// string after the engine.io `4`).
#[derive(Debug, Clone, PartialEq)]
pub enum SioPacket {
    /// `40/ns,{...}` — namespace connect. The client carries the auth object
    /// in the payload; the server answers with `{"sid": ...}`.
    Connect { ns: String, payload: Option<String> },
    /// `41/ns` — namespace-level disconnect (server side).
    Disconnect { ns: String },
    /// `42/ns,["name",payload]` — event. Only single-payload events are used
    /// by this protocol (verified against `agent/agent.js`).
    Event {
        ns: String,
        name: String,
        payload: Value,
    },
    /// `44/ns,{"message":"..."}` — the namespace rejected the connection
    /// (e.g. auth middleware `next(new Error(...))`).
    ConnectError { ns: String, data: Value },
    /// `45<n>-/ns,[...]` — event whose payload contains
    /// `{"_placeholder":true,"num":k}` slots, followed by `n` binary frames.
    BinaryEvent {
        ns: String,
        name: String,
        payload: Value,
        attachment_count: u8,
    },
}

impl SioPacket {
    /// Decode the socket.io packet from an engine.io MESSAGE payload.
    pub fn decode(sio: &str) -> Result<SioPacket, String> {
        let kind = sio
            .chars()
            .next()
            .ok_or_else(|| "empty packet".to_string())?;
        match kind {
            '0' => {
                let (ns, payload) = split_ns_payload(&sio[1..]);
                Ok(SioPacket::Connect {
                    ns,
                    payload: payload.map(str::to_string),
                })
            }
            '1' => {
                let (ns, _) = split_ns_payload(&sio[1..]);
                Ok(SioPacket::Disconnect { ns })
            }
            '2' => {
                let (ns, json) = split_event(&sio[1..])?;
                let (name, payload) = event_args(&ns, json)?;
                Ok(SioPacket::Event { ns, name, payload })
            }
            '4' => {
                let (ns, json) = split_event(&sio[1..])?;
                let data: Value = serde_json::from_str(json)
                    .map_err(|e| format!("bad CONNECT_ERROR payload: {e}"))?;
                Ok(SioPacket::ConnectError { ns, data })
            }
            '5' => {
                // `5<count>-<rest>` where rest is `ns,payload` or `payload`.
                let rest = &sio[1..];
                let dash = rest
                    .find('-')
                    .ok_or_else(|| "BINARY_EVENT missing '-'".to_string())?;
                let count: u8 = rest[..dash]
                    .parse()
                    .map_err(|_| format!("bad attachment count in {sio:?}"))?;
                let (ns, json) = split_event(&rest[dash + 1..])?;
                let (name, payload) = event_args(&ns, json)?;
                Ok(SioPacket::BinaryEvent {
                    ns,
                    name,
                    payload,
                    attachment_count: count,
                })
            }
            other => Err(format!(
                "unsupported socket.io packet type '{other}' in {sio:?}"
            )),
        }
    }

    /// Encode to the socket.io packet string (type char + namespace + id +
    /// payload). The engine.io MESSAGE prefix (`4`) is added by the engine
    /// layer, not here — mirrors `decode`, which receives the same form.
    /// Namespace handling matches socket.io-parser: a non-root namespace is
    /// emitted as `ns + ","` and only when a payload follows.
    pub fn encode(&self) -> String {
        match self {
            SioPacket::Connect { ns, payload } => match (ns.is_empty(), payload) {
                (false, Some(p)) => format!("0{ns},{p}"),
                (false, None) => format!("0{ns}"),
                (true, Some(p)) => format!("0{p}"),
                (true, None) => "0".to_string(),
            },
            SioPacket::Disconnect { ns } => format!("1{ns}"),
            SioPacket::Event { ns, name, payload } => {
                let sep = if ns.is_empty() { "" } else { "," };
                format!("2{ns}{sep}{}", event_json(name, payload))
            }
            SioPacket::ConnectError { ns, data } => {
                let sep = if ns.is_empty() { "" } else { "," };
                format!("4{ns}{sep}{data}")
            }
            SioPacket::BinaryEvent {
                ns,
                name,
                payload,
                attachment_count,
            } => {
                let sep = if ns.is_empty() { "" } else { "," };
                format!("5{attachment_count}-{ns}{sep}{}", event_json(name, payload))
            }
        }
    }
}

/// Build the JSON args array for an event packet.
fn event_json(name: &str, payload: &Value) -> String {
    let args = serde_json::to_vec(&[Value::from(name), payload.clone()])
        .expect("event args always serialize");
    // Compact form matches socket.io's own encoder byte-for-byte.
    String::from_utf8(args).expect("json is utf-8")
}

/// Split the remainder of a packet (after the type char, or after the
/// `count-` marker for binary packets) into namespace and payload.
///
/// Mirrors socket.io-parser exactly: a namespace starts with `/` and runs to
/// the next `,` (or end of string — the encoder only writes the comma when
/// a payload follows). Without a namespace the payload follows immediately.
fn split_ns_payload(rest: &str) -> (String, Option<&str>) {
    if rest.starts_with('/') {
        match rest.find(',') {
            Some(i) => (rest[..i].to_string(), Some(&rest[i + 1..])),
            None => (rest.to_string(), None),
        }
    } else {
        (String::new(), (!rest.is_empty()).then_some(rest))
    }
}

/// Split the remainder of an EVENT/CONNECT_ERROR packet (everything after
/// the type char, or after the `count-` marker for binary packets) into
/// namespace and JSON args. Events always carry a payload.
fn split_event(rest: &str) -> Result<(String, &str), String> {
    let (ns, payload) = split_ns_payload(rest);
    let payload = payload.ok_or_else(|| format!("event packet has no payload: {rest:?}"))?;
    Ok((ns, payload))
}

/// Parse `["name",payload]` into the event name and payload.
fn event_args(ns: &str, json: &str) -> Result<(String, Value), String> {
    let args: Vec<Value> =
        serde_json::from_str(json).map_err(|e| format!("bad event args on {ns}: {e}"))?;
    let mut it = args.into_iter();
    match it.next() {
        Some(Value::String(name)) => {
            let payload = it.next().unwrap_or(Value::Null);
            Ok((name, payload))
        }
        _ => Err(format!("event packet without a name on {ns}: {json:?}")),
    }
}

/// A `{"_placeholder":true,"num":k}` marker for a binary attachment slot.
/// Used when emitting events that carry binary payloads (frames, file chunks).
pub fn placeholder(num: usize) -> Value {
    serde_json::json!({ "_placeholder": true, "num": num })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::engine::EnginePacket;

    #[test]
    fn decodes_connect_ack() {
        let p = SioPacket::decode("0/agent,{\"sid\":\"x\"}").unwrap();
        assert_eq!(
            p,
            SioPacket::Connect {
                ns: "/agent".into(),
                payload: Some("{\"sid\":\"x\"}".into())
            }
        );
        // Root namespace ack.
        let p = SioPacket::decode("0{\"sid\":\"x\"}").unwrap();
        assert_eq!(p.ns(), "");
    }

    #[test]
    fn decodes_connect_error() {
        let p = SioPacket::decode("4/agent,{\"message\":\"Session code not found\"}").unwrap();
        match p {
            SioPacket::ConnectError { ns, data } => {
                assert_eq!(ns, "/agent");
                assert_eq!(data["message"], "Session code not found");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn decodes_event() {
        let p = SioPacket::decode("2/agent,[\"hello\",{\"name\":\"PC\"}]").unwrap();
        assert_eq!(
            p,
            SioPacket::Event {
                ns: "/agent".into(),
                name: "hello".into(),
                payload: serde_json::json!({"name":"PC"})
            }
        );
        // Root namespace.
        let p = SioPacket::decode("2[\"ev\",42]").unwrap();
        assert_eq!(p.ns(), "");
        match p {
            SioPacket::Event { name, payload, .. } => {
                assert_eq!(name, "ev");
                assert_eq!(payload, serde_json::json!(42));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn decodes_binary_event() {
        let p = SioPacket::decode(
            "51-/agent,[\"frame\",{\"jpeg\":{\"_placeholder\":true,\"num\":0},\"width\":100}]",
        )
        .unwrap();
        assert_eq!(
            p,
            SioPacket::BinaryEvent {
                ns: "/agent".into(),
                name: "frame".into(),
                payload: serde_json::json!({"jpeg": placeholder(0), "width": 100}),
                attachment_count: 1
            }
        );
    }

    #[test]
    fn encodes_connect_with_auth() {
        let auth = serde_json::json!({"code":"AB12","info":{"kind":"native"}});
        let p = SioPacket::Connect {
            ns: AGENT_NS.into(),
            payload: Some(auth.to_string()),
        };
        assert_eq!(
            p.encode(),
            "0/agent,{\"code\":\"AB12\",\"info\":{\"kind\":\"native\"}}"
        );
        // Round-trips through decode after the engine layer adds its "4".
        let wire = format!("4{}", p.encode());
        assert!(matches!(
            SioPacket::decode(&p.encode()).unwrap(),
            SioPacket::Connect { .. }
        ));
        assert_eq!(
            EnginePacket::Message(p.encode()).encode(),
            wire,
            "engine layer must supply the MESSAGE prefix"
        );
    }

    #[test]
    fn encodes_event() {
        let p = SioPacket::Event {
            ns: AGENT_NS.into(),
            name: "heartbeat".into(),
            payload: serde_json::json!({"ts":123}),
        };
        assert_eq!(p.encode(), "2/agent,[\"heartbeat\",{\"ts\":123}]");
    }

    #[test]
    fn encodes_binary_event() {
        let p = SioPacket::BinaryEvent {
            ns: AGENT_NS.into(),
            name: "frame".into(),
            payload: serde_json::json!({"jpeg": placeholder(0)}),
            attachment_count: 1,
        };
        assert_eq!(
            p.encode(),
            "51-/agent,[\"frame\",{\"jpeg\":{\"_placeholder\":true,\"num\":0}}]"
        );
    }

    impl SioPacket {
        fn ns(&self) -> &str {
            match self {
                SioPacket::Connect { ns, .. }
                | SioPacket::Disconnect { ns }
                | SioPacket::Event { ns, .. }
                | SioPacket::ConnectError { ns, .. }
                | SioPacket::BinaryEvent { ns, .. } => ns,
            }
        }
    }
}
