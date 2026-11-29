//! engine.io v4 wire layer (WebSocket transport only).
//!
//! ScreenLink's server runs socket.io 4.8.x, which speaks engine.io v4.
//! Over WebSocket every packet is one text frame (binary frames only carry
//! socket.io binary attachments). Packet types:
//!
//! | Type | Name    | Payload                                   |
//! |------|---------|-------------------------------------------|
//! | `0`  | OPEN    | `{"sid", "pingInterval", "pingTimeout", "maxPayload"}` |
//! | `1`  | CLOSE   | none                                       |
//! | `2`  | PING    | none (server-initiated in v4)              |
//! | `3`  | PONG    | none (client answers `2` with `3`)          |
//! | `4`  | MESSAGE | socket.io packet string                   |

use serde::Deserialize;

/// Handshake payload sent by the server right after the WebSocket opens.
/// Unknown fields (`upgrades`, ...) are ignored.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct OpenPacket {
    pub sid: String,
    #[serde(rename = "pingInterval", default = "default_ping_interval")]
    pub ping_interval_ms: u64,
    #[serde(rename = "pingTimeout", default = "default_ping_timeout")]
    pub ping_timeout_ms: u64,
    #[serde(rename = "maxPayload", default = "default_max_payload")]
    pub max_payload: u64,
}

// engine.io v4 defaults, used when the server omits the fields.
fn default_ping_interval() -> u64 {
    25_000
}
fn default_ping_timeout() -> u64 {
    20_000
}
fn default_max_payload() -> u64 {
    1_000_000
}

/// An engine.io packet decoded from one WebSocket text frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnginePacket {
    /// `0{...}` — transport handshake (only sent by the server).
    Open(OpenPacket),
    /// `1` — the server is about to close the transport.
    Close,
    /// `2` — server heartbeat probe; must be answered with [`EnginePacket::Pong`].
    Ping,
    /// `3` — client heartbeat answer.
    Pong,
    /// `4<socket.io packet>` — everything above engine.io rides in here.
    Message(String),
}

impl EnginePacket {
    /// Decode one engine.io packet from a WebSocket text frame.
    pub fn decode(text: &str) -> Result<EnginePacket, String> {
        let mut chars = text.chars();
        let kind = chars
            .next()
            .ok_or_else(|| "empty engine.io packet".to_string())?;
        let rest = chars.as_str();
        match kind {
            '0' => {
                let open: OpenPacket =
                    serde_json::from_str(rest).map_err(|e| format!("bad OPEN payload: {e}"))?;
                Ok(EnginePacket::Open(open))
            }
            '1' if rest.is_empty() => Ok(EnginePacket::Close),
            '2' if rest.is_empty() => Ok(EnginePacket::Ping),
            '3' if rest.is_empty() => Ok(EnginePacket::Pong),
            '4' => Ok(EnginePacket::Message(rest.to_string())),
            other => Err(format!(
                "unknown engine.io packet type '{other}' in {text:?}"
            )),
        }
    }

    /// Encode for sending over the WebSocket as a text frame.
    pub fn encode(&self) -> String {
        match self {
            EnginePacket::Open(_) => unreachable!("client never sends OPEN"),
            EnginePacket::Close => "1".to_string(),
            EnginePacket::Ping => "2".to_string(),
            EnginePacket::Pong => "3".to_string(),
            EnginePacket::Message(sio) => format!("4{sio}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_open() {
        let p = EnginePacket::decode(
            "0{\"sid\":\"abc\",\"upgrades\":[\"websocket\"],\"pingInterval\":20000,\
             \"pingTimeout\":20000,\"maxPayload\":8388608}",
        )
        .unwrap();
        match p {
            EnginePacket::Open(o) => {
                assert_eq!(o.sid, "abc");
                assert_eq!(o.ping_interval_ms, 20_000);
                assert_eq!(o.ping_timeout_ms, 20_000);
                assert_eq!(o.max_payload, 8_388_608);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn decodes_open_with_defaults() {
        let p = EnginePacket::decode("0{\"sid\":\"x\"}").unwrap();
        match p {
            EnginePacket::Open(o) => {
                assert_eq!(o.ping_interval_ms, 25_000);
                assert_eq!(o.ping_timeout_ms, 20_000);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn decodes_control_and_message() {
        assert_eq!(EnginePacket::decode("2").unwrap(), EnginePacket::Ping);
        assert_eq!(EnginePacket::decode("3").unwrap(), EnginePacket::Pong);
        assert_eq!(EnginePacket::decode("1").unwrap(), EnginePacket::Close);
        assert_eq!(
            EnginePacket::decode("40/agent,{\"a\":1}").unwrap(),
            EnginePacket::Message("0/agent,{\"a\":1}".to_string())
        );
    }

    #[test]
    fn encodes_control_and_message() {
        assert_eq!(EnginePacket::Pong.encode(), "3");
        assert_eq!(
            EnginePacket::Message("2/agent,[\"hi\"]".to_string()).encode(),
            "42/agent,[\"hi\"]"
        );
    }

    #[test]
    fn rejects_garbage() {
        assert!(EnginePacket::decode("").is_err());
        assert!(EnginePacket::decode("9").is_err());
        assert!(EnginePacket::decode("0notjson").is_err());
    }
}
