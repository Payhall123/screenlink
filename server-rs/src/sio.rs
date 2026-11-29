use serde_json::{json, Value};
use socketioxide::extract::{AckSender, Data, SocketRef, TryData};
use socketioxide::SocketIo;
use std::collections::HashMap;
use std::sync::MutexGuard;

use crate::auth;
use crate::consent;
use crate::db::{self, now, Db};
use crate::App;

#[derive(Default)]
pub struct Agents {
    pub by_device: HashMap<String, SocketRef>,
    pub by_session: HashMap<String, SessionAgents>,
    pub frames: HashMap<String, Frame>,
    pub socks: HashMap<String, SockData>,
}

#[derive(Clone, serde::Serialize)]
pub struct Frame {
    pub jpeg: bytes::Bytes,
    #[serde(flatten)]
    pub meta: Value,
}

#[derive(serde::Deserialize)]
struct FrameIn {
    #[serde(default)]
    jpeg: bytes::Bytes,
    #[serde(default)]
    width: Value,
    #[serde(default)]
    height: Value,
    #[serde(default)]
    monitor: Value,
    #[serde(default)]
    #[allow(dead_code)]
    ts: Value,
}

#[derive(serde::Deserialize)]
struct MonitorIn {
    #[serde(default)]
    employee_id: Option<String>,
    #[serde(default)]
    active: bool,
    #[serde(default)]
    idle_seconds: i64,
    #[serde(default)]
    foreground_app: Option<String>,
    #[serde(default)]
    foreground_title: Option<String>,
    #[serde(default, deserialize_with = "de_shot")]
    shot: Option<bytes::Bytes>,
    #[serde(default)]
    width: Option<i64>,
    #[serde(default)]
    height: Option<i64>,
}

/// Accepts a binary attachment or a base64 string for the screenshot field.
fn de_shot<'de, D>(d: D) -> Result<Option<bytes::Bytes>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct V;
    impl<'de> serde::de::Visitor<'de> for V {
        type Value = Option<bytes::Bytes>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("bytes or base64 string")
        }
        fn visit_none<E>(self) -> Result<Self::Value, E> { Ok(None) }
        fn visit_unit<E>(self) -> Result<Self::Value, E> { Ok(None) }
        fn visit_some<D2>(self, d: D2) -> Result<Self::Value, D2::Error>
        where D2: serde::Deserializer<'de> {
            d.deserialize_any(V)
        }
        fn visit_byte_buf<E>(self, v: Vec<u8>) -> Result<Self::Value, E> { Ok(Some(bytes::Bytes::from(v))) }
        fn visit_bytes<E>(self, v: &[u8]) -> Result<Self::Value, E> { Ok(Some(bytes::Bytes::copy_from_slice(v))) }
        fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
            use base64::Engine;
            Ok(base64::engine::general_purpose::STANDARD.decode(v).ok().map(bytes::Bytes::from))
        }
        fn visit_string<E>(self, v: String) -> Result<Self::Value, E> {
            use base64::Engine;
            Ok(base64::engine::general_purpose::STANDARD.decode(v).ok().map(bytes::Bytes::from))
        }
    }
    d.deserialize_option(V)
}

#[derive(Default)]
pub struct SessionAgents {
    pub devices: HashMap<String, SocketRef>,
    pub active: Option<String>,
}

#[derive(Clone, Default)]
pub struct SockData {
    pub device_id: String,
    pub session_id: Option<String>,
    pub info: Value,
    pub monitors: Value,
    pub device_name: String,
    #[allow(dead_code)]
    pub user: Value,
}

fn agents(app: &App) -> MutexGuard<'_, Agents> {
    app.agents.lock().unwrap()
}

fn sid(s: &SocketRef) -> String {
    s.id.to_string()
}

pub(crate) fn room(session: &str) -> String {
    format!("s:{session}")
}

fn clean_code(code: &str) -> String {
    code.trim().to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

fn clean_org(org: &Value) -> String {
    org["name"].as_str().unwrap_or("").trim().to_lowercase()
}

fn sha256(value: &str) -> String {
    consent::sha256(value)
}

fn get(db: &Db, sql: &str, ps: &[Value]) -> Option<Value> {
    db.get(sql, ps)
}

fn run(db: &Db, sql: &str, ps: &[Value]) -> i64 {
    db.run(sql, ps)
}

pub(crate) fn session_agents<'a>(a: &'a mut Agents, session: &str) -> &'a mut SessionAgents {
    a.by_session.entry(session.to_string()).or_default()
}

fn ensure_active(a: &mut Agents, session: &str) -> Option<String> {
    let sa = session_agents(a, session);
    if sa.active.as_ref().map(|id| sa.devices.contains_key(id)).unwrap_or(false) {
        return sa.active.clone();
    }
    sa.active = sa.devices.keys().next().cloned();
    sa.active.clone()
}

fn active_socket(app: &App, session: &str) -> Option<SocketRef> {
    let mut a = agents(app);
    let id = ensure_active(&mut a, session)?;
    a.by_session.get(session)?.devices.get(&id).cloned()
}

fn device_list(app: &App, session: &str) -> Vec<Value> {
    let a = agents(app);
    let live = a.by_session.get(session);
    let active = live.and_then(|sa| sa.active.clone());
    let mut rows: Vec<Value> = Vec::new();
    let mut seen: std::collections::HashSet<String> = Default::default();
    if let Some(sa) = live {
        for id in sa.devices.keys() {
            let dev = app.db.get(
                "SELECT name, hostname, os, kind, install_mode FROM devices WHERE id = ?",
                &[Value::from(id.clone())],
            );
            let name = a
                .socks
                .values()
                .find(|s| s.device_id == *id)
                .map(|s| s.device_name.clone())
                .filter(|n| !n.is_empty())
                .or_else(|| dev.as_ref().and_then(|d| d["name"].as_str().map(str::to_string)))
                .unwrap_or_else(|| id.clone());
            seen.insert(id.clone());
            rows.push(json!({
                "deviceId": id, "name": name, "online": true,
                "hostname": dev.as_ref().map(|d| d["hostname"].clone()).unwrap_or(Value::Null),
                "os": dev.as_ref().map(|d| d["os"].clone()).unwrap_or(Value::Null),
                "kind": dev.as_ref().map(|d| d["kind"].clone()).unwrap_or(Value::Null),
                "installMode": dev.as_ref().map(|d| d["install_mode"].clone()).unwrap_or(Value::Null),
                "active": Some(id.clone()) == active,
            }));
        }
    }
    // Endpoints that enrolled in this session but are currently disconnected
    // stay in the roster as offline rows.
    for r in app.db.all(
        "SELECT sd.device_id, sd.last_seen, d.name, d.hostname, d.os, d.kind, d.install_mode FROM session_devices sd LEFT JOIN devices d ON d.id = sd.device_id WHERE sd.session_id = ?",
        &[Value::from(session.to_string())],
    ) {
        let id = r["device_id"].as_str().unwrap_or("").to_string();
        if id.is_empty() || seen.contains(&id) {
            continue;
        }
        seen.insert(id.clone());
        rows.push(json!({
            "deviceId": id,
            "name": r["name"].as_str().unwrap_or(&id),
            "online": false, "active": false, "lastSeen": r["last_seen"].clone(),
            "hostname": r["hostname"].clone(), "os": r["os"].clone(),
            "kind": r["kind"].clone(), "installMode": r["install_mode"].clone(),
        }));
    }
    rows.sort_by(|x, y| {
        let rank = |v: &Value| {
            if v["active"].as_bool().unwrap_or(false) { 0 }
            else if v["online"].as_bool().unwrap_or(false) { 1 }
            else { 2 }
        };
        rank(x).cmp(&rank(y))
    });
    rows
}

fn sock_data(app: &App, s: &SocketRef) -> Option<SockData> {
    agents(app).socks.get(&sid(s)).cloned()
}

fn set_sock(app: &App, s: &SocketRef, data: SockData) {
    agents(app).socks.insert(sid(s), data);
}

fn is_active_agent(app: &App, s: &SocketRef) -> bool {
    let Some(d) = sock_data(app, s) else { return false };
    let Some(session) = d.session_id else { return false };
    let mut a = agents(app);
    let Some(id) = ensure_active(&mut a, &session) else { return false };
    id == d.device_id
}

pub(crate) async fn emit_room<T: serde::Serialize + Sync>(app: &App, ns: &str, room: String, event: &str, data: &T) {
    let Some(io) = app.io.get() else { return };
    if let Some(op) = io.of(ns) {
        let _ = op.to(room).emit(event, data).await;
    }
}

pub(crate) async fn emit_ns<T: serde::Serialize + Sync>(app: &App, ns: &str, event: &str, data: &T) {
    let Some(io) = app.io.get() else { return };
    if let Some(op) = io.of(ns) {
        let _ = op.emit(event, data).await;
    }
}

pub(crate) fn emit_sock<T: serde::Serialize + ?Sized>(s: &SocketRef, event: &str, data: &T) {
    let _ = s.emit(event, data);
}

pub fn emit_device(app: &App, device_id: &str, event: &str, data: &Value) -> bool {
    let sock = agents(app).by_device.get(device_id).cloned();
    let Some(s) = sock else { return false };
    emit_sock(&s, event, data);
    true
}

pub fn device_socket(app: &App, device_id: &str) -> Option<SocketRef> {
    agents(app).by_device.get(device_id).cloned()
}

pub fn device_online(app: &App, device_id: &str) -> bool {
    agents(app).by_device.contains_key(device_id)
}

pub(crate) fn emit_room_bg(app: &App, ns: String, room: String, event: String, data: Value) {
    let app = app.clone();
    tokio::spawn(async move {
        emit_room(&app, &ns, room, &event, &data).await;
    });
}

fn latest_consent(db: &Db, device_id: &str) -> Option<Value> {
    get(db, "SELECT * FROM consents WHERE device_id = ? ORDER BY id DESC LIMIT 1", &[Value::from(device_id)])
}

fn consent_state(db: &Db, device_id: &str) -> Value {
    let Some(row) = latest_consent(db, device_id) else { return Value::Null };
    let fresh = row["text_sha256"].as_str() == Some(consent::current_hash());
    json!({
        "id": row["id"], "method": row["method"],
        "state": if fresh || row["state"].as_str() != Some("granted") { row["state"].clone() } else { json!("pending") },
        "storedState": row["state"], "textVersion": row["text_version"], "textSha256": row["text_sha256"],
        "currentText": fresh, "attestedBy": row["attested_by"], "policyVersion": row["policy_version"],
        "grantedAt": row["granted_at"], "createdAt": row["created_at"],
    })
}

pub(crate) fn session_device_id(app: &App, session: &str) -> Option<String> {
    let a = agents(app);
    let active = a.by_session.get(session).and_then(|sa| sa.active.clone());
    if let Some(id) = active {
        return Some(id);
    }
    app.db
        .get("SELECT device_id FROM sessions WHERE id = ?", &[Value::from(session)])
        .and_then(|s| s["device_id"].as_str().map(str::to_string))
}

fn require_consent(app: &App, session: &str, capability: &str) -> bool {
    let Some(s) = app.db.get("SELECT id, device_id, consent, status FROM sessions WHERE id = ?", &[Value::from(session)]) else { return false };
    let device_id = session_device_id(app, session).or_else(|| s["device_id"].as_str().map(str::to_string));
    let row = device_id.and_then(|id| latest_consent(&app.db, &id));
    let fresh = row.as_ref().map(|r| r["text_sha256"].as_str() == Some(consent::current_hash())).unwrap_or(false);
    let granted = fresh && row.as_ref().and_then(|r| r["state"].as_str()) == Some("granted");
    let method = row.as_ref().and_then(|r| r["method"].as_str()).unwrap_or("interactive");
    let view_ok = granted || s["consent"].as_i64().unwrap_or(0) != 0 || method == "deferred" || method == "attested";
    if capability == "view" {
        return view_ok;
    }
    granted || (method == "interactive" && s["consent"].as_i64().unwrap_or(0) != 0)
}

fn consent_blocked(app: &App, session: Option<&str>, capability: &str) -> bool {
    let Some(session) = session else { return false };
    if require_consent(app, session, capability) {
        return false;
    }
    let labels = json!({
        "view": "Screen viewing", "control": "Remote control", "files": "File transfer",
        "command": "Commands", "clipboard": "Clipboard", "power": "Power actions"
    });
    let label = labels[capability].as_str().unwrap_or(capability);
    emit_room_bg(app, "/console".into(), room(session), "consent:required".into(), json!({ "capability": capability }));
    emit_room_bg(app, "/console".into(), room(session), "session:notice".into(), json!({
        "type": "warn", "message": format!("{label} is waiting for the endpoint to accept the current consent notice.")
    }));
    true
}

pub(crate) fn monitor_policy(app: &App) -> Value {
    let interval = app.db.get_setting("monitor_interval_seconds", "60").parse::<i64>().unwrap_or(60).clamp(15, 3600);
    let idle = app.db.get_setting("monitor_idle_threshold", "300").parse::<i64>().unwrap_or(300).clamp(30, 7200);
    let retention = app.db.get_setting("monitor_retention_days", "30").parse::<i64>().unwrap_or(30).clamp(1, 365);
    json!({
        "intervalSeconds": interval, "idleThresholdSeconds": idle, "retentionDays": retention,
        "screenshots": app.db.get_setting("monitor_screenshots", "1") == "1",
        "policyVersion": app.db.get_setting("monitor_policy_version", "2026-11-06.2"),
        "requireConsent": true, "plan": "Business Workforce", "pricePerMonth": 99,
    })
}

pub(crate) fn employee_for_device(app: &App, device_id: &str) -> Option<Value> {
    app.db.get("SELECT * FROM employees WHERE device_id = ?", &[Value::from(device_id)])
}

pub(crate) fn workforce_policy_accepted(e: &Value, policy: &Value) -> bool {
    !e["consent_at"].is_null() && e["policy_version"].as_str() == policy["policyVersion"].as_str()
}

fn session_workforce(app: &App, session: &str) -> Value {
    let Some(s) = app.db.get("SELECT workforce, device_id FROM sessions WHERE id = ?", &[Value::from(session)]) else { return Value::Null };
    if s["workforce"].as_i64().unwrap_or(0) == 0 {
        return Value::Null;
    }
    let device_id = session_device_id(app, session).or_else(|| s["device_id"].as_str().map(str::to_string));
    let Some(e) = device_id.and_then(|id| employee_for_device(app, &id)) else { return Value::Null };
    json!({
        "remote": e["allow_remote"].as_i64().unwrap_or(1) != 0,
        "files": e["allow_files"].as_i64().unwrap_or(1) != 0,
        "commandLine": e["allow_cmd"].as_i64().unwrap_or(1) != 0,
        "clipboard": e["allow_clipboard"].as_i64().unwrap_or(1) != 0,
        "monitoring": e["monitored"].as_i64().unwrap_or(0) != 0,
        "disabled": e["disabled"].as_i64().unwrap_or(0) != 0,
    })
}

fn feature_blocked(app: &App, s: &SocketRef, feature: Option<&str>) -> bool {
    let Some(d) = sock_data(app, s) else { return false };
    let Some(session) = d.session_id else { return false };
    let wf = session_workforce(app, &session);
    if wf.is_null() {
        return false;
    }
    if wf["disabled"].as_bool().unwrap_or(false) {
        emit_room_bg(app, "/console".into(), room(&session), "session:notice".into(), json!({ "type": "error", "message": "This device is disabled by Workforce. Enable it before making changes." }));
        return true;
    }
    let Some(f) = feature else { return false };
    let key = match f {
        "remote" => "remote",
        "files" => "files",
        "commandLine" => "commandLine",
        "clipboard" => "clipboard",
        _ => return false,
    };
    if !wf[key].as_bool().unwrap_or(true) {
        let labels = json!({ "remote": "Remote control", "files": "File transfer", "commandLine": "Command line", "clipboard": "Clipboard" });
        emit_room_bg(app, "/console".into(), room(&session), "session:notice".into(), json!({ "type": "error", "message": format!("{} is disabled for this employee.", labels[key].as_str().unwrap_or(key)) }));
        return true;
    }
    false
}

pub(crate) fn enrollment_record(app: &App, raw: &str, org: &str, code: &str) -> Option<Value> {
    let hash = sha256(raw);
    let rec = app.db.get("SELECT * FROM enrollment_tokens WHERE token_sha256 = ?", &[Value::from(hash)])?;
    if !rec["revoked_at"].is_null() { return None; }
    if let Some(exp) = rec["expires_at"].as_str() {
        if chrono::DateTime::parse_from_rfc3339(exp).map(|d| d < chrono::Utc::now()).unwrap_or(false) { return None; }
    }
    if let Some(bound) = rec["org"].as_str() {
        if !bound.is_empty() && bound != org { return None; }
    }
    if let Some(bound) = rec["session_code"].as_str() {
        if !bound.is_empty() && bound != code { return None; }
    }
    if rec["uses"].as_i64().unwrap_or(0) >= rec["max_uses"].as_i64().unwrap_or(1) { return None; }
    Some(rec)
}

fn consume_enrollment(app: &App, raw: &str, org: &str, code: &str) -> Option<Value> {
    let rec = enrollment_record(app, raw, org, code)?;
    let n = app.db.run(
        "UPDATE enrollment_tokens SET uses = uses + 1, last_used_at = ? WHERE id = ? AND uses < max_uses",
        &[Value::from(now()), rec["id"].clone()],
    );
    if n == 0 { return None; }
    app.db.log_event(None, "enroll.token.use", Some(&format!("{} ({}/{})", rec["id"].as_str().unwrap_or(""), rec["mode"].as_str().unwrap_or(""), rec["consent_method"].as_str().unwrap_or(""))), "agent");
    Some(rec)
}

pub(crate) async fn attach_agent(app: &App, s: &SocketRef, session_id: &str) {
    let db = &app.db;
    let Some(sess) = get(db, "SELECT * FROM sessions WHERE id = ?", &[Value::from(session_id)]) else { return };
    if !matches!(sess["status"].as_str(), Some("waiting") | Some("active")) { return; }
    let d = sock_data(app, s);
    let device_id = d.as_ref().map(|x| x.device_id.clone()).unwrap_or_default();
    if sess["workforce"].as_i64().unwrap_or(0) != 0 {
        if let Some(e) = employee_for_device(app, &device_id) {
            if e["disabled"].as_i64().unwrap_or(0) != 0 { return; }
        }
    }
    {
        let mut a = agents(app);
        if let Some(old) = d.as_ref().and_then(|x| x.session_id.clone()) {
            if old != session_id {
                if let Some(sa) = a.by_session.get_mut(&old) {
                    sa.devices.remove(&device_id);
                }
            }
        }
        let sa = session_agents(&mut a, session_id);
        sa.devices.insert(device_id.clone(), s.clone());
        if sa.active.as_ref().map(|id| !sa.devices.contains_key(id)).unwrap_or(true) {
            sa.active = Some(device_id.clone());
        }
        if let Some(sd) = a.socks.get_mut(&sid(s)) {
            sd.session_id = Some(session_id.to_string());
        }
    }
    s.join(room(session_id));
    let is_bulk = sess["workforce"].as_i64().unwrap_or(0) != 0;
    if is_bulk {
        // A bulk session keeps device_id NULL: the roster is the source of
        // truth, not whichever endpoint happened to arrive first.
        let ts = now();
        run(db, "INSERT INTO session_devices (session_id, device_id, first_seen, last_seen, state) VALUES (?, ?, ?, ?, 'online') ON CONFLICT(session_id, device_id) DO UPDATE SET last_seen = excluded.last_seen, state = 'online'", &[Value::from(session_id.to_string()), Value::from(device_id.clone()), Value::from(ts.clone()), Value::from(ts)]);
    } else if sess["device_id"].is_null() {
        run(db, "UPDATE sessions SET device_id = ? WHERE id = ? AND device_id IS NULL", &[Value::from(device_id.clone()), Value::from(session_id)]);
    }
    let device = get(db, "SELECT * FROM devices WHERE id = ?", &[Value::from(device_id.clone())]);
    let active_id = {
        let mut a = agents(app);
        ensure_active(&mut a, session_id)
    };
    let is_active = active_id.as_deref() == Some(device_id.as_str());
    emit_room(app, "/console", room(session_id), "agent:online", &json!({
        "deviceId": device_id, "name": device.as_ref().map(|d| d["name"].clone()).unwrap_or(Value::Null),
        "kind": device.as_ref().map(|d| d["kind"].clone()).unwrap_or(Value::Null),
        "unattended": device.as_ref().map(|d| d["unattended"].as_i64().unwrap_or(0) != 0).unwrap_or(false),
        "active": is_active, "sameHost": false,
    })).await;
    emit_room(app, "/console", room(session_id), "devices:updated", &Value::Array(device_list(app, session_id))).await;
    if sess["workforce"].as_i64().unwrap_or(0) != 0 {
        emit_room(app, "/console", room(session_id), "session:workforce", &json!({ "workforce": true, "features": session_workforce(app, session_id) })).await;
    }
    let tech = sess["tech_id"].as_str().and_then(|id| get(db, "SELECT name FROM users WHERE id = ?", &[Value::from(id)]));
    let employee = employee_for_device(app, &device_id);
    let auto_consent = sess["workforce"].as_i64().unwrap_or(0) != 0
        && employee.as_ref().map(|e| workforce_policy_accepted(e, &monitor_policy(app))).unwrap_or(false)
        && employee.as_ref().map(|e| e["disabled"].as_i64().unwrap_or(0) == 0).unwrap_or(false);
    emit_sock(s, "agent:attach", &json!({
        "sessionId": session_id, "code": sess["code"], "techName": tech.as_ref().and_then(|t| t["name"].as_str()).unwrap_or("A technician"),
        "workforce": sess["workforce"].as_i64().unwrap_or(0) != 0, "adminAccess": sess["admin_access"].as_i64().unwrap_or(0) != 0,
        "quiet": employee.as_ref().map(|e| e["quiet"].as_i64().unwrap_or(0) != 0).unwrap_or(false), "autoConsent": auto_consent,
    }));
    let viewers = {
        let a = agents(app);
        a.by_session.get(session_id).map(|sa| sa.devices.len()).unwrap_or(0)
    };
    let _ = viewers;
    if is_active {
        emit_sock(s, "stream:config", &json!({ "enabled": true, "fps": 10, "quality": 80, "maxWidth": 1920 }));
    } else {
        emit_sock(s, "stream:config", &json!({ "enabled": false }));
    }
    db.log_event(Some(session_id), "agent.attach", device.as_ref().and_then(|d| d["name"].as_str()), "agent");
}

pub fn register(io: SocketIo, app: App) {
    let agent_app = app.clone();
    let agent_io = io.clone();
    io.ns("/agent", async move |s: SocketRef, TryData(auth): TryData<Value>| {
        let auth = auth.unwrap_or_else(|_| json!({}));
        let info = auth["info"].clone();
        let kind = if info["kind"].as_str() == Some("browser") { "browser" } else { "native" };
        let token = auth["token"].as_str().map(str::to_string);
        let code = auth["code"].as_str().map(str::to_string);
        let enroll = auth["enrollToken"].as_str().map(str::to_string);
        let db = &agent_app.db;
        let mut device = token.as_deref().and_then(|t| get(db, "SELECT * FROM devices WHERE token = ?", &[Value::from(t)]));
        if device.is_none() && kind == "native" {
            if let Some(mac) = info["mac"].as_str() {
                device = get(db, "SELECT * FROM devices WHERE mac = ? AND kind = 'native' ORDER BY created_at DESC LIMIT 1", &[Value::from(mac)]);
            }
        }
        let session = code.as_deref().map(clean_code).and_then(|c| {
            if c.is_empty() { None } else { get(db, "SELECT * FROM sessions WHERE code = ? AND status IN ('waiting','active')", &[Value::from(c)]) }
        });
        let mut enrollment = None;
        if let Some(raw) = enroll.as_deref() {
            let org = clean_org(&info["org"]);
            let c = code.as_deref().map(clean_code).unwrap_or_default();
            let Some(_) = enrollment_record(&agent_app, raw, &org, &c) else {
                s.disconnect().ok();
                return;
            };
            let Some(rec) = consume_enrollment(&agent_app, raw, &org, &c) else {
                s.disconnect().ok();
                return;
            };
            enrollment = Some(rec);
            let _ = rec;
        }
        // Bare agents (no code/token/enroll) may still register a device —
        // that is the unattended "setup" install path. Require real host info
        // so empty handshakes cannot create junk devices.
        let has_info = info["hostname"].is_string() || info["name"].is_string();
        if session.is_none() && device.is_none() && enrollment.is_none() && !has_info {
            s.disconnect().ok();
            return;
        }
        if device.is_none() {
            let id = uuid::Uuid::new_v4().to_string();
            let device_token = db::new_token();
            let name = info["name"].as_str().or_else(|| info["hostname"].as_str()).unwrap_or("Windows endpoint").chars().take(80).collect::<String>();
            let install_mode = enrollment.as_ref().map(|e| e["mode"].as_str().unwrap_or("attended")).unwrap_or(if info["unattended"].as_bool().unwrap_or(false) { "unattended" } else { "attended" });
            run(db, "INSERT INTO devices (id, name, hostname, os, arch, kind, token, unattended, status, last_seen, mac, created_at, install_mode, enrollment_token_id, fingerprint) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'online', ?, ?, ?, ?, ?, ?)", &[
                Value::from(id.clone()), Value::from(name.clone()), Value::from(info["hostname"].as_str().unwrap_or(&name)), Value::from(info["os"].as_str().unwrap_or("")), Value::from(info["arch"].as_str().unwrap_or("")), Value::from(kind), Value::from(device_token.clone()), Value::from(install_mode == "unattended" || info["unattended"].as_bool().unwrap_or(false)), Value::from(now()), info["mac"].as_str().map(Value::from).unwrap_or(Value::Null), Value::from(now()), Value::from(install_mode), enrollment.as_ref().map(|e| e["id"].clone()).unwrap_or(Value::Null), info["fingerprint"].as_str().map(|f| Value::from(f.chars().take(160).collect::<String>())).unwrap_or(Value::Null),
            ]);
            device = get(db, "SELECT * FROM devices WHERE id = ?", &[Value::from(id.clone())]);
            emit_sock(&s, "agent:registered", &json!({ "deviceId": id, "token": device_token }));
            db.log_event(None, "device.register", Some(&format!("{name} ({kind}/{install_mode})")), "agent");
            if let Some(e) = &enrollment {
                let method = e["consent_method"].as_str().unwrap_or("interactive");
                let granted = method == "attested";
                let attestor = e["created_by"].as_str().unwrap_or("administrator");
                run(db, "INSERT INTO consents (device_id, method, state, text_version, text_sha256, text_snapshot, attested_by, policy_version, granted_at, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?)", &[
                    Value::from(id.clone()), Value::from(method), Value::from(if granted { "granted" } else { "pending" }), Value::from(consent::current_version()), Value::from(consent::current_hash()), Value::from(consent::BODY), granted.then(|| Value::from(attestor)).unwrap_or(Value::Null), granted.then(|| Value::from(now())).unwrap_or(Value::Null), Value::from(now()),
                ]);
                db.log_event(None, if granted { "consent.attested" } else { "consent.pending" }, Some(&format!("{name} · {method} · {}", consent::current_version())), if granted { attestor } else { "installer" });
                db.log_event(None, "install.silent", Some(&format!("{name} · {install_mode}/{method}")), attestor);
            }
        } else {
            let id = device.as_ref().unwrap()["id"].as_str().unwrap_or("").to_string();
            run(db, "UPDATE devices SET status = 'online', last_seen = ?, hostname = COALESCE(?, hostname), os = COALESCE(?, os), arch = COALESCE(?, arch), mac = COALESCE(?, mac), kind = ?, name = COALESCE(?, name) WHERE id = ?", &[
                Value::from(now()), info["hostname"].as_str().map(Value::from).unwrap_or(Value::Null), info["os"].as_str().map(Value::from).unwrap_or(Value::Null), info["arch"].as_str().map(Value::from).unwrap_or(Value::Null), info["mac"].as_str().map(Value::from).unwrap_or(Value::Null), Value::from(kind), info["name"].as_str().map(|n| Value::from(n.chars().take(80).collect::<String>())).unwrap_or(Value::Null), Value::from(id.clone()),
            ]);
            if let Some(e) = &enrollment {
                let install_mode = if e["mode"].as_str() == Some("unattended") { "unattended" } else { "attended" };
                run(db, "UPDATE devices SET unattended = ?, install_mode = ?, enrollment_token_id = ? WHERE id = ?", &[Value::from(install_mode == "unattended"), Value::from(install_mode), e["id"].clone(), Value::from(id.clone())]);
                let method = e["consent_method"].as_str().unwrap_or("interactive");
                let granted = method == "attested";
                let attestor = e["created_by"].as_str().unwrap_or("administrator");
                run(db, "INSERT INTO consents (device_id, method, state, text_version, text_sha256, text_snapshot, attested_by, policy_version, granted_at, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, 1, ?, ?)", &[
                    Value::from(id.clone()), Value::from(method), Value::from(if granted { "granted" } else { "pending" }), Value::from(consent::current_version()), Value::from(consent::current_hash()), Value::from(consent::BODY), granted.then(|| Value::from(attestor)).unwrap_or(Value::Null), granted.then(|| Value::from(now())).unwrap_or(Value::Null), Value::from(now()),
                ]);
                db.log_event(None, if granted { "consent.attested" } else { "consent.pending" }, Some(&format!("{} · {method} · {}", device.as_ref().unwrap()["name"].as_str().unwrap_or(""), consent::current_version())), if granted { attestor } else { "installer" });
                db.log_event(None, "install.silent", Some(&format!("{} · {install_mode}/{method}", device.as_ref().unwrap()["name"].as_str().unwrap_or(""))), attestor);
            }
            device = get(db, "SELECT * FROM devices WHERE id = ?", &[Value::from(id)]);
        }
        let device = device.unwrap();
        let device_id = device["id"].as_str().unwrap_or("").to_string();
        let device_name = device["name"].as_str().unwrap_or("").to_string();
        {
            let mut a = agents(&agent_app);
            a.by_device.insert(device_id.clone(), s.clone());
        }
        set_sock(&agent_app, &s, SockData { device_id: device_id.clone(), session_id: session.as_ref().and_then(|x| x["id"].as_str()).map(str::to_string), info: info.clone(), monitors: Value::Null, device_name: device_name.clone(), user: Value::Null });
        emit_sock(&s, "agent:ready", &json!({
            "deviceId": device_id, "name": device_name, "unattended": device["unattended"].as_i64().unwrap_or(0) != 0,
            "token": device["token"], "sessionId": session.as_ref().map(|x| x["id"].clone()).unwrap_or(Value::Null),
            "installMode": device["install_mode"].as_str().unwrap_or("attended"), "consent": consent_state(db, &device_id), "consentText": consent::text(),
        }));
        let org_attest = if info["org"]["name"].as_str().map(|n| !n.is_empty()).unwrap_or(false) { Some(info["org"].clone()) } else { None };
        let policy = monitor_policy(&agent_app);
        let mut enrolled = employee_for_device(&agent_app, &device_id);
        if let Some(ref org) = org_attest {
            let actor = org["by"].as_str().or_else(|| org["name"].as_str()).unwrap_or("organization").chars().take(120).collect::<String>();
            if enrolled.is_none() {
                let id = uuid::Uuid::new_v4().to_string();
                run(db, "INSERT INTO employees (id, device_id, name, email, department, job_role, monitored, consent_at, policy_version, consent_method, consent_actor, created_at) VALUES (?, ?, ?, NULL, NULL, NULL, 1, ?, ?, 'admin-attested', ?, ?)", &[Value::from(id.clone()), Value::from(device_id.clone()), Value::from(device_name.clone()), Value::from(now()), Value::from(policy["policyVersion"].as_str().unwrap_or("")), Value::from(actor.clone()), Value::from(now())]);
                enrolled = get(db, "SELECT * FROM employees WHERE id = ?", &[Value::from(id)]);
                db.log_event(None, "workforce.autoenroll", Some(&format!("{device_name} ({})", org["name"].as_str().unwrap_or(""))), "agent");
            } else if let Some(e) = &enrolled {
                if e["disabled"].as_i64().unwrap_or(0) == 0 && (e["monitored"].as_i64().unwrap_or(0) == 0 || !workforce_policy_accepted(e, &policy)) {
                    run(db, "UPDATE employees SET monitored = 1, consent_at = ?, policy_version = ?, consent_method = ?, consent_actor = ? WHERE id = ?", &[Value::from(now()), Value::from(policy["policyVersion"].as_str().unwrap_or("")), Value::from("admin-attested"), Value::from(actor), e["id"].clone()]);
                    enrolled = get(db, "SELECT * FROM employees WHERE id = ?", &[e["id"].clone()]);
                    db.log_event(None, "workforce.consent.attested", Some(&format!("{device_name} ({})", org["name"].as_str().unwrap_or(""))), "agent");
                }
            }
            if let Some(e) = &enrolled {
                if e["disabled"].as_i64().unwrap_or(0) == 0 {
                    emit_sock(&s, "monitor:enable", &json!({ "employeeId": e["id"], "employeeName": e["name"], "policy": policy, "resume": true, "attested": true, "org": org["name"] }));
                }
            }
        }
        if let Some(e) = &enrolled {
            if e["monitored"].as_i64().unwrap_or(0) != 0 && org_attest.is_none() {
                emit_sock(&s, "monitor:enable", &json!({ "employeeId": e["id"], "employeeName": e["name"], "policy": policy, "resume": workforce_policy_accepted(e, &policy) }));
            }
            if e["disabled"].as_i64().unwrap_or(0) != 0 {
                emit_sock(&s, "monitor:disable", &json!({}));
                emit_sock(&s, "sys:action", &json!({ "action": "lock" }));
            }
        }
        let app2 = agent_app.clone();
        let dev = device_id.clone();
        s.on("heartbeat", async move |_s: SocketRef, _d: Data<Value>| {
            app2.db.run("UPDATE devices SET last_seen = ? WHERE id = ?", &[Value::from(now()), Value::from(dev.clone())]);
        });
        let app3 = agent_app.clone();
        s.on("hello", async move |s3: SocketRef, d: Data<Value>| {
            let mut sd = sock_data(&app3, &s3).unwrap_or_default();
            sd.info = d.0.clone();
            if !d.0["monitors"].is_null() { sd.monitors = d.0["monitors"].clone(); }
            set_sock(&app3, &s3, sd.clone());
            if let Some(session) = sd.session_id.clone() {
                if is_active_agent(&app3, &s3) {
                    emit_room(&app3, "/console", room(&session), "agent:info", &json!({ "info": d.0, "deviceId": sd.device_id })).await;
                }
            }
            emit_ns(&app3, "/console", "device:update", &json!({ "deviceId": sd.device_id, "status": "online" })).await;
        });
        let app4 = agent_app.clone();
        let dev4 = device_id.clone();
        s.on("consent", async move |s4: SocketRef, d: Data<Value>| {
            let Some(sd) = sock_data(&app4, &s4) else { return };
            let Some(session) = sd.session_id else { return };
            if !is_active_agent(&app4, &s4) { return; }
            let granted = d.0["granted"].as_bool().unwrap_or(false);
            let bulk = app4
                .db
                .get("SELECT workforce FROM sessions WHERE id = ?", &[Value::from(session.clone())])
                .map(|s| s["workforce"].as_i64().unwrap_or(0) != 0)
                .unwrap_or(false);
            if bulk {
                // A roster is shared: one endpoint refusing only drops that
                // endpoint, it must never end the session for everyone else.
                app4.db.run(
                    "UPDATE session_devices SET state = ?, last_seen = ? WHERE session_id = ? AND device_id = ?",
                    &[Value::from(if granted { "online" } else { "declined" }), Value::from(now()), Value::from(session.clone()), Value::from(dev4.clone())],
                );
                if granted {
                    app4.db.run("UPDATE sessions SET consent = 1, status = 'active' WHERE id = ? AND status = 'waiting'", &[Value::from(session.clone())]);
                }
                emit_room(&app4, "/console", room(&session), "consent", &json!({ "granted": granted, "deviceId": dev4 })).await;
                app4.db.log_event(Some(&session), if granted { "consent.granted" } else { "consent.denied" }, Some(&dev4), "guest");
                emit_room(&app4, "/console", room(&session), "devices:updated", &Value::Array(device_list(&app4, &session))).await;
                return;
            }
            app4.db.run("UPDATE sessions SET consent = ?, status = ? WHERE id = ?", &[Value::from(granted), Value::from(if granted { "active" } else { "ended" }), Value::from(session.clone())]);
            if !granted { app4.db.run("UPDATE sessions SET ended_at = ? WHERE id = ?", &[Value::from(now()), Value::from(session.clone())]); }
            emit_room(&app4, "/console", room(&session), "consent", &json!({ "granted": granted })).await;
            app4.db.log_event(Some(&session), if granted { "consent.granted" } else { "consent.denied" }, Some(&dev4), "guest");
            if !granted { end_session(&app4, &session, "Guest declined consent", "guest", false).await; }
        });
        let app5 = agent_app.clone();
        s.on("frame", async move |s5: SocketRef, d: TryData<FrameIn>| {
            let d = match d.0 { Ok(v) => v, Err(e) => { eprintln!("frame decode err: {e}"); return; } };
            if d.jpeg.is_empty() { return; }
            let Some(sd) = sock_data(&app5, &s5) else { return };
            let Some(session) = sd.session_id else { return };
            if !is_active_agent(&app5, &s5) { return; }
            if !require_consent(&app5, &session, "view") { return; }
            let wf = session_workforce(&app5, &session);
            if !wf.is_null() && (wf["disabled"].as_bool().unwrap_or(false) || !wf["remote"].as_bool().unwrap_or(true)) { return; }
            let frame = Frame {
                jpeg: d.jpeg,
                meta: json!({
                    "width": d.width, "height": d.height, "monitor": d.monitor,
                    "ts": chrono::Utc::now().timestamp_millis(),
                }),
            };
            agents(&app5).frames.insert(session.clone(), frame.clone());
            emit_room(&app5, "/console", room(&session), "frame", &frame).await;
        });
        macro_rules! relay {
            ($event:literal, $map:expr) => {{
                let app = agent_app.clone();
                s.on($event, async move |s: SocketRef, d: Data<Value>| {
                    let Some(sd) = sock_data(&app, &s) else { return };
                    let Some(session) = sd.session_id else { return };
                    if !is_active_agent(&app, &s) { return; }
                    let payload = $map(&d.0);
                    emit_room(&app, "/console", room(&session), $event, &payload).await;
                });
            }};
        }
        relay!("chat", |d: &Value| json!({ "session_id": d["session_id"], "role": "guest", "body": d["body"], "created_at": d["created_at"] }));
        relay!("cmd:out", |d: &Value| json!({ "chunk": d["chunk"] }));
        relay!("cmd:exit", |d: &Value| json!({ "code": d["code"] }));
        relay!("file:progress", |d: &Value| d.clone());
        relay!("file:done", |d: &Value| d.clone());
        relay!("file:start", |d: &Value| d.clone());
        relay!("file:chunk", |d: &Value| d.clone());
        relay!("clipboard", |d: &Value| json!({ "text": d["text"] }));
        relay!("sys:info", |d: &Value| d.clone());
        // Workforce monitoring: employee consent decisions, activity samples
        // (with optional screenshot) and monitor status reports.
        let appm = agent_app.clone();
        let devm = device_id.clone();
        s.on("monitor:consent", async move |s: SocketRef, d: Data<Value>| {
            let Some(sd) = sock_data(&appm, &s) else { return };
            let granted = d.0["granted"].as_bool().unwrap_or(false);
            let eid = d.0["employeeId"].as_str().map(str::to_string)
                .or_else(|| employee_for_device(&appm, &sd.device_id).and_then(|e| e["id"].as_str().map(str::to_string)));
            let Some(eid) = eid else { return };
            if granted {
                let pol = monitor_policy(&appm);
                run(&appm.db, "UPDATE employees SET consent_at = ?, policy_version = ?, consent_method = CASE WHEN consent_method = 'admin-attested' THEN 'admin-attested' ELSE 'interactive' END, monitored = 1 WHERE id = ?", &[
                    Value::from(now()), Value::from(pol["policyVersion"].as_str().unwrap_or("")), Value::from(eid.clone()),
                ]);
                appm.db.log_event(None, "workforce.consent", Some(&format!("{devm} approved monitoring policy")), "agent");
            } else {
                run(&appm.db, "UPDATE employees SET monitored = 0 WHERE id = ?", &[Value::from(eid.clone())]);
                appm.db.log_event(None, "workforce.consent.denied", Some(&devm), "agent");
            }
            emit_ns(&appm, "/console", "workforce:update", &json!({ "employeeId": eid, "monitored": granted, "consent": granted })).await;
        });

        let apps = agent_app.clone();
        let devs = device_id.clone();
        s.on("monitor:sample", async move |s: SocketRef, d: TryData<MonitorIn>| {
            let Ok(d) = d.0 else { return };
            let Some(sd) = sock_data(&apps, &s) else { return };
            let eid = d.employee_id.clone()
                .or_else(|| employee_for_device(&apps, &sd.device_id).and_then(|e| e["id"].as_str().map(str::to_string)));
            let Some(eid) = eid else { return };
            // Retention: drop samples older than the configured window.
            let days = apps.db.get_setting("monitor_retention_days", "30").parse::<i64>().unwrap_or(30).clamp(1, 365);
            let cutoff = (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339();
            run(&apps.db, "DELETE FROM monitor_samples WHERE captured_at < ?", &[Value::from(cutoff)]);
            let next_id = apps.db.get("SELECT COALESCE(MAX(id),0)+1 AS n FROM monitor_samples", &[]).and_then(|r| r["n"].as_i64()).unwrap_or(1);
            let mut shot_name = String::new();
            if apps.db.get_setting("monitor_screenshots", "1") == "1" {
                if let Some(bytes) = &d.shot {
                    if !bytes.is_empty() {
                        shot_name = format!("ms-{next_id}.jpg");
                        let _ = std::fs::create_dir_all(db::data_dir().join("monitor"));
                        let _ = std::fs::write(db::data_dir().join("monitor").join(&shot_name), &bytes[..]);
                    }
                }
            }
            run(&apps.db, "INSERT INTO monitor_samples (id, employee_id, device_id, captured_at, active, idle_seconds, foreground_app, foreground_title, screenshot, width, height) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)", &[
                Value::from(next_id), Value::from(eid.clone()), Value::from(sd.device_id.clone()), Value::from(now()),
                Value::from(if d.active { 1 } else { 0 }), Value::from(d.idle_seconds),
                d.foreground_app.as_ref().map(|v| Value::from(v.clone())).unwrap_or(Value::Null),
                d.foreground_title.as_ref().map(|v| Value::from(v.clone())).unwrap_or(Value::Null),
                if shot_name.is_empty() { Value::Null } else { Value::from(shot_name) },
                d.width.map(Value::from).unwrap_or(Value::Null), d.height.map(Value::from).unwrap_or(Value::Null),
            ]);
            let row = apps.db.get("SELECT ms.*, e.name AS employee_name FROM monitor_samples ms LEFT JOIN employees e ON e.id = ms.employee_id WHERE ms.id = ?", &[Value::from(next_id)]);
            if let Some(row) = row {
                emit_ns(&apps, "/console", "workforce:sample", &crate::workforce::sample_view_pub(&row)).await;
            }
            let _ = devs;
        });

        let appst = agent_app.clone();
        let devst = device_id.clone();
        s.on("monitor:status", async move |s: SocketRef, d: Data<Value>| {
            let Some(sd) = sock_data(&appst, &s) else { return };
            if let Some(e) = employee_for_device(&appst, &sd.device_id) {
                if let Some(m) = d.0["monitored"].as_bool() {
                    run(&appst.db, "UPDATE employees SET monitored = ? WHERE id = ?", &[Value::from(if m { 1 } else { 0 }), e["id"].clone()]);
                }
                emit_ns(&appst, "/console", "workforce:update", &json!({ "employeeId": e["id"], "status": d.0 })).await;
            }
            let _ = devst;
        });

        let app6 = agent_app.clone();
        let dev6 = device_id.clone();
        s.on_disconnect(async move |s: SocketRef, _reason: socketioxide::socket::DisconnectReason| {
            let _ = agent_io;
            let Some(sd) = sock_data(&app6, &s) else { return };
            {
                let mut a = agents(&app6);
                a.by_device.remove(&sd.device_id);
                a.socks.remove(&sid(&s));
            }
            app6.db.run("UPDATE devices SET status = 'offline', last_seen = ? WHERE id = ?", &[Value::from(now()), Value::from(sd.device_id.clone())]);
            if let Some(session) = sd.session_id.clone() {
                app6.db.run(
                    "UPDATE session_devices SET state = 'offline', last_seen = ? WHERE session_id = ? AND device_id = ?",
                    &[Value::from(now()), Value::from(session), Value::from(sd.device_id.clone())],
                );
            }
            emit_ns(&app6, "/console", "device:update", &json!({ "deviceId": sd.device_id, "status": "offline" })).await;
            if let Some(session) = sd.session_id.clone() {
                {
                    let mut a = agents(&app6);
                    if let Some(sa) = a.by_session.get_mut(&session) {
                        sa.devices.remove(&sd.device_id);
                    }
                    let _ = ensure_active(&mut a, &session);
                }
                emit_room(&app6, "/console", room(&session), "agent:offline", &json!({ "deviceId": sd.device_id })).await;
                emit_room(&app6, "/console", room(&session), "devices:updated", &Value::Array(device_list(&app6, &session))).await;
                emit_room(&app6, "/console", room(&session), "session:features", &json!({ "features": session_workforce(&app6, &session) })).await;
                app6.db.log_event(Some(&session), "agent.disconnect", Some(&dev6), "agent");
                let empty = agents(&app6).by_session.get(&session).map(|sa| sa.devices.is_empty()).unwrap_or(true);
                if empty { agents(&app6).by_session.remove(&session); }
            }
        });
        if let Some(sess) = &session {
            attach_agent(&agent_app, &s, sess["id"].as_str().unwrap_or("")).await;
        } else if let Some(e) = &enrolled {
            if e["disabled"].as_i64().unwrap_or(0) == 0 {
                // Prefer the session roster (bulk sessions have no device_id
                // bound); fall back to single-device sessions.
                let wf = get(
                    db,
                    "SELECT s.* FROM sessions s JOIN session_devices sd ON sd.session_id = s.id WHERE sd.device_id = ? AND s.status IN ('waiting','active') ORDER BY s.created_at DESC LIMIT 1",
                    &[Value::from(device_id.clone())],
                )
                .or_else(|| get(db, "SELECT * FROM sessions WHERE device_id = ? AND workforce = 1 AND status IN ('waiting','active') ORDER BY created_at DESC LIMIT 1", &[Value::from(device_id.clone())]));
                if let Some(wf) = wf {
                    attach_agent(&agent_app, &s, wf["id"].as_str().unwrap_or("")).await;
                }
            }
        }
    });

    let console_app = app.clone();
    io.ns("/console", async move |s: SocketRef, TryData(auth): TryData<Value>| {
        let auth = auth.unwrap_or_else(|_| json!({}));
        let headers = s.req_parts().headers.clone();
        let token = auth["token"].as_str().map(str::to_string)
            .or_else(|| auth["cookie"].as_str().and_then(|c| auth::parse_cookies(Some(c)).get(auth::COOKIE).cloned()))
            .or_else(|| auth::parse_cookies(headers.get(axum::http::header::COOKIE).and_then(|v| v.to_str().ok())).get(auth::COOKIE).cloned());
        let token = token.map(|t| t.strip_prefix("sl_auth=").unwrap_or(&t).to_string());
        let user = token.and_then(|t| auth::user_from_token(&console_app.db, &t));
        let Some(user) = user else {
            s.disconnect().ok();
            return;
        };
        set_sock(&console_app, &s, SockData { user: user.clone(), ..Default::default() });
        let app = console_app.clone();
        let user_join = user.clone();
        s.on("session:join", async move |s: SocketRef, Data(p): Data<Value>, ack: AckSender| {
            let session_id = p["sessionId"].as_str().unwrap_or("");
            let Some(sess) = app.db.get("SELECT * FROM sessions WHERE id = ?", &[Value::from(session_id)]) else {
                ack.send(&json!({ "error": "Session not found" })).ok();
                return;
            };
            if sess["tech_id"] != user_join["id"] && user_join["role"].as_str() != Some("admin") {
                ack.send(&json!({ "error": "Forbidden" })).ok();
                return;
            }
            s.join(room(session_id));
            if let Some(mut sd) = sock_data(&app, &s) {
                sd.session_id = Some(session_id.to_string());
                set_sock(&app, &s, sd);
            }
            let messages = app.db.all("SELECT * FROM messages WHERE session_id = ? ORDER BY id ASC", &[Value::from(session_id)]);
            let agent = active_socket(&app, session_id);
            let active_id = {
                let mut a = agents(&app);
                ensure_active(&mut a, session_id)
            };
            let agent_sd = agent.as_ref().and_then(|x| sock_data(&app, x));
            let device_id = active_id.or_else(|| sess["device_id"].as_str().map(str::to_string));
            let dev = device_id.as_ref().and_then(|id| app.db.get("SELECT hostname, kind, install_mode, name FROM devices WHERE id = ?", &[Value::from(id.clone())]));
            let features = session_workforce(&app, session_id);
            let can_stream = features.is_null() || (!features["disabled"].as_bool().unwrap_or(false) && features["remote"].as_bool().unwrap_or(true));
            if let Some(sock) = &agent {
                emit_sock(sock, "stream:config", &if can_stream { json!({ "enabled": true, "fps": 10, "quality": 80, "maxWidth": 1920 }) } else { json!({ "enabled": false }) });
            }
            emit_room(&app, "/console", room(session_id), "agent:online", &json!({ "deviceId": device_id, "name": dev.as_ref().map(|d| d["name"].clone()).unwrap_or(Value::Null) })).await;
            let last = agents(&app).frames.get(session_id).cloned();
            if let Some(f) = &last {
                emit_sock(&s, "frame", f);
            }
            app.db.log_event(Some(session_id), "tech.join", user_join["email"].as_str(), user_join["email"].as_str().unwrap_or("system"));
            ack.send(&json!({
                "ok": true, "messages": messages, "agentOnline": agent.is_some(), "activeDeviceId": device_id,
                "devices": device_list(&app, session_id), "monitors": agent_sd.as_ref().map(|x| x.monitors.clone()).unwrap_or(Value::Null),
                "info": agent_sd.as_ref().map(|x| x.info.clone()).unwrap_or(Value::Null),
                "kind": dev.as_ref().map(|d| d["kind"].clone()).unwrap_or(Value::Null),
                "status": sess["status"], "consent": sess["consent"].as_i64().unwrap_or(0) != 0,
                "consentState": device_id.as_deref().map(|id| consent_state(&app.db, id)).unwrap_or(Value::Null),
                "consentTextVersion": consent::current_version(), "installMode": dev.as_ref().and_then(|d| d["install_mode"].as_str()).unwrap_or("attended"),
                "workforce": sess["workforce"].as_i64().unwrap_or(0) != 0, "adminAccess": sess["admin_access"].as_i64().unwrap_or(0) != 0,
                "features": features, "sameHost": false, "lastFrame": Value::Null,
            })).ok();
        });
        let app = console_app.clone();
        s.on("session:leave", async move |s: SocketRef| {
            let Some(mut sd) = sock_data(&app, &s) else { return };
            if let Some(session) = sd.session_id.take() {
                s.leave(room(&session));
                set_sock(&app, &s, sd);
                stop_stream_if_idle(&app, &session).await;
            }
        });
        let app = console_app.clone();
        s.on("session:select-device", async move |s: SocketRef, Data(p): Data<Value>| {
            let Some(sd) = sock_data(&app, &s) else { return };
            let Some(session) = sd.session_id.clone() else { return };
            let Some(device_id) = p["deviceId"].as_str().map(str::to_string) else { return };
            {
                let mut a = agents(&app);
                let sa = session_agents(&mut a, &session);
                if !sa.devices.contains_key(&device_id) { return; }
                sa.active = Some(device_id.clone());
            }
            agents(&app).frames.remove(&session);
            let next = active_socket(&app, &session);
            let next_sd = next.as_ref().and_then(|x| sock_data(&app, x));
            let dev = app.db.get("SELECT hostname, kind, install_mode FROM devices WHERE id = ?", &[Value::from(device_id.clone())]);
            emit_room(&app, "/console", room(&session), "device:selected", &json!({
                "deviceId": device_id, "name": next_sd.as_ref().map(|x| x.device_name.clone()).unwrap_or_default(),
                "hostname": dev.as_ref().map(|d| d["hostname"].clone()).unwrap_or(Value::Null),
                "kind": dev.as_ref().map(|d| d["kind"].clone()).unwrap_or(Value::Null),
                "installMode": dev.as_ref().and_then(|d| d["install_mode"].as_str()).unwrap_or("attended"),
                "monitors": next_sd.as_ref().map(|x| x.monitors.clone()).unwrap_or(Value::Null),
                "info": next_sd.as_ref().map(|x| x.info.clone()).unwrap_or(Value::Null), "sameHost": false, "active": true,
            })).await;
            emit_room(&app, "/console", room(&session), "devices:updated", &Value::Array(device_list(&app, &session))).await;
            emit_room(&app, "/console", room(&session), "session:features", &json!({ "features": session_workforce(&app, &session) })).await;
            if let Some(sock) = next {
                emit_sock(&sock, "stream:config", &json!({ "enabled": true, "fps": 10, "quality": 80, "maxWidth": 1920 }));
            }
        });
        let app = console_app.clone();
        s.on("input", async move |s: SocketRef, d: Data<Value>| {
            let Some(sd) = sock_data(&app, &s) else { return };
            let Some(session) = sd.session_id else { return };
            if feature_blocked(&app, &s, Some("remote")) { return; }
            if consent_blocked(&app, Some(&session), "control") { return; }
            let Some(sess) = app.db.get("SELECT status FROM sessions WHERE id = ?", &[Value::from(session.clone())]) else { return };
            if sess["status"].as_str() != Some("active") { return; }
            if let Some(agent) = active_socket(&app, &session) {
                emit_sock(&agent, "input", &d.0);
            }
        });
        let user2 = user.clone();
        let app = console_app.clone();
        s.on("input:mode", async move |s: SocketRef, d: Data<Value>| {
            let Some(sd) = sock_data(&app, &s) else { return };
            let Some(session) = sd.session_id else { return };
            if feature_blocked(&app, &s, Some("remote")) { return; }
            if consent_blocked(&app, Some(&session), "control") { return; }
            let Some(sess) = app.db.get("SELECT status FROM sessions WHERE id = ?", &[Value::from(session.clone())]) else { return };
            if sess["status"].as_str() != Some("active") { return; }
            let mode = d.0["mode"].as_str().unwrap_or("parallel");
            if let Some(agent) = active_socket(&app, &session) {
                emit_sock(&agent, "input:mode", &json!({ "mode": mode }));
            }
        });
        let app = console_app.clone();
        s.on("chat", async move |s: SocketRef, d: Data<Value>| {
            let Some(sd) = sock_data(&app, &s) else { return };
            let Some(session) = sd.session_id else { return };
            let text = d.0["body"].as_str().unwrap_or("").chars().take(2000).collect::<String>();
            if text.is_empty() { return; }
            let ts = now();
            app.db.run("INSERT INTO messages (session_id, role, body, created_at) VALUES (?, 'tech', ?, ?)", &[Value::from(session.clone()), Value::from(text.clone()), Value::from(ts.clone())]);
            emit_room(&app, "/console", room(&session), "chat", &json!({ "role": "tech", "body": text, "created_at": ts })).await;
            let _ = user2;
        });
        let app = console_app.clone();
        s.on("stream:config", async move |s: SocketRef, d: Data<Value>| {
            let Some(sd) = sock_data(&app, &s) else { return };
            let Some(session) = sd.session_id else { return };
            if feature_blocked(&app, &s, Some("remote")) { return; }
            let Some(agent) = active_socket(&app, &session) else { return };
            if d.0["enabled"].as_bool() == Some(false) {
                emit_sock(&agent, "stream:config", &json!({ "enabled": false }));
                return;
            }
            let mut cfg = d.0.clone();
            if let Some(obj) = cfg.as_object_mut() { obj.remove("monitor"); }
            if !d.0["monitor"].is_null() { cfg["monitor"] = d.0["monitor"].clone(); }
            cfg["enabled"] = json!(true);
            emit_sock(&agent, "stream:config", &cfg);
        });
        let app = console_app.clone();
        let user3 = user.clone();
        s.on("cmd:run", async move |s: SocketRef, d: Data<Value>| {
            let Some(sd) = sock_data(&app, &s) else { return };
            let Some(session) = sd.session_id else { return };
            if feature_blocked(&app, &s, Some("commandLine")) { return; }
            if consent_blocked(&app, Some(&session), "command") { return; }
            let Some(agent) = active_socket(&app, &session) else { return };
            let command = d.0["command"].as_str().unwrap_or("").chars().take(4000).collect::<String>();
            if command.is_empty() { return; }
            app.db.log_event(Some(&session), "command.run", Some(&command.chars().take(500).collect::<String>()), user3["email"].as_str().unwrap_or("system"));
            emit_sock(&agent, "cmd:run", &json!({ "command": command }));
        });
        macro_rules! forward {
            ($event:literal, $feature:expr, $cap:expr, $log:expr) => {{
                let app = console_app.clone();
                let user = user.clone();
                s.on($event, async move |s: SocketRef, d: Data<Value>| {
                    let Some(sd) = sock_data(&app, &s) else { return };
                    let Some(session) = sd.session_id else { return };
                    if feature_blocked(&app, &s, $feature) { return; }
                    if consent_blocked(&app, Some(&session), $cap) { return; }
                    let Some(agent) = active_socket(&app, &session) else { return };
                    if let Some(detail) = $log {
                        let detail_text = detail.1(&d.0, &user);
                        app.db.log_event(Some(&session), detail.0, Some(&detail_text), user["email"].as_str().unwrap_or("system"));
                    }
                    emit_sock(&agent, $event, &d.0);
                });
            }};
        }
        forward!("file:upload:start", Some("files"), "files", Some(("file.sent", |d: &Value, _u: &Value| format!("{} ({} bytes)", d["name"].as_str().unwrap_or("file"), d["size"].as_i64().unwrap_or(0)))));
        forward!("file:upload:chunk", Some("files"), "files", None::<(&'static str, fn(&Value, &Value) -> String)>);
        forward!("file:upload:end", Some("files"), "files", None::<(&'static str, fn(&Value, &Value) -> String)>);
        forward!("file:get", Some("files"), "files", Some(("file.request", |d: &Value, _u: &Value| d["path"].as_str().unwrap_or("").to_string())));
        forward!("clipboard:set", Some("clipboard"), "clipboard", None::<(&'static str, fn(&Value, &Value) -> String)>);
        forward!("sys:action", None, "power", Some(("system.action", |d: &Value, _u: &Value| d["action"].as_str().unwrap_or("").to_string())));
        let app = console_app.clone();
        let user4 = user.clone();
        s.on("tool:run", async move |s: SocketRef, d: Data<Value>| {
            let Some(sd) = sock_data(&app, &s) else { return };
            let Some(session) = sd.session_id else { return };
            if feature_blocked(&app, &s, Some("commandLine")) { return; }
            if consent_blocked(&app, Some(&session), "command") { return; }
            let Some(agent) = active_socket(&app, &session) else { return };
            let Some(tool_id) = d.0["toolId"].as_str() else { return };
            let Some(tool) = app.db.get("SELECT * FROM tools WHERE id = ?", &[Value::from(tool_id)]) else { return };
            let filename = tool["filename"].as_str().unwrap_or("");
            let path = db::data_dir().join("tools").join(filename);
            let Ok(bytes) = std::fs::read(&path) else { return };
            app.db.log_event(Some(&session), "tool.run", tool["name"].as_str(), user4["email"].as_str().unwrap_or("system"));
            emit_sock(&agent, "tool:run", &json!({ "name": tool["name"], "data": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes) }));
        });
        let app = console_app.clone();
        s.on_disconnect(async move |s: SocketRef, _reason: socketioxide::socket::DisconnectReason| {
            let _ = app;
            let _ = s;
        });
    });
    let _ = agent_io;
}

async fn stop_stream_if_idle(app: &App, session: &str) {
    tokio::time::sleep(std::time::Duration::from_secs(4)).await;
    let agent = active_socket(app, session);
    if let Some(sock) = agent {
        emit_sock(&sock, "stream:config", &json!({ "enabled": false }));
    }
}

async fn end_session(app: &App, session: &str, reason: &str, actor: &str, notify: bool) {
    let Some(s) = app.db.get("SELECT * FROM sessions WHERE id = ?", &[Value::from(session)]) else { return };
    if s["status"].as_str() == Some("ended") { return; }
    app.db.run("UPDATE sessions SET status = 'ended', ended_at = ? WHERE id = ?", &[Value::from(now()), Value::from(session)]);
    app.db.log_event(Some(session), "session.end", Some(reason), actor);
    agents(app).frames.remove(session);
    if notify {
        emit_room(app, "/console", room(session), "session:ended", &json!({ "reason": reason })).await;
    }
    let socks: Vec<SocketRef> = {
        let mut a = agents(app);
        if let Some(sa) = a.by_session.remove(session) {
            sa.devices.into_values().collect()
        } else { vec![] }
    };
    for sock in socks {
        emit_sock(&sock, "session:ended", &json!({ "reason": reason }));
        sock.leave(room(session));
        if let Some(mut sd) = sock_data(app, &sock) {
            sd.session_id = None;
            set_sock(app, &sock, sd);
        }
    }
}
