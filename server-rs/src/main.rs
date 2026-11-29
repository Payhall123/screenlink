mod auth;
mod consent;
mod db;
mod download;
mod sio;
mod workforce;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, get_service, patch, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::SocketAddr;
use socketioxide::SocketIo;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use tower_http::services::{ServeDir, ServeFile};

use auth::AuthUser;
use db::{agent_dir, data_dir, now, public_dir, public_user, Db};

#[derive(Clone)]
struct App {
    db: Arc<Db>,
    started: Instant,
    io: Arc<OnceLock<SocketIo>>,
    agents: Arc<Mutex<sio::Agents>>,
}

#[tokio::main]
async fn main() {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt::init();
    let db_path = std::env::var("SCREENLINK_DB")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| data_dir().join("screenlink.db"));
    for d in ["tools", "monitor", "builds"] {
        std::fs::create_dir_all(data_dir().join(d)).ok();
    }
    let db = Arc::new(Db::open(&db_path).expect("open database"));
    let app = App {
        db,
        started: Instant::now(),
        io: Arc::new(OnceLock::new()),
        agents: Arc::new(Mutex::new(sio::Agents::default())),
    };
    let (sio_layer, io) = SocketIo::builder()
        .with_state(app.clone())
        .max_payload(8 * 1024 * 1024)
        .build_layer();
    let _ = app.io.set(io.clone());
    sio::register(io, app.clone());
    let public = public_dir();
    let agent = agent_dir();
    let router = Router::new()
        .route("/api/healthz", get(healthz))
        .route("/api/auth/status", get(auth_status))
        .route("/api/auth/login", post(auth_login))
        .route("/api/auth/api-key", post(auth_api_key))
        .route("/api/auth/logout", post(auth_logout))
        .route("/api/auth/me", get(auth_me))
        .route("/api/auth/password", post(auth_password))
        .route("/api/users", get(users_list).post(users_create))
        .route("/api/users/{id}", patch(users_update).delete(users_delete))
        .route("/api/users/{id}/reset-key", post(users_reset_key))
        .route("/api/stats", get(stats))
        .route("/api/devices", get(devices_list))
        .route("/api/devices/{id}", patch(device_rename).delete(device_delete))
        .route("/api/devices/{id}/reveal", post(device_reveal))
        .route("/api/devices/{id}/wake", post(device_wake))
        .route("/api/tools", get(tools_list).post(tools_upload))
        .route("/api/tools/{id}/download", get(tool_download))
        .route("/api/tools/{id}", delete(tool_delete))
        .route("/api/sessions", get(sessions_list).post(sessions_create))
        .route("/api/sessions/{id}", get(session_get))
        .route("/api/sessions/{id}/end", post(session_end))
        .route("/api/join/{code}", get(join_info))
        .route("/api/desktop/app", get(download::desktop_app))
        .route("/api/desktop/app.zip", get(download::desktop_app_zip))
        .route("/api/agent/app", get(download::agent_app))
        .route("/api/agent/app.zip", get(download::agent_app_zip))
        .route("/api/agent/install.ps1", get(download::agent_install))
.route("/api/agent/install.log", get(agent_trace))
        .route("/api/agent/session-app", get(download::session_app))
        .route("/api/agent/session-app.zip", get(download::session_app_zip))
        .route("/api/agent/session-app.hta", get(download::session_app_hta))
        .route("/api/agent/bulk-app.hta", get(download::bulk_app_hta))
        .route("/api/agent/bulk-app.exe", get(download::bulk_app_exe))
        .route("/api/devices/enroll-tokens", post(workforce::enroll_token_create))
        .route("/api/sessions/{id}/bulk-link", post(workforce::bulk_link))
        .route("/api/workforce", get(workforce::overview))
        .route("/api/workforce/policy", get(workforce::get_policy).put(workforce::put_policy))
        .route("/api/workforce/samples", get(workforce::samples))
        .route("/api/workforce/samples/{id}/screenshot", get(workforce::sample_shot))
        .route("/api/workforce/employees", post(workforce::employees_create))
        .route("/api/workforce/employees/{id}", get(workforce::employee_get).delete(workforce::employee_delete))
        .route("/api/workforce/employees/{id}/features", patch(workforce::employee_features))
        .route("/api/workforce/employees/{id}/start", post(workforce::employee_start))
        .route("/api/workforce/employees/{id}/stop", post(workforce::employee_stop))
        .route("/api/workforce/employees/{id}/support", post(workforce::employee_support))
        .route("/api/workforce/employees/{id}/action", post(workforce::employee_action))
        .route("/api/workforce/install-link", post(workforce::install_link))
        .route("/api/reports/workforce.csv", get(workforce::workforce_csv))
        .route("/api/events", get(events_list))
        .route("/api/reports/sessions.csv", get(sessions_csv))
        .route("/login", get_service(ServeFile::new(public.join("login.html"))))
        .route("/app", get_service(ServeFile::new(public.join("app.html"))))
        .route("/download", get_service(ServeFile::new(public.join("download.html"))))
        .route("/join/{code}", get_service(ServeFile::new(public.join("join.html"))))
        .route("/", get_service(ServeFile::new(public.join("index.html"))))
        .fallback_service(ServeDir::new(public).append_index_html_on_directories(true))
        .layer(DefaultBodyLimit::max(128 * 1024 * 1024))
        .layer(sio_layer)
        .with_state(app);
    let _ = agent;
    let port = std::env::var("PORT").unwrap_or_else(|_| "3000".into());
    let host = std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".into());
    let addr: SocketAddr = format!("{host}:{port}").parse().expect("addr");
    tracing::info!("screenlink-rs listening on {addr}");
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    axum::serve(listener, router).await.unwrap();
}

async fn healthz(State(app): State<App>) -> Json<Value> {
    Json(json!({ "ok": true, "uptime": app.started.elapsed().as_secs_f64() }))
}

async fn auth_status(State(app): State<App>, headers: HeaderMap) -> Json<Value> {
    let user = auth::user_from_headers(&app.db, &headers);
    Json(json!({
        "authenticated": user.is_some(),
        "user": user.as_ref().map(public_user).unwrap_or(Value::Null),
    }))
}

fn cookie_response(db: &Db, user: &Value, body: Value) -> Response {
    let (_token, cookie) = auth::issue(db, user);
    let mut res = Json(body).into_response();
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        res.headers_mut().insert(header::SET_COOKIE, v);
    }
    res
}

async fn auth_login(State(app): State<App>, Json(body): Json<Value>) -> Response {
    let email = body["email"].as_str().unwrap_or("");
    let password = body["password"].as_str().unwrap_or("");
    let Some(user) = auth::login(&app.db, email, password) else {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Invalid email or password" }))).into_response();
    };
    app.db.log_event(None, "auth.login", Some(&format!("{} signed in", user["email"].as_str().unwrap_or(""))), user["email"].as_str().unwrap_or("system"));
    cookie_response(&app.db, &user, json!({ "user": public_user(&user) }))
}

async fn auth_api_key(State(app): State<App>, Json(body): Json<Value>) -> Response {
    let email = body["email"].as_str().unwrap_or("");
    let key = body["apiKey"].as_str().unwrap_or("");
    if email.is_empty() || key.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "Email and API key required" }))).into_response();
    }
    let Some(user) = auth::api_key_login(&app.db, email, key) else {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "Invalid email or API key" }))).into_response();
    };
    app.db.log_event(None, "auth.api-key", Some(&format!("{} signed in with API key", user["email"].as_str().unwrap_or(""))), user["email"].as_str().unwrap_or("system"));
    cookie_response(&app.db, &user, json!({ "user": public_user(&user) }))
}

async fn auth_logout() -> Response {
    let mut res = Json(json!({ "ok": true })).into_response();
    if let Ok(v) = HeaderValue::from_str(&auth::clear_cookie()) {
        res.headers_mut().insert(header::SET_COOKIE, v);
    }
    res
}

async fn auth_me(user: AuthUser) -> Json<Value> {
    Json(json!({ "user": public_user(&user.0) }))
}

async fn auth_password(State(app): State<App>, user: AuthUser, Json(body): Json<Value>) -> Response {
    let current = body["current"].as_str().unwrap_or("");
    let next = body["next"].as_str().unwrap_or("");
    let hash = user.0["password_hash"].as_str().unwrap_or("");
    if !bcrypt::verify(current, hash).unwrap_or(false) {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "Current password is incorrect" }))).into_response();
    }
    if next.len() < 8 {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "New password must be at least 8 characters" }))).into_response();
    }
    let new_hash = bcrypt::hash(next, 10).unwrap_or_default();
    app.db.run("UPDATE users SET password_hash = ? WHERE id = ?", &[Value::from(new_hash), user.0["id"].clone()]);
    app.db.log_event(None, "auth.password", Some(&format!("{} changed password", user.0["email"].as_str().unwrap_or(""))), user.0["email"].as_str().unwrap_or("system"));
    Json(json!({ "ok": true })).into_response()
}

fn require_admin(user: &Value) -> Result<(), Response> {
    if user["role"].as_str() == Some("admin") {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, Json(json!({ "error": "Administrator access required" }))).into_response())
    }
}

fn user_view(u: &Value) -> Value {
    json!({
        "id": u["id"], "email": u["email"], "name": u["name"], "role": u["role"],
        "workforceAccess": u["role"] == "admin" || u["workforce_access"].as_i64().unwrap_or(0) != 0,
        "hasKey": !u["api_key"].as_str().unwrap_or("").is_empty(),
        "apiKey": u["api_key"].as_str().unwrap_or(""),
        "createdAt": u["created_at"], "updatedAt": u["updated_at"],
    })
}

fn new_api_key() -> String {
    format!("slk_{}", db::new_token()[..48].to_string())
}

async fn users_list(State(app): State<App>, user: AuthUser) -> Response {
    if let Err(r) = require_admin(&user.0) { return r; }
    let users = app.db.all("SELECT * FROM users ORDER BY created_at", &[]);
    Json(json!({ "users": users.iter().map(user_view).collect::<Vec<_>>() })).into_response()
}

async fn users_create(State(app): State<App>, user: AuthUser, Json(body): Json<Value>) -> Response {
    if let Err(r) = require_admin(&user.0) { return r; }
    let email = body["email"].as_str().unwrap_or("").trim().to_lowercase();
    let name = body["name"].as_str().unwrap_or("").trim().chars().take(120).collect::<String>();
    let role = if body["role"].as_str() == Some("admin") { "admin" } else { "tech" };
    let wf = body["workforceAccess"].as_bool().unwrap_or(false);
    if email.is_empty() || !email.contains('@') {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "A valid email is required" }))).into_response();
    }
    if app.db.get("SELECT id FROM users WHERE email = ?", &[Value::from(email.clone())]).is_some() {
        return (StatusCode::CONFLICT, Json(json!({ "error": "A user with this email already exists" }))).into_response();
    }
    let id = uuid::Uuid::new_v4().to_string();
    let api_key = new_api_key();
    let hash = bcrypt::hash(uuid::Uuid::new_v4().to_string(), 10).unwrap_or_default();
    app.db.run(
        "INSERT INTO users (id, email, name, password_hash, api_key, role, workforce_access, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        &[Value::from(id.clone()), Value::from(email.clone()), Value::from(name.clone()), Value::from(hash), Value::from(api_key.clone()), Value::from(role), Value::from(if wf {1} else {0}), Value::from(now())],
    );
    app.db.log_event(None, "user.created", Some(&format!("Admin created user {email}")), user.0["email"].as_str().unwrap_or("system"));
    (StatusCode::CREATED, Json(json!({
        "user": {"id": id, "email": email, "name": name, "role": role, "workforceAccess": role == "admin" || wf, "hasKey": true, "apiKey": api_key, "createdAt": now()},
        "apiKey": api_key,
    }))).into_response()
}

async fn users_update(State(app): State<App>, user: AuthUser, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    if let Err(r) = require_admin(&user.0) { return r; }
    let Some(u) = app.db.get("SELECT * FROM users WHERE id = ?", &[Value::from(id.clone())]) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "User not found" }))).into_response();
    };
    let mut sets = vec![];
    let mut ps = vec![];
    if let Some(name) = body["name"].as_str() {
        sets.push("name = ?");
        ps.push(Value::from(name.trim().chars().take(120).collect::<String>()));
    }
    if let Some(role) = body["role"].as_str() {
        if u["id"] == user.0["id"] && role != "admin" {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": "You cannot remove your own administrator role" }))).into_response();
        }
        sets.push("role = ?");
        ps.push(Value::from(if role == "admin" { "admin" } else { "tech" }));
    }
    if let Some(wf) = body["workforceAccess"].as_bool() {
        sets.push("workforce_access = ?");
        ps.push(Value::from(if wf { 1 } else { 0 }));
    }
    if sets.is_empty() {
        return Json(json!({ "ok": true })).into_response();
    }
    sets.push("updated_at = ?");
    ps.push(Value::from(now()));
    ps.push(Value::from(id.clone()));
    let sql = format!("UPDATE users SET {} WHERE id = ?", sets.join(", "));
    app.db.run(&sql, &ps);
    app.db.log_event(None, "user.updated", Some(&format!("Admin updated {}", u["email"].as_str().unwrap_or(""))), user.0["email"].as_str().unwrap_or("system"));
    Json(json!({ "user": user_view(&app.db.get("SELECT * FROM users WHERE id = ?", &[Value::from(id)]).unwrap_or(Value::Null)) })).into_response()
}

async fn users_reset_key(State(app): State<App>, user: AuthUser, Path(id): Path<String>) -> Response {
    if let Err(r) = require_admin(&user.0) { return r; }
    let Some(u) = app.db.get("SELECT * FROM users WHERE id = ?", &[Value::from(id.clone())]) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "User not found" }))).into_response();
    };
    let key = new_api_key();
    app.db.run("UPDATE users SET api_key = ?, updated_at = ? WHERE id = ?", &[Value::from(key.clone()), Value::from(now()), Value::from(id)]);
    app.db.log_event(None, "user.key-reset", Some(&format!("Admin rotated API key for {}", u["email"].as_str().unwrap_or(""))), user.0["email"].as_str().unwrap_or("system"));
    Json(json!({ "apiKey": key })).into_response()
}

async fn users_delete(State(app): State<App>, user: AuthUser, Path(id): Path<String>) -> Response {
    if let Err(r) = require_admin(&user.0) { return r; }
    if id == user.0["id"].as_str().unwrap_or("") {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "You cannot delete your own account" }))).into_response();
    }
    let Some(u) = app.db.get("SELECT id, email FROM users WHERE id = ?", &[Value::from(id.clone())]) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "User not found" }))).into_response();
    };
    app.db.run("DELETE FROM users WHERE id = ?", &[Value::from(id)]);
    app.db.log_event(None, "user.deleted", Some(&format!("Admin deleted {}", u["email"].as_str().unwrap_or(""))), user.0["email"].as_str().unwrap_or("system"));
    Json(json!({ "ok": true })).into_response()
}

async fn stats(State(app): State<App>, _user: AuthUser) -> Json<Value> {
    let online = app.db.get("SELECT COUNT(*) AS n FROM devices WHERE status = 'online'", &[]).and_then(|v| v["n"].as_i64()).unwrap_or(0);
    let active = app.db.get("SELECT COUNT(*) AS n FROM sessions WHERE status IN ('waiting','active')", &[]).and_then(|v| v["n"].as_i64()).unwrap_or(0);
    let devices = app.db.get("SELECT COUNT(*) AS n FROM devices", &[]).and_then(|v| v["n"].as_i64()).unwrap_or(0);
    let completed = app.db.get("SELECT COUNT(*) AS n FROM sessions WHERE status = 'ended'", &[]).and_then(|v| v["n"].as_i64()).unwrap_or(0);
    let today = chrono::Utc::now().date_naive().and_hms_opt(0,0,0).unwrap().and_utc().to_rfc3339();
    let sessions_today = app.db.get("SELECT COUNT(*) AS n FROM sessions WHERE created_at >= ?", &[Value::from(today)]).and_then(|v| v["n"].as_i64()).unwrap_or(0);
    Json(json!({ "online": online, "active": active, "sessionsToday": sessions_today, "devices": devices, "completed": completed }))
}

fn consent_state(db: &Db, device_id: &str) -> Value {
    let Some(row) = db.get("SELECT * FROM consents WHERE device_id = ? ORDER BY id DESC LIMIT 1", &[Value::from(device_id)]) else {
        return Value::Null;
    };
    json!({
        "id": row["id"], "method": row["method"], "state": row["state"],
        "textVersion": row["text_version"], "textSha256": row["text_sha256"],
        "attestedBy": row["attested_by"], "policyVersion": row["policy_version"],
        "grantedAt": row["granted_at"], "createdAt": row["created_at"],
    })
}

async fn devices_list(State(app): State<App>, _user: AuthUser) -> Json<Value> {
    let rows = app.db.all("SELECT * FROM devices ORDER BY status DESC, last_seen DESC", &[]);
    let devices = rows.iter().map(|d| {
        let id = d["id"].as_str().unwrap_or("");
        json!({
            "id": d["id"], "name": d["name"], "hostname": d["hostname"], "os": d["os"], "arch": d["arch"],
            "kind": d["kind"], "unattended": d["unattended"].as_i64().unwrap_or(0) != 0,
            "status": d["status"], "lastSeen": d["last_seen"], "mac": d["mac"], "createdAt": d["created_at"],
            "installMode": d["install_mode"].as_str().unwrap_or("attended"),
            "revoked": !d["revoked_at"].is_null(), "revokedAt": d["revoked_at"],
            "consent": consent_state(&app.db, id),
        })
    }).collect::<Vec<_>>();
    Json(json!({ "devices": devices }))
}

async fn device_rename(State(app): State<App>, user: AuthUser, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    let Some(d) = app.db.get("SELECT * FROM devices WHERE id = ?", &[Value::from(id.clone())]) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Device not found" }))).into_response();
    };
    let name = body["name"].as_str().unwrap_or("").trim().chars().take(80).collect::<String>();
    if name.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "Name required" }))).into_response();
    }
    app.db.run("UPDATE devices SET name = ? WHERE id = ?", &[Value::from(name.clone()), Value::from(id)]);
    app.db.log_event(None, "device.rename", Some(&format!("{} -> {name}", d["name"].as_str().unwrap_or(""))), user.0["email"].as_str().unwrap_or("system"));
    Json(json!({ "ok": true })).into_response()
}

async fn device_delete(State(app): State<App>, user: AuthUser, Path(id): Path<String>) -> Response {
    let Some(d) = app.db.get("SELECT * FROM devices WHERE id = ?", &[Value::from(id.clone())]) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Device not found" }))).into_response();
    };
    app.db.run("DELETE FROM devices WHERE id = ?", &[Value::from(id)]);
    app.db.log_event(None, "device.delete", d["name"].as_str(), user.0["email"].as_str().unwrap_or("system"));
    Json(json!({ "ok": true })).into_response()
}

fn session_view(row: &Value) -> Value {
    json!({
        "id": row["id"], "code": row["code"], "deviceId": row["device_id"], "techId": row["tech_id"],
        "status": row["status"], "consent": row["consent"].as_i64().unwrap_or(0) != 0,
        "note": row["note"], "workforce": row["workforce"].as_i64().unwrap_or(0) != 0,
        "adminAccess": row["admin_access"].as_i64().unwrap_or(0) != 0,
        "deviceCount": row["device_count"].as_i64().unwrap_or(0),
        "createdAt": row["created_at"], "endedAt": row["ended_at"],
        "deviceName": row["device_name"], "techName": row["tech_name"],
    })
}

fn session_row(db: &Db, id: &str) -> Option<Value> {
    db.get(
        "SELECT s.*, d.name AS device_name, u.name AS tech_name, (SELECT COUNT(*) FROM session_devices sd WHERE sd.session_id = s.id) AS device_count FROM sessions s LEFT JOIN devices d ON d.id = s.device_id LEFT JOIN users u ON u.id = s.tech_id WHERE s.id = ?",
        &[Value::from(id)],
    )
}

fn unique_code(db: &Db) -> String {
    loop {
        let code = db::new_code();
        if db.get("SELECT id FROM sessions WHERE code = ?", &[Value::from(code.clone())]).is_none() {
            return code;
        }
    }
}

/// Install-stage beacon. The installer runs in a hidden window, so when it
/// fails the endpoint looks like it did nothing. Each stage calls this and the
/// result shows up in the console event feed.
async fn agent_trace(State(app): State<App>, Query(q): Query<HashMap<String, String>>) -> StatusCode {
    let clean = |k: &str, n: usize| {
        q.get(k)
            .map(|v| v.chars().filter(|c| !c.is_control()).take(n).collect::<String>())
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let stage = {
        let s = clean("stage", 40);
        if s.is_empty() { "unknown".to_string() } else { s }
    };
    let code = clean("code", 24).to_uppercase();
    let host = clean("host", 80);
    let msg = clean("msg", 240);
    let sid = if code.is_empty() {
        None
    } else {
        app.db
            .get("SELECT id FROM sessions WHERE code = ?", &[Value::from(code)])
            .and_then(|s| s["id"].as_str().map(str::to_string))
    };
    let detail = format!("{host} {msg}").trim().to_string();
    app.db.log_event(
        sid.as_deref(),
        &format!("install.{stage}"),
        if detail.is_empty() { None } else { Some(detail.as_str()) },
        "installer",
    );
    StatusCode::NO_CONTENT
}

async fn sessions_list(State(app): State<App>, _user: AuthUser, Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    let limit = q.get("limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(50).clamp(1, 200);
    let rows = app.db.all(
        "SELECT s.*, d.name AS device_name, u.name AS tech_name, (SELECT COUNT(*) FROM session_devices sd WHERE sd.session_id = s.id) AS device_count FROM sessions s LEFT JOIN devices d ON d.id = s.device_id LEFT JOIN users u ON u.id = s.tech_id ORDER BY s.created_at DESC LIMIT ?",
        &[Value::from(limit)],
    );
    Json(json!({ "sessions": rows.iter().map(session_view).collect::<Vec<_>>() }))
}

async fn sessions_create(State(app): State<App>, user: AuthUser, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    // Session type is chosen up front: "single" (one endpoint) or "bulk"
    // (a workforce roster of many endpoints in one session).
    let bulk = body["mode"].as_str() == Some("bulk");
    let org = body["org"].as_str().unwrap_or("").trim().chars().take(120).collect::<String>();
    if bulk {
        let admin = user.0["role"].as_str() == Some("admin");
        let allowed = admin || user.0["workforce_access"].as_i64().unwrap_or(0) != 0;
        if !allowed {
            return (StatusCode::FORBIDDEN, Json(json!({ "error": "Workforce access required" }))).into_response();
        }
        if org.is_empty() {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": "Organization name required for a bulk session" }))).into_response();
        }
    }
    let device_id = if bulk { None } else { body["deviceId"].as_str().map(str::to_string) };
    let note = body["note"].as_str().unwrap_or("").chars().take(300).collect::<String>();
    let mut pre = false;
    if let Some(did) = &device_id {
        let Some(d) = app.db.get("SELECT * FROM devices WHERE id = ?", &[Value::from(did.clone())]) else {
            return (StatusCode::NOT_FOUND, Json(json!({ "error": "Device not found" }))).into_response();
        };
        let emp = app.db.get("SELECT * FROM employees WHERE device_id = ?", &[Value::from(did.clone())]);
        if emp.as_ref().and_then(|e| e["disabled"].as_i64()).unwrap_or(0) != 0 {
            return (StatusCode::CONFLICT, Json(json!({ "error": "This device is disabled by Workforce." }))).into_response();
        }
        if let Some(e) = emp {
            if e["allow_remote"].as_i64().unwrap_or(1) == 0 {
                return (StatusCode::FORBIDDEN, Json(json!({ "error": "Remote control is disabled for this employee." }))).into_response();
            }
        }
        let c = consent_state(&app.db, did);
        pre = c["state"].as_str() == Some("granted");
        let _ = d;
    }
    let id = uuid::Uuid::new_v4().to_string();
    let code = unique_code(&app.db);
    app.db.run(
        "INSERT INTO sessions (id, code, device_id, tech_id, status, consent, note, created_at) VALUES (?, ?, ?, ?, ?, 0, ?, ?)",
        &[Value::from(id.clone()), Value::from(code.clone()), device_id.clone().map(Value::from).unwrap_or(Value::Null), user.0["id"].clone(), Value::from(if pre { "active" } else { "waiting" }), Value::from(note.clone()), Value::from(now())],
    );
    app.db.log_event(Some(&id), "session.create", device_id.as_deref().map(|_| "Device session"), user.0["email"].as_str().unwrap_or("system"));
    if !bulk {
        return Json(json!({ "session": session_view(&session_row(&app.db, &id).unwrap_or(Value::Null)) })).into_response();
    }
    // Bulk: mark the session as a workforce roster and hand back the enrolment
    // links immediately, so the technician never has to "convert" it later.
    app.db.run("UPDATE sessions SET workforce = 1 WHERE id = ?", &[Value::from(id.clone())]);
    let max = body["maxDevices"].as_i64().unwrap_or(100).clamp(1, 1000);
    let hours = body["expiresInHours"].as_i64().unwrap_or(72).clamp(1, 24 * 90);
    let actor = user.0["email"].as_str().unwrap_or("administrator");
    let origin = download::server_url(&headers);
    let links = crate::workforce::bulk_links(&app, &origin, actor, &code, &org, max, hours);
    app.db.log_event(Some(&id), "bulk.link", Some(&format!("{org} · ≤{max} devices")), actor);
    Json(json!({
        "session": session_view(&session_row(&app.db, &id).unwrap_or(Value::Null)),
        "bulk": links,
    })).into_response()
}

async fn session_get(State(app): State<App>, user: AuthUser, Path(id): Path<String>) -> Response {
    let Some(s) = session_row(&app.db, &id) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Session not found" }))).into_response();
    };
    if s["tech_id"] != user.0["id"] && user.0["role"].as_str() != Some("admin") {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "Forbidden" }))).into_response();
    }
    let messages = app.db.all("SELECT * FROM messages WHERE session_id = ? ORDER BY id ASC", &[Value::from(id.clone())]);
    let events = app.db.all("SELECT * FROM events WHERE session_id = ? ORDER BY id ASC", &[Value::from(id)]);
    Json(json!({ "session": session_view(&s), "messages": messages, "events": events })).into_response()
}

async fn session_end(State(app): State<App>, user: AuthUser, Path(id): Path<String>) -> Response {
    let Some(s) = app.db.get("SELECT * FROM sessions WHERE id = ?", &[Value::from(id.clone())]) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Session not found" }))).into_response();
    };
    if s["tech_id"] != user.0["id"] && user.0["role"].as_str() != Some("admin") {
        return (StatusCode::FORBIDDEN, Json(json!({ "error": "Forbidden" }))).into_response();
    }
    app.db.run("UPDATE sessions SET status = 'ended', ended_at = ? WHERE id = ?", &[Value::from(now()), Value::from(id.clone())]);
    app.db.log_event(Some(&id), "session.end", Some("Ended by technician"), user.0["email"].as_str().unwrap_or("system"));
    Json(json!({ "ok": true })).into_response()
}

async fn join_info(State(app): State<App>, Path(code): Path<String>) -> Response {
    let code = code.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>();
    let Some(s) = app.db.get(
        "SELECT s.*, u.name AS tech_name FROM sessions s LEFT JOIN users u ON u.id = s.tech_id WHERE s.code = ?",
        &[Value::from(code)],
    ) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Session not found. Check the code and try again." }))).into_response();
    };
    Json(json!({
        "code": s["code"], "status": s["status"],
        "techName": s["tech_name"].as_str().unwrap_or("A technician"),
        "note": s["note"].as_str().unwrap_or(""), "createdAt": s["created_at"],
    })).into_response()
}

async fn sessions_csv(State(app): State<App>, _user: AuthUser) -> Response {
    let rows = app.db.all(
        "SELECT s.code, s.status, s.note, s.created_at, s.ended_at, d.name AS device, u.name AS tech FROM sessions s LEFT JOIN devices d ON d.id = s.device_id LEFT JOIN users u ON u.id = s.tech_id ORDER BY s.created_at DESC",
        &[],
    );
    let esc = |v: &Value| format!("\"{}\"", v.as_str().unwrap_or("").replace('"', "\"\""));
    let mut lines = vec!["code,status,device,tech,note,started_at,ended_at".to_string()];
    for r in rows {
        lines.push([r["code"].clone(), r["status"].clone(), r["device"].clone(), r["tech"].clone(), r["note"].clone(), r["created_at"].clone(), r["ended_at"].clone()].iter().map(esc).collect::<Vec<_>>().join(","));
    }
    (
        [(header::CONTENT_TYPE, "text/csv"), (header::CONTENT_DISPOSITION, "attachment; filename=\"screenlink-sessions.csv\"")],
        lines.join("\n"),
    ).into_response()
}

async fn events_list(State(app): State<App>, _user: AuthUser, Query(q): Query<HashMap<String, String>>) -> Json<Value> {
    let limit = q.get("limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(100).clamp(1, 500);
    Json(json!({ "events": app.db.all("SELECT * FROM events ORDER BY id DESC LIMIT ?", &[Value::from(limit)]) }))
}

async fn device_reveal(State(app): State<App>, _user: AuthUser, Path(id): Path<String>) -> Response {
    let Some(d) = app.db.get("SELECT id, name FROM devices WHERE id = ?", &[Value::from(id.clone())]) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Device not found" }))).into_response();
    };
    let delivered = sio::emit_device(&app, &id, "reveal", &json!({ "deviceId": id }));
    app.db.log_event(None, "agent.reveal", d["name"].as_str(), "console");
    Json(json!({ "ok": true, "delivered": delivered })).into_response()
}

fn mac_bytes(mac: &str) -> Option<[u8; 6]> {
    let hex: String = mac.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 12 {
        return None;
    }
    let mut out = [0u8; 6];
    for i in 0..6 {
        out[i] = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

async fn device_wake(State(app): State<App>, user: AuthUser, Path(id): Path<String>) -> Response {
    let Some(d) = app.db.get("SELECT mac, name FROM devices WHERE id = ?", &[Value::from(id.clone())]) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Device not found" }))).into_response();
    };
    let Some(mac) = mac_bytes(d["mac"].as_str().unwrap_or("")) else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "Device has no MAC address on record" }))).into_response();
    };
    let mut pkt = vec![0xffu8; 6];
    for _ in 0..16 {
        pkt.extend_from_slice(&mac);
    }
    let sent = std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.set_broadcast(true)?;
            for _ in 0..3 {
                s.send_to(&pkt, "255.255.255.255:9")?;
            }
            Ok(())
        })
        .is_ok();
    if sent {
        app.db.log_event(None, "device.wake", d["name"].as_str(), user.0["email"].as_str().unwrap_or("system"));
    }
    Json(json!({ "ok": sent })).into_response()
}

fn safe_filename(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' })
        .take(80)
        .collect();
    if clean.is_empty() { "tool".into() } else { clean }
}

async fn tools_list(State(app): State<App>, _user: AuthUser) -> Json<Value> {
    Json(json!({ "tools": app.db.all("SELECT * FROM tools ORDER BY created_at DESC", &[]) }))
}

async fn tools_upload(
    State(app): State<App>,
    user: AuthUser,
    Query(q): Query<HashMap<String, String>>,
    body: Bytes,
) -> Response {
    let name = q.get("name").map(|n| n.trim().chars().take(200).collect::<String>()).unwrap_or_default();
    if name.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "name query parameter required" }))).into_response();
    }
    if body.is_empty() || body.len() > 100 * 1024 * 1024 {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "Tool must be between 1 byte and 100 MB" }))).into_response();
    }
    let id = uuid::Uuid::new_v4().to_string();
    let filename = format!("{}-{}", &id[..8], safe_filename(&name));
    let dir = db::data_dir().join("tools");
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(&filename), &body)) {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("Could not store tool: {e}") }))).into_response();
    }
    app.db.run(
        "INSERT INTO tools (id, name, filename, size, uploaded_by, created_at) VALUES (?, ?, ?, ?, ?, ?)",
        &[
            Value::from(id.clone()), Value::from(name.clone()), Value::from(filename),
            Value::from(body.len() as i64), Value::from(user.0["email"].as_str().unwrap_or("")), Value::from(now()),
        ],
    );
    app.db.log_event(None, "tool.upload", Some(&name), user.0["email"].as_str().unwrap_or("system"));
    let tool = app.db.get("SELECT * FROM tools WHERE id = ?", &[Value::from(id)]).unwrap_or(Value::Null);
    (StatusCode::CREATED, Json(json!({ "tool": tool }))).into_response()
}

async fn tool_row(app: &App, id: &str) -> Option<Value> {
    app.db.get("SELECT * FROM tools WHERE id = ?", &[Value::from(id)])
}

async fn tool_download(State(app): State<App>, _user: AuthUser, Path(id): Path<String>) -> Response {
    let Some(t) = tool_row(&app, &id).await else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Tool not found" }))).into_response();
    };
    let path = db::data_dir().join("tools").join(t["filename"].as_str().unwrap_or(""));
    match std::fs::read(&path) {
        Ok(bytes) => {
            let name = t["name"].as_str().unwrap_or("tool");
            let mut res = bytes.into_response();
            let h = res.headers_mut();
            h.insert(header::CONTENT_TYPE, header::HeaderValue::from_static("application/octet-stream"));
            if let Ok(v) = header::HeaderValue::from_str(&format!("attachment; filename=\"{}\"", name.replace('"', ""))) {
                h.insert(header::CONTENT_DISPOSITION, v);
            }
            res
        }
        Err(_) => (StatusCode::NOT_FOUND, Json(json!({ "error": "Tool file missing" }))).into_response(),
    }
}

async fn tool_delete(State(app): State<App>, user: AuthUser, Path(id): Path<String>) -> Response {
    let Some(t) = tool_row(&app, &id).await else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "Tool not found" }))).into_response();
    };
    let path = db::data_dir().join("tools").join(t["filename"].as_str().unwrap_or(""));
    let _ = std::fs::remove_file(&path);
    app.db.run("DELETE FROM tools WHERE id = ?", &[Value::from(id)]);
    app.db.log_event(None, "tool.delete", t["name"].as_str(), user.0["email"].as_str().unwrap_or("system"));
    Json(json!({ "ok": true })).into_response()
}
