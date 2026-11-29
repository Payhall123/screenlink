use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::auth::AuthUser;
use crate::db::{self, now};
use crate::download;
use crate::sio;
use crate::App;

fn guard(user: &Value) -> Result<(), Response> {
    if user["role"].as_str() == Some("admin") || user["workforce_access"].as_i64().unwrap_or(0) != 0 {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, Json(json!({ "error": "Workforce access required" }))).into_response())
    }
}

fn bad(status: StatusCode, msg: &str) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}

fn employee_row(app: &App, id: &str) -> Option<Value> {
    app.db.get("SELECT * FROM employees WHERE id = ?", &[Value::from(id)])
}

fn policy(app: &App) -> Value {
    sio::monitor_policy(app)
}

fn device_of(app: &App, device_id: &str) -> Option<Value> {
    app.db.get("SELECT * FROM devices WHERE id = ?", &[Value::from(device_id)])
}

pub fn employee_view(app: &App, e: &Value) -> Value {
    let device_id = e["device_id"].as_str().unwrap_or("");
    let d = device_of(app, device_id);
    let pol = policy(app);
    let accepted = sio::workforce_policy_accepted(e, &pol);
    let disabled = e["disabled"].as_i64().unwrap_or(0) != 0;
    let online = d.as_ref().map(|x| x["status"].as_str() == Some("online")).unwrap_or(false);
    let allow_remote = e["allow_remote"].as_i64().unwrap_or(1) != 0;
    let monitored = e["monitored"].as_i64().unwrap_or(0) != 0;
    json!({
        "id": e["id"], "deviceId": e["device_id"], "name": e["name"],
        "email": e["email"], "department": e["department"], "jobRole": e["job_role"],
        "deviceName": d.as_ref().map(|x| x["name"].clone()).unwrap_or(Value::Null),
        "hostname": d.as_ref().map(|x| x["hostname"].clone()).unwrap_or(Value::Null),
        "status": d.as_ref().map(|x| x["status"].clone()).unwrap_or(json!("offline")),
        "kind": d.as_ref().map(|x| x["kind"].clone()).unwrap_or(Value::Null),
        "monitored": monitored, "disabled": disabled, "disabledAt": e["disabled_at"],
        "lastAction": e["last_action"], "createdAt": e["created_at"],
        "consentAt": e["consent_at"], "consentMethod": e["consent_method"],
        "consentedBy": e["consent_actor"],
        "policyVersion": e["policy_version"], "policyCurrent": accepted,
        "awaitingConsent": monitored && e["consent_at"].is_null(),
        "features": {
            "remote": e["allow_remote"].as_i64().unwrap_or(1) != 0,
            "files": e["allow_files"].as_i64().unwrap_or(1) != 0,
            "commandLine": e["allow_cmd"].as_i64().unwrap_or(1) != 0,
            "clipboard": e["allow_clipboard"].as_i64().unwrap_or(1) != 0,
            "quiet": e["quiet"].as_i64().unwrap_or(0) != 0,
        },
        "quiet": e["quiet"].as_i64().unwrap_or(0) != 0,
        "supportReady": !disabled && accepted && allow_remote && online,
    })
}

pub fn sample_view(row: &Value) -> Value {
    let id = row["id"].as_i64().unwrap_or(0);
    json!({
        "id": id, "employeeId": row["employee_id"], "employeeName": row["employee_name"],
        "deviceId": row["device_id"], "capturedAt": row["captured_at"],
        "active": row["active"].as_i64().unwrap_or(1) != 0,
        "idleSeconds": row["idle_seconds"], "foregroundApp": row["foreground_app"],
        "foregroundTitle": row["foreground_title"],
        "screenshotUrl": if row["screenshot"].as_str().unwrap_or("").is_empty() { Value::Null } else { json!(format!("/api/workforce/samples/{id}/screenshot")) },
        "width": row["width"], "height": row["height"],
    })
}

pub fn sample_view_pub(row: &Value) -> Value {
    sample_view(row)
}

fn samples_query(app: &App, q: &HashMap<String, String>) -> Vec<Value> {
    let limit = q.get("limit").and_then(|v| v.parse::<i64>().ok()).unwrap_or(40).clamp(1, 200);
    let emp = q.get("employeeId").cloned();
    let (sql, ps) = if let Some(eid) = emp {
        (
            "SELECT ms.*, e.name AS employee_name FROM monitor_samples ms LEFT JOIN employees e ON e.id = ms.employee_id WHERE ms.employee_id = ? ORDER BY ms.captured_at DESC, ms.id DESC LIMIT ?",
            vec![Value::from(eid), Value::from(limit)],
        )
    } else {
        (
            "SELECT ms.*, e.name AS employee_name FROM monitor_samples ms LEFT JOIN employees e ON e.id = ms.employee_id ORDER BY ms.captured_at DESC, ms.id DESC LIMIT ?",
            vec![Value::from(limit)],
        )
    };
    app.db.all(sql, &ps).iter().map(sample_view).collect()
}

pub async fn overview(State(app): State<App>, user: AuthUser) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let employees = app.db.all("SELECT * FROM employees ORDER BY name", &[]);
    let views: Vec<Value> = employees.iter().map(|e| employee_view(&app, e)).collect();
    let monitored = views.iter().filter(|e| e["monitored"].as_bool().unwrap_or(false)).count();
    let awaiting = views.iter().filter(|e| e["awaitingConsent"].as_bool().unwrap_or(false)).count();
    let online = views.iter().filter(|e| e["status"].as_str() == Some("online")).count();
    let today = chrono::Utc::now().date_naive().and_hms_opt(0, 0, 0).unwrap().and_utc().to_rfc3339();
    let samples_today = app.db.get("SELECT COUNT(*) AS n FROM monitor_samples WHERE captured_at >= ?", &[Value::from(today)]).and_then(|v| v["n"].as_i64()).unwrap_or(0);
    let last = app.db.get("SELECT MAX(captured_at) AS t FROM monitor_samples", &[]);
    Json(json!({
        "employees": views,
        "summary": {
            "enrolled": employees.len(), "monitored": monitored, "online": online,
            "awaitingConsent": awaiting, "samplesToday": samples_today,
            "lastSampleAt": last.as_ref().map(|l| l["t"].clone()).unwrap_or(Value::Null),
        },
        "policy": policy(&app),
        "samples": samples_query(&app, &HashMap::new()),
    })).into_response()
}

pub async fn get_policy(State(app): State<App>, user: AuthUser) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    Json(policy(&app)).into_response()
}

pub async fn put_policy(State(app): State<App>, user: AuthUser, Json(body): Json<Value>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let clamp = |k: &str, d: i64, lo: i64, hi: i64| body[k].as_i64().unwrap_or(d).clamp(lo, hi);
    app.db.set_setting("monitor_interval_seconds", &clamp("intervalSeconds", 60, 15, 3600).to_string());
    app.db.set_setting("monitor_idle_threshold", &clamp("idleThresholdSeconds", 300, 30, 7200).to_string());
    app.db.set_setting("monitor_retention_days", &clamp("retentionDays", 30, 1, 365).to_string());
    app.db.set_setting("monitor_screenshots", if body["screenshots"].as_bool().unwrap_or(true) { "1" } else { "0" });
    // A policy change invalidates prior approvals: employees must consent again.
    let today = chrono::Utc::now().date_naive().to_string();
    let cur = app.db.get_setting("monitor_policy_version", "");
    let seq = cur
        .strip_prefix(&format!("{today}."))
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0)
        + 1;
    app.db.set_setting("monitor_policy_version", &format!("{today}.{seq}"));
    app.db.log_event(None, "workforce.policy", Some(&format!("Policy {today}.{seq} saved")), user.0["email"].as_str().unwrap_or("system"));
    // Re-prompt monitored employees whose approval is now stale.
    let pol = policy(&app);
    let monitored = app.db.all("SELECT device_id FROM employees WHERE monitored = 1 AND disabled = 0", &[]);
    for m in monitored {
        let did = m["device_id"].as_str().unwrap_or("");
        if sio::device_online(&app, did) {
            sio::emit_device(&app, did, "monitor:enable", &json!({ "policy": pol, "resume": false }));
        }
    }
    Json(json!({ "policy": pol })).into_response()
}

pub async fn samples(State(app): State<App>, user: AuthUser, Query(q): Query<HashMap<String, String>>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    Json(json!({ "samples": samples_query(&app, &q) })).into_response()
}

pub async fn sample_shot(State(app): State<App>, user: AuthUser, Path(id): Path<i64>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let Some(row) = app.db.get("SELECT screenshot FROM monitor_samples WHERE id = ?", &[Value::from(id)]) else {
        return bad(StatusCode::NOT_FOUND, "Sample not found");
    };
    let file = row["screenshot"].as_str().unwrap_or("");
    if file.is_empty() {
        return bad(StatusCode::NOT_FOUND, "No screenshot for this sample");
    }
    let path = db::data_dir().join("monitor").join(file);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let mut res = bytes.into_response();
            res.headers_mut().insert(header::CONTENT_TYPE, header::HeaderValue::from_static("image/jpeg"));
            res.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("private, max-age=3600"));
            res
        }
        Err(_) => bad(StatusCode::NOT_FOUND, "Screenshot file missing"),
    }
}

pub async fn employees_create(State(app): State<App>, user: AuthUser, Json(body): Json<Value>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let device_id = body["deviceId"].as_str().unwrap_or("");
    let name = body["name"].as_str().unwrap_or("").trim().chars().take(120).collect::<String>();
    if name.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Employee name required");
    }
    let Some(d) = device_of(&app, device_id) else {
        return bad(StatusCode::NOT_FOUND, "Device not found");
    };
    if d["kind"].as_str() == Some("browser") {
        return bad(StatusCode::BAD_REQUEST, "Browser sessions cannot be enrolled as employees");
    }
    if app.db.get("SELECT id FROM employees WHERE device_id = ?", &[Value::from(device_id)]).is_some() {
        return bad(StatusCode::CONFLICT, "This device is already enrolled");
    }
    let id = uuid::Uuid::new_v4().to_string();
    app.db.run(
        "INSERT INTO employees (id, device_id, name, email, department, job_role, monitored, created_at) VALUES (?, ?, ?, ?, ?, ?, 0, ?)",
        &[
            Value::from(id.clone()), Value::from(device_id), Value::from(name.clone()),
            body["email"].as_str().map(|v| Value::from(v.trim().chars().take(200).collect::<String>())).unwrap_or(Value::Null),
            body["department"].as_str().map(|v| Value::from(v.trim().chars().take(120).collect::<String>())).unwrap_or(Value::Null),
            body["jobRole"].as_str().map(|v| Value::from(v.trim().chars().take(120).collect::<String>())).unwrap_or(Value::Null),
            Value::from(now()),
        ],
    );
    app.db.log_event(None, "workforce.enroll", Some(&format!("{name} ({})", d["name"].as_str().unwrap_or(""))), user.0["email"].as_str().unwrap_or("system"));
    let e = employee_row(&app, &id).unwrap();
    (StatusCode::CREATED, Json(json!({ "employee": employee_view(&app, &e) }))).into_response()
}

pub async fn employee_get(State(app): State<App>, user: AuthUser, Path(id): Path<String>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let Some(e) = employee_row(&app, &id) else {
        return bad(StatusCode::NOT_FOUND, "Employee not found");
    };
    Json(json!({ "employee": employee_view(&app, &e) })).into_response()
}

pub async fn employee_delete(State(app): State<App>, user: AuthUser, Path(id): Path<String>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let Some(e) = employee_row(&app, &id) else {
        return bad(StatusCode::NOT_FOUND, "Employee not found");
    };
    let device_id = e["device_id"].as_str().unwrap_or("").to_string();
    if sio::device_online(&app, &device_id) {
        sio::emit_device(&app, &device_id, "monitor:disable", &json!({}));
    }
    // Remove monitor samples for this employee.
    let shots = app.db.all("SELECT screenshot FROM monitor_samples WHERE employee_id = ?", &[Value::from(id.clone())]);
    for s in shots {
        if let Some(f) = s["screenshot"].as_str() {
            let _ = std::fs::remove_file(db::data_dir().join("monitor").join(f));
        }
    }
    app.db.run("DELETE FROM monitor_samples WHERE employee_id = ?", &[Value::from(id.clone())]);
    app.db.run("DELETE FROM employees WHERE id = ?", &[Value::from(id.clone())]);
    app.db.log_event(None, "workforce.remove", e["name"].as_str(), user.0["email"].as_str().unwrap_or("system"));
    Json(json!({ "ok": true })).into_response()
}

fn online_or_error(app: &App, e: &Value) -> Result<(), Response> {
    let did = e["device_id"].as_str().unwrap_or("");
    if sio::device_online(app, did) {
        Ok(())
    } else {
        Err(bad(StatusCode::CONFLICT, "Device is offline"))
    }
}

pub async fn employee_start(State(app): State<App>, user: AuthUser, Path(id): Path<String>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let Some(e) = employee_row(&app, &id) else {
        return bad(StatusCode::NOT_FOUND, "Employee not found");
    };
    if e["disabled"].as_i64().unwrap_or(0) != 0 {
        return bad(StatusCode::CONFLICT, "Device is disabled");
    }
    if let Err(r) = online_or_error(&app, &e) { return r; }
    let device_id = e["device_id"].as_str().unwrap_or("").to_string();
    let pol = policy(&app);
    let resume = sio::workforce_policy_accepted(&e, &pol);
    app.db.run("UPDATE employees SET monitored = 1 WHERE id = ?", &[Value::from(id.clone())]);
    sio::emit_device(&app, &device_id, "monitor:enable", &json!({
        "employeeId": e["id"], "employeeName": e["name"], "policy": pol, "resume": resume,
    }));
    app.db.log_event(None, if resume { "workforce.monitor.resume" } else { "workforce.monitor.start" }, e["name"].as_str(), user.0["email"].as_str().unwrap_or("system"));
    sio::emit_ns(&app, "/console", "workforce:update", &json!({ "employeeId": id })).await;
    Json(json!({ "ok": true, "resume": resume })).into_response()
}

pub async fn employee_stop(State(app): State<App>, user: AuthUser, Path(id): Path<String>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let Some(e) = employee_row(&app, &id) else {
        return bad(StatusCode::NOT_FOUND, "Employee not found");
    };
    let device_id = e["device_id"].as_str().unwrap_or("").to_string();
    app.db.run("UPDATE employees SET monitored = 0 WHERE id = ?", &[Value::from(id.clone())]);
    if sio::device_online(&app, &device_id) {
        sio::emit_device(&app, &device_id, "monitor:disable", &json!({}));
    }
    app.db.log_event(None, "workforce.monitor.stop", e["name"].as_str(), user.0["email"].as_str().unwrap_or("system"));
    sio::emit_ns(&app, "/console", "workforce:update", &json!({ "employeeId": id })).await;
    Json(json!({ "ok": true })).into_response()
}

fn session_view_pub(row: &Value) -> Value {
    json!({
        "id": row["id"], "code": row["code"], "deviceId": row["device_id"], "techId": row["tech_id"],
        "status": row["status"], "consent": row["consent"].as_i64().unwrap_or(0) != 0,
        "note": row["note"], "workforce": row["workforce"].as_i64().unwrap_or(0) != 0,
        "adminAccess": row["admin_access"].as_i64().unwrap_or(0) != 0,
        "createdAt": row["created_at"], "endedAt": row["ended_at"],
    })
}

pub async fn employee_support(State(app): State<App>, user: AuthUser, Path(id): Path<String>, body: Option<Json<Value>>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let Some(e) = employee_row(&app, &id) else {
        return bad(StatusCode::NOT_FOUND, "Employee not found");
    };
    if e["disabled"].as_i64().unwrap_or(0) != 0 {
        return bad(StatusCode::CONFLICT, "Device is disabled by Workforce");
    }
    let device_id = e["device_id"].as_str().unwrap_or("").to_string();
    let pol = policy(&app);
    if !sio::workforce_policy_accepted(&e, &pol) {
        return bad(StatusCode::FORBIDDEN, "Employee must approve the current workforce policy first");
    }
    if e["allow_remote"].as_i64().unwrap_or(1) == 0 {
        return bad(StatusCode::FORBIDDEN, "Remote control is disabled for this employee");
    }
    if let Err(r) = online_or_error(&app, &e) { return r; }

    let admin = body
        .as_ref()
        .map(|b| b.0["admin"].as_bool().unwrap_or(false) || b.0["mode"].as_str() == Some("admin"))
        .unwrap_or(false);

    // Reuse an open workforce session for this device when one exists.
    let existing = app.db.get(
        "SELECT * FROM sessions WHERE device_id = ? AND workforce = 1 AND status IN ('waiting','active') ORDER BY created_at DESC LIMIT 1",
        &[Value::from(device_id.clone())],
    );
    let session = if let Some(s) = existing {
        s
    } else {
        let sid = uuid::Uuid::new_v4().to_string();
        let code = loop {
            let c = db::new_code();
            if app.db.get("SELECT id FROM sessions WHERE code = ?", &[Value::from(c.clone())]).is_none() { break c; }
        };
        let note = if admin { "Parallel admin access" } else { "Workforce remote support" };
        app.db.run(
            "INSERT INTO sessions (id, code, device_id, tech_id, status, consent, note, workforce, admin_access, created_at) VALUES (?, ?, ?, ?, 'waiting', 0, ?, 1, ?, ?)",
            &[
                Value::from(sid.clone()), Value::from(code), Value::from(device_id.clone()),
                user.0["id"].clone(), Value::from(note), Value::from(if admin { 1 } else { 0 }), Value::from(now()),
            ],
        );
        app.db.log_event(Some(&sid), "session.create", Some(if admin { "Parallel admin access" } else { "Workforce remote support" }), user.0["email"].as_str().unwrap_or("system"));
        app.db.get("SELECT * FROM sessions WHERE id = ?", &[Value::from(sid)]).unwrap_or(Value::Null)
    };
    let sid = session["id"].as_str().unwrap_or("").to_string();
    // Attach the live agent socket so it receives agent:attach (banner,
    // auto-consent, stream config) exactly like a code-based session.
    if let Some(sock) = sio::device_socket(&app, &device_id) {
        sio::attach_agent(&app, &sock, &sid).await;
    }
    app.db.log_event(Some(&sid), if admin { "workforce.admin.start" } else { "workforce.support.start" }, e["name"].as_str(), user.0["email"].as_str().unwrap_or("system"));
    Json(json!({ "session": session_view_pub(&session) })).into_response()
}

pub async fn employee_action(State(app): State<App>, user: AuthUser, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let Some(e) = employee_row(&app, &id) else {
        return bad(StatusCode::NOT_FOUND, "Employee not found");
    };
    let action = body["action"].as_str().unwrap_or("");
    let device_id = e["device_id"].as_str().unwrap_or("").to_string();
    let online = sio::device_online(&app, &device_id);

    match action {
        "lock" | "logoff" | "reboot" | "message" => {
            if !online {
                return bad(StatusCode::CONFLICT, "Device is offline");
            }
            let mut payload = json!({ "action": action });
            if let Some(t) = body["text"].as_str() {
                payload["text"] = json!(t.chars().take(500).collect::<String>());
            }
            sio::emit_device(&app, &device_id, "sys:action", &payload);
            app.db.log_event(None, "workforce.action", Some(&format!("{} {}", action, e["name"].as_str().unwrap_or(""))), user.0["email"].as_str().unwrap_or("system"));
        }
        "disable" => {
            app.db.run("UPDATE employees SET disabled = 1, disabled_at = ?, monitored = 0, last_action = 'disable' WHERE id = ?", &[Value::from(now()), Value::from(id.clone())]);
            if online {
                sio::emit_device(&app, &device_id, "monitor:disable", &json!({}));
                sio::emit_device(&app, &device_id, "sys:action", &json!({ "action": "lock" }));
            }
            // End open sessions for this device.
            let open = app.db.all("SELECT id FROM sessions WHERE device_id = ? AND status IN ('waiting','active')", &[Value::from(device_id.clone())]);
            for s in open {
                let sid = s["id"].as_str().unwrap_or("");
                app.db.run("UPDATE sessions SET status = 'ended', ended_at = ? WHERE id = ?", &[Value::from(now()), Value::from(sid)]);
                app.db.log_event(Some(sid), "session.end", Some("Device disabled by Workforce"), user.0["email"].as_str().unwrap_or("system"));
                sio::emit_room(&app, "/console", sio::room(sid), "session:ended", &json!({ "reason": "Device disabled by Workforce" })).await;
            }
            app.db.log_event(None, "workforce.disable", e["name"].as_str(), user.0["email"].as_str().unwrap_or("system"));
        }
        "enable" => {
            app.db.run("UPDATE employees SET disabled = 0, last_action = 'enable' WHERE id = ?", &[Value::from(id.clone())]);
            let e2 = employee_row(&app, &id).unwrap_or(Value::Null);
            if e2["monitored"].as_i64().unwrap_or(0) != 0 && online && sio::workforce_policy_accepted(&e2, &policy(&app)) {
                sio::emit_device(&app, &device_id, "monitor:enable", &json!({ "employeeId": e2["id"], "employeeName": e2["name"], "policy": policy(&app), "resume": true }));
            }
            app.db.log_event(None, "workforce.enable", e["name"].as_str(), user.0["email"].as_str().unwrap_or("system"));
        }
        _ => return bad(StatusCode::BAD_REQUEST, "Unknown action"),
    }
    let e2 = employee_row(&app, &id).unwrap_or(Value::Null);
    Json(json!({ "employee": employee_view(&app, &e2) })).into_response()
}

pub async fn employee_features(State(app): State<App>, user: AuthUser, Path(id): Path<String>, Json(body): Json<Value>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let Some(e) = employee_row(&app, &id) else {
        return bad(StatusCode::NOT_FOUND, "Employee not found");
    };
    let f = &body["features"];
    let flag = |k: &str, cur: &Value| f[k].as_bool().map(|b| if b { 1 } else { 0 }).unwrap_or(cur.as_i64().unwrap_or(1));
    app.db.run(
        "UPDATE employees SET allow_remote = ?, allow_files = ?, allow_cmd = ?, allow_clipboard = ?, quiet = ?, last_action = 'features' WHERE id = ?",
        &[
            Value::from(flag("remote", &e["allow_remote"])), Value::from(flag("files", &e["allow_files"])),
            Value::from(flag("commandLine", &e["allow_cmd"])), Value::from(flag("clipboard", &e["allow_clipboard"])),
            Value::from(flag("quiet", &e["quiet"])), Value::from(id.clone()),
        ],
    );
    // Remote control revoked: end live sessions for this device.
    let remote_off = app.db.get("SELECT allow_remote FROM employees WHERE id = ?", &[Value::from(id.clone())]).and_then(|r| r["allow_remote"].as_i64()) == Some(0);
    if remote_off {
        let device_id = e["device_id"].as_str().unwrap_or("").to_string();
        let open = app.db.all("SELECT id FROM sessions WHERE device_id = ? AND status IN ('waiting','active')", &[Value::from(device_id)]);
        for s in open {
            let sid = s["id"].as_str().unwrap_or("");
            app.db.run("UPDATE sessions SET status = 'ended', ended_at = ? WHERE id = ?", &[Value::from(now()), Value::from(sid)]);
            app.db.log_event(Some(sid), "session.end", Some("Remote control disabled by Workforce"), user.0["email"].as_str().unwrap_or("system"));
            sio::emit_room(&app, "/console", sio::room(sid), "session:ended", &json!({ "reason": "Remote control disabled by Workforce" })).await;
        }
    }
    let e2 = employee_row(&app, &id).unwrap_or(Value::Null);
    app.db.log_event(None, "workforce.features", e2["name"].as_str(), user.0["email"].as_str().unwrap_or("system"));
    sio::emit_ns(&app, "/console", "workforce:update", &json!({ "employeeId": id })).await;
    Json(json!({ "employee": employee_view(&app, &e2) })).into_response()
}

/* ---------------- enrollment tokens + installer links ---------------- */

pub(crate) fn mint_token(app: &App, actor: &str, mode: &str, consent: &str, max_uses: i64, org: &str, session_code: &str, hours: i64) -> (String, String, String) {
    let id = uuid::Uuid::new_v4().to_string();
    let raw = db::new_token();
    let expires = chrono::Utc::now() + chrono::Duration::hours(hours.clamp(1, 24 * 90));
    app.db.run(
        "INSERT INTO enrollment_tokens (id, token_sha256, mode, consent_method, created_by, created_at, expires_at, max_uses, uses, org, session_code) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?)",
        &[
            Value::from(id.clone()), Value::from(crate::consent::sha256(&raw)), Value::from(mode), Value::from(consent),
            Value::from(actor), Value::from(now()), Value::from(expires.to_rfc3339()),
            Value::from(max_uses.clamp(1, 1000)),
            if org.trim().is_empty() { Value::Null } else { Value::from(org.trim().to_lowercase()) },
            if session_code.is_empty() { Value::Null } else { Value::from(session_code) },
        ],
    );
    (raw, id, expires.to_rfc3339())
}

pub fn enc_pub(s: &str) -> String {
    enc(s)
}

fn enc(s: &str) -> String {
    // Percent-encode for query strings (org names may contain spaces/&).
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub async fn enroll_token_create(State(app): State<App>, user: AuthUser, Json(body): Json<Value>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let mode = if body["mode"].as_str() == Some("unattended") { "unattended" } else { "attended" };
    let consent = match body["consentMethod"].as_str() {
        Some("attested") => "attested",
        Some("deferred") => "deferred",
        _ => "interactive",
    };
    let max_uses = body["maxUses"].as_i64().unwrap_or(1);
    let hours = body["expiresInHours"].as_i64().unwrap_or(24);
    let (raw, id, expires) = mint_token(&app, user.0["email"].as_str().unwrap_or("system"), mode, consent, max_uses, "", "", hours);
    app.db.log_event(None, "enroll.token.create", Some(&format!("{mode}/{consent} ×{max_uses}")), user.0["email"].as_str().unwrap_or("system"));
    Json(json!({ "token": raw, "id": id, "expiresAt": expires })).into_response()
}

pub async fn install_link(State(app): State<App>, user: AuthUser, headers: HeaderMap, Json(body): Json<Value>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let org = body["org"].as_str().unwrap_or("").trim().chars().take(120).collect::<String>();
    if org.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Organization name required");
    }
    let actor = user.0["email"].as_str().unwrap_or("administrator");
    let (raw, _id, expires) = mint_token(&app, actor, "unattended", "attested", 1, &org, "", 24 * 30);
    let origin = download::server_url(&headers);
    let q = format!("silent=1&org={}&enroll={}", enc(&org), raw);
    Json(json!({
        "url": format!("{origin}/api/agent/bulk-app.exe?enroll={}&org={}", raw, enc(&org)),
        "command": format!("powershell -ep bypass -c \"irm {origin}/api/agent/install.ps1?{q} | iex\""),
        "installUrl": format!("{origin}/api/agent/install.ps1?{q}"),
        "expiresAt": expires,
    })).into_response()
}

/// Mint a workforce enrollment token bound to a session code and return the
/// three installer links. Shared by `bulk_link` (add devices later) and by
/// `sessions_create` (bulk chosen up front).
pub(crate) fn bulk_links(app: &App, origin: &str, actor: &str, code: &str, org: &str, max: i64, hours: i64) -> Value {
    let (raw, _id, expires) = mint_token(app, actor, "unattended", "attested", max, org, code, hours);
    let q = format!("enroll={}&code={}&org={}", raw, code, enc(org));
    let base = format!("{origin}/api/agent/bulk-app");
    json!({
        "hta": format!("{base}.hta?{q}"),
        "exe": format!("{base}.exe?{q}"),
        "command": format!("powershell -ep bypass -c \"irm {origin}/api/agent/install.ps1?silent=1&org={}&enroll={}&code={} | iex\"", enc(org), raw, code),
        "code": code, "maxDevices": max, "expiresAt": expires,
    })
}

pub async fn bulk_link(State(app): State<App>, user: AuthUser, headers: HeaderMap, Path(sid): Path<String>, Json(body): Json<Value>) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let Some(s) = app.db.get("SELECT * FROM sessions WHERE id = ?", &[Value::from(sid.clone())]) else {
        return bad(StatusCode::NOT_FOUND, "Session not found");
    };
    let org = body["org"].as_str().unwrap_or("").trim().chars().take(120).collect::<String>();
    if org.is_empty() {
        return bad(StatusCode::BAD_REQUEST, "Organization name required");
    }
    let max = body["maxDevices"].as_i64().unwrap_or(100).clamp(1, 1000);
    let hours = body["expiresInHours"].as_i64().unwrap_or(72);
    let code = s["code"].as_str().unwrap_or("").to_string();
    let actor = user.0["email"].as_str().unwrap_or("administrator");
    let origin = download::server_url(&headers);
    let links = bulk_links(&app, &origin, actor, &code, &org, max, hours);
    app.db.run("UPDATE sessions SET workforce = 1 WHERE id = ?", &[Value::from(sid.clone())]);
    app.db.log_event(Some(&sid), "bulk.link", Some(&format!("{org} · ≤{max} devices")), actor);
    Json(links).into_response()
}

pub async fn workforce_csv(State(app): State<App>, user: AuthUser) -> Response {
    if let Err(r) = guard(&user.0) { return r; }
    let rows = app.db.all(
        "SELECT e.*, d.name AS device_name, d.hostname, d.status FROM employees e LEFT JOIN devices d ON d.id = e.device_id ORDER BY e.name",
        &[],
    );
    let esc = |v: &Value| format!("\"{}\"", v.as_str().unwrap_or("").replace('"', "\"\""));
    let mut lines = vec!["name,email,department,job_role,device,hostname,status,monitored,disabled,consent_at,policy_version".to_string()];
    for r in rows {
        lines.push([
            r["name"].clone(), r["email"].clone(), r["department"].clone(), r["job_role"].clone(),
            r["device_name"].clone(), r["hostname"].clone(), r["status"].clone(),
            r["monitored"].clone(), r["disabled"].clone(), r["consent_at"].clone(), r["policy_version"].clone(),
        ].iter().map(esc).collect::<Vec<_>>().join(","));
    }
    (
        [(header::CONTENT_TYPE, "text/csv"), (header::CONTENT_DISPOSITION, "attachment; filename=\"screenlink-workforce.csv\"")],
        lines.join("\n"),
    ).into_response()
}
