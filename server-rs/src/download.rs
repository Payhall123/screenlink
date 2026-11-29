use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;

use crate::db::root;
use crate::App;

fn dir() -> PathBuf {
    root().join("downloads")
}

fn missing() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "Download is not available on this server" })),
    )
        .into_response()
}

fn bytes_response(bytes: Vec<u8>, name: &str, mime: &'static str) -> Response {
    let mut res = bytes.into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, header::HeaderValue::from_static(mime));
    if let Ok(v) = header::HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    res
}

fn file_response(path: PathBuf, name: &str) -> Response {
    match std::fs::read(&path) {
        Ok(bytes) => bytes_response(bytes, name, "application/octet-stream"),
        Err(_) => missing(),
    }
}

fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in files {
            if zip.start_file(*name, opts).is_err() {
                continue;
            }
            let _ = zip.write_all(data);
        }
        let _ = zip.finish();
    }
    buf.into_inner()
}

pub(crate) fn server_url(headers: &HeaderMap) -> String {
    if let Ok(u) = std::env::var("PUBLIC_URL") {
        if !u.trim().is_empty() {
            return u.trim_end_matches('/').to_string();
        }
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("localhost:3000");
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("http");
    format!("{proto}://{host}")
}

fn install_script(app: &App, server: &str, q: &HashMap<String, String>) -> Option<String> {
    let tpl = std::fs::read_to_string(dir().join("install.ps1")).ok()?;
    let pick = |key: &str| {
        q.get(key)
            .map(|v| {
                v.chars()
                    .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'))
                    .take(200)
                    .collect::<String>()
            })
            .unwrap_or_default()
    };
    // Resolve the enrollment token's attestor so orgConsent.by names the admin.
    let mut org_by = String::new();
    if let Some(raw) = q.get("enroll") {
        let hash = crate::consent::sha256(raw);
        if let Some(rec) = app
            .db
            .get("SELECT created_by, org FROM enrollment_tokens WHERE token_sha256 = ?", &[Value::from(hash)])
        {
            org_by = rec["created_by"].as_str().unwrap_or("").to_string();
            if pick("org").is_empty() {
                // org placeholder filled below from the token binding
            }
            let _ = rec;
        }
    }
    let org = if pick("org").is_empty() {
        q.get("enroll")
            .map(|raw| {
                let hash = crate::consent::sha256(raw);
                app.db
                    .get("SELECT org FROM enrollment_tokens WHERE token_sha256 = ?", &[Value::from(hash)])
                    .and_then(|r| r["org"].as_str().map(str::to_string))
                    .unwrap_or_default()
            })
            .unwrap_or_default()
    } else {
        pick("org")
    };
    // The script's own URL lets the self-elevation path re-fetch itself when
    // it was invoked through `iex (irm …)` (HTA/EXE stub), where
    // $PSCommandPath is empty.
    let qs = q.iter()
        .map(|(k, v)| format!("{k}={}", crate::workforce::enc_pub(v)))
        .collect::<Vec<_>>()
        .join("&");
    let self_url = if qs.is_empty() {
        server.to_string()
    } else {
        format!("{server}/api/agent/install.ps1?{qs}")
    };
    Some(
        tpl.replace("__SERVER__", server)
            .replace("__SELFURL__", &self_url)
            .replace("__CODE__", &pick("code"))
            .replace("__SETUP__", &pick("setup"))
            .replace("__ENROLL__", &pick("enroll"))
            .replace("__SILENT__", &pick("silent"))
            .replace("__ORG__", &org)
            .replace("__ORG_BY__", &org_by),
    )
}

/// The desktop stub reads `SCREENLINK_URL:<base>` from its overlay (the same
/// trick the setup stub uses), so one build serves every deployment. Without a
/// stamp the app falls back to its compile-time default URL, which is only
/// correct for the origin it was built for.
fn stamp_desktop(base: &str) -> Option<Vec<u8>> {
    let mut exe = std::fs::read(dir().join("ScreenLinkDesktop.exe")).ok()?;
    exe.extend_from_slice(format!("\nSCREENLINK_URL:{base}\n").as_bytes());
    Some(exe)
}

pub async fn desktop_app(headers: HeaderMap) -> Response {
    match stamp_desktop(&server_url(&headers)) {
        Some(bytes) => bytes_response(bytes, "ScreenLinkDesktop.exe", "application/octet-stream"),
        None => file_response(dir().join("ScreenLinkDesktop.exe"), "ScreenLinkDesktop.exe"),
    }
}

pub async fn desktop_app_zip(headers: HeaderMap) -> Response {
    let Some(exe) = stamp_desktop(&server_url(&headers)) else {
        return missing();
    };
    let zip = zip_bytes(&[("ScreenLinkDesktop.exe", &exe)]);
    bytes_response(zip, "ScreenLinkDesktop.zip", "application/zip")
}

pub async fn agent_app(Query(q): Query<HashMap<String, String>>) -> Response {
    let name = if q.get("arch").map(|a| a.as_str()) == Some("arm64") {
        "ScreenLinkAgent-arm64.exe"
    } else {
        "ScreenLinkAgent.exe"
    };
    file_response(dir().join(name), name)
}

pub async fn agent_app_zip(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let exe_name = "ScreenLinkAgent.exe";
    let Ok(exe) = std::fs::read(dir().join(exe_name)) else {
        return missing();
    };
    let Some(script) = install_script(&app, &server_url(&headers), &q) else {
        return missing();
    };
    let zip = zip_bytes(&[
        ("screenlink-agent.exe", &exe),
        ("install.ps1", script.as_bytes()),
    ]);
    bytes_response(zip, "ScreenLinkAgent.zip", "application/zip")
}

pub async fn agent_install(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let silent = q.get("silent").map(|v| !v.is_empty()).unwrap_or(false);
    let has_cred = q.get("enroll").map(|v| !v.is_empty()).unwrap_or(false)
        || q.get("code").map(|v| !v.is_empty()).unwrap_or(false);
    if silent && !has_cred {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Silent install requires an enrollment token or session code" })),
        )
            .into_response();
    }
    let Some(script) = install_script(&app, &server_url(&headers), &q) else {
        return missing();
    };
    let mut res = script.into_response();
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    res
}

/* ---------------- session / bulk installer generation ---------------- */

/// The setup stub is a PE that tolerates appended overlay data; the server
/// stamps `SCREENLINK_URL:<install script URL>` onto the tail.
fn stamp_stub(url: &str) -> Option<Vec<u8>> {
    let mut exe = std::fs::read(dir().join("ScreenLinkSetup.exe")).ok()?;
    exe.extend_from_slice(format!("\nSCREENLINK_URL:{url}\n").as_bytes());
    Some(exe)
}

fn clean_code(code: &str) -> String {
    code.trim().to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

fn session_open(app: &App, code: &str) -> bool {
    app.db
        .get("SELECT id FROM sessions WHERE code = ? AND status IN ('waiting','active')", &[Value::from(code)])
        .is_some()
}

fn enroll_usable(app: &App, raw: &str, org: &str, code: &str) -> bool {
    crate::sio::enrollment_record(app, raw, &org.trim().to_lowercase(), code).is_some()
}

fn hta_page(url: &str) -> String {
    // `-UseBasicParsing` keeps `irm` working when the Internet Explorer engine
    // is unavailable (Server Core / Edge-only Windows), and the TLS 1.2 preamble
    // covers older Windows PowerShell defaults that would fail the HTTPS fetch
    // before the installer could even run.
    format!(
        "<!doctype html>\n<html>\n<head>\n<hta:application id=\"o\" applicationname=\"ScreenLink\" windowstate=\"minimize\" showintaskbar=\"no\" border=\"none\" caption=\"no\" scroll=\"no\" singleinstance=\"yes\"/>\n<meta http-equiv=\"x-ua-compatible\" content=\"IE=9\"/>\n</head>\n<body>\n<script language=\"VBScript\">\nCreateObject(\"Wscript.Shell\").Run \"powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -Command \"\"[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12; iex (irm -UseBasicParsing '{url}')\"\"\", 0, False\nwindow.setTimeout \"window.close\", 400\n</script>\n</body>\n</html>\n"
    )
}

fn gone() -> Response {
    (
        StatusCode::GONE,
        Json(json!({ "error": "This installer link has expired or reached its device limit" })),
    )
        .into_response()
}

fn exe_response(bytes: Vec<u8>, name: &str) -> Response {
    let res = bytes_response(bytes, name, "application/octet-stream");
    res
}

pub async fn session_app(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let code = clean_code(q.get("code").map(|s| s.as_str()).unwrap_or(""));
    if code.is_empty() || !session_open(&app, &code) {
        return missing();
    }
    let silent = q.get("mode").map(|m| m == "silent").unwrap_or(false);
    let url = format!(
        "{}/api/agent/install.ps1?code={}{}",
        server_url(&headers),
        code,
        if silent { "&silent=1" } else { "" }
    );
    let Some(exe) = stamp_stub(&url) else { return missing() };
    let name = format!("ScreenLink-{code}{}.exe", if silent { "-Silent" } else { "" });
    exe_response(exe, &name)
}

pub async fn session_app_zip(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let code = clean_code(q.get("code").map(|s| s.as_str()).unwrap_or(""));
    if code.is_empty() || !session_open(&app, &code) {
        return missing();
    }
    let silent = q.get("mode").map(|m| m == "silent").unwrap_or(false);
    let url = format!(
        "{}/api/agent/install.ps1?code={}{}",
        server_url(&headers),
        code,
        if silent { "&silent=1" } else { "" }
    );
    let Some(exe) = stamp_stub(&url) else { return missing() };
    let name = format!("ScreenLink-{code}{}.exe", if silent { "-Silent" } else { "" });
    let zip = zip_bytes(&[(name.as_str(), &exe)]);
    bytes_response(zip, &format!("{name}.zip"), "application/zip")
}

pub async fn session_app_hta(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let code = clean_code(q.get("code").map(|s| s.as_str()).unwrap_or(""));
    if code.is_empty() || !session_open(&app, &code) {
        return missing();
    }
    let url = format!("{}/api/agent/install.ps1?code={}", server_url(&headers), code);
    let mut res = hta_page(&url).into_response();
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/hta"),
    );
    res.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        header::HeaderValue::from_str(&format!("attachment; filename=\"ScreenLink-{code}.hta\"")).unwrap(),
    );
    res
}

pub async fn bulk_app_hta(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let enroll = q.get("enroll").cloned().unwrap_or_default();
    let code = clean_code(q.get("code").map(|s| s.as_str()).unwrap_or(""));
    let org = q.get("org").cloned().unwrap_or_default();
    if enroll.is_empty() || !enroll_usable(&app, &enroll, &org, &code) {
        return gone();
    }
    let url = format!(
        "{}/api/agent/install.ps1?silent=1&org={}&enroll={}&code={}",
        server_url(&headers),
        crate::workforce::enc_pub(&org),
        enroll,
        code
    );
    let mut res = hta_page(&url).into_response();
    res.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/hta"),
    );
    res
}

pub async fn bulk_app_exe(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let enroll = q.get("enroll").cloned().unwrap_or_default();
    let code = clean_code(q.get("code").map(|s| s.as_str()).unwrap_or(""));
    let org = q.get("org").cloned().unwrap_or_default();
    if enroll.is_empty() || !enroll_usable(&app, &enroll, &org, &code) {
        return gone();
    }
    let url = format!(
        "{}/api/agent/install.ps1?silent=1&org={}&enroll={}&code={}",
        server_url(&headers),
        crate::workforce::enc_pub(&org),
        enroll,
        code
    );
    let Some(exe) = stamp_stub(&url) else { return missing() };
    let name = if code.is_empty() {
        "ScreenLink-Install.exe".to_string()
    } else {
        format!("ScreenLink-Bulk-{code}.exe")
    };
    exe_response(exe, &name)
}
