use axum::response::IntoResponse;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use hmac::{digest::KeyInit, Hmac, Mac};
use serde_json::Value;
use sha2::Sha256;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::db::Db;

pub const COOKIE: &str = "sl_auth";
const MAX_AGE: u128 = 7 * 24 * 60 * 60 * 1000;

pub struct AuthUser(pub Value);

impl axum::extract::FromRequestParts<crate::App> for AuthUser {
    type Rejection = axum::response::Response;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        state: &crate::App,
    ) -> Result<Self, Self::Rejection> {
        user_from_headers(&state.db, &parts.headers)
            .map(AuthUser)
            .ok_or_else(|| {
                (
                    axum::http::StatusCode::UNAUTHORIZED,
                    axum::Json(serde_json::json!({ "error": "Not authenticated" })),
                )
                    .into_response()
            })
    }
}

fn secret() -> String {
    std::env::var("SESSION_SECRET").unwrap_or_else(|_| "screenlink-dev-secret-change-me".into())
}

fn b64url(buf: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(buf)
}

fn sign(payload: &Value) -> String {
    let body = b64url(payload.to_string().as_bytes());
    let mut mac = Hmac::<Sha256>::new_from_slice(secret().as_bytes()).unwrap();
    mac.update(body.as_bytes());
    let tag = mac.finalize().into_bytes();
    format!("{body}.{}", b64url(&tag))
}

fn verify(token: &str) -> Option<Value> {
    let (body, mac) = token.split_once('.')?;
    let mut expect = Hmac::<Sha256>::new_from_slice(secret().as_bytes()).unwrap();
    expect.update(body.as_bytes());
    let expect = b64url(&expect.finalize().into_bytes());
    if mac.len() != expect.len() || mac != expect {
        return None;
    }
    let raw = URL_SAFE_NO_PAD.decode(body).ok()?;
    let payload: Value = serde_json::from_slice(&raw).ok()?;
    let exp = payload["exp"].as_u64()?;
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    if exp < now_ms {
        return None;
    }
    Some(payload)
}

pub fn issue(db: &Db, user: &Value) -> (String, String) {
    let exp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
        + MAX_AGE as u64;
    let token = sign(&serde_json::json!({ "uid": user["id"], "exp": exp }));
    let secure = std::env::var("NODE_ENV").unwrap_or_default() == "production";
    let cookie = format!(
        "{COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}; {}",
        (MAX_AGE / 1000) as u64,
        if secure { "Secure" } else { "" }
    );
    let _ = db;
    (token, cookie)
}

pub fn clear_cookie() -> String {
    format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0")
}

pub fn parse_cookies(header: Option<&str>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(header) = header else { return out };
    for part in header.split(';') {
        let Some((k, v)) = part.split_once('=') else { continue };
        out.insert(k.trim().to_string(), v.trim().to_string());
    }
    out
}

pub fn user_from_token(db: &Db, token: &str) -> Option<Value> {
    let payload = verify(token)?;
    let uid = payload["uid"].as_str()?;
    db.get("SELECT * FROM users WHERE id = ?", &[Value::from(uid)])
}

pub fn user_from_headers(db: &Db, headers: &axum::http::HeaderMap) -> Option<Value> {
    let cookies = parse_cookies(
        headers
            .get(axum::http::header::COOKIE)
            .and_then(|v| v.to_str().ok()),
    );
    let token = cookies.get(COOKIE)?;
    user_from_token(db, token)
}

pub fn login(db: &Db, email: &str, password: &str) -> Option<Value> {
    let user = db.get(
        "SELECT * FROM users WHERE email = ?",
        &[Value::from(email.trim().to_lowercase())],
    )?;
    let hash = user["password_hash"].as_str().unwrap_or("");
    if bcrypt::verify(password, hash).unwrap_or(false) {
        Some(user)
    } else {
        None
    }
}

pub fn api_key_login(db: &Db, email: &str, api_key: &str) -> Option<Value> {
    let user = db.get(
        "SELECT * FROM users WHERE email = ?",
        &[Value::from(email.trim().to_lowercase())],
    )?;
    let expected = user["api_key"].as_str().unwrap_or("");
    if expected.is_empty()
        || expected.len() != api_key.len()
        || !constant_eq(expected.as_bytes(), api_key.as_bytes())
    {
        return None;
    }
    Some(user)
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

