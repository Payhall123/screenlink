use sha2::{Digest, Sha256};
use std::sync::OnceLock;

pub const VERSION: &str = "2026-11-09.1";
pub const BODY: &str = "ScreenLink remote support — consent\n\nBy allowing this session you permit the technician named on your screen to:\n\n  - view your screen while the session is open;\n  - control your mouse and keyboard;\n  - send and receive files that the technician selects;\n  - run commands and tools on this computer.\n\nWhat ScreenLink records: when the session started and ended, every control\naction, every file transfer and command, and who performed it. Those audit\nrecords are stored on the ScreenLink server your organization runs.\n\nWhat ScreenLink does not do: there is no hidden mode. The agent keeps a\nvisible window or tray icon for the whole session, so you can always see\nthat remote support is active. You can end the session from the agent at\nany time, and you can uninstall the agent from Programs and Features.\n\nYou may decline. Declining ends the session and nothing is captured.";

pub fn sha256(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

fn hash() -> &'static str {
    static H: OnceLock<String> = OnceLock::new();
    H.get_or_init(|| sha256(BODY))
}

pub fn text() -> serde_json::Value {
    serde_json::json!({ "version": VERSION, "sha256": hash(), "body": BODY })
}

pub fn current_version() -> &'static str {
    VERSION
}

pub fn current_hash() -> &'static str {
    hash()
}
