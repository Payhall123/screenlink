use rusqlite::types::{ToSqlOutput, ValueRef};
use rusqlite::{params, params_from_iter, Connection, ToSql};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

pub struct Db {
    conn: Mutex<Connection>,
}

pub struct P(pub Value);

impl ToSql for P {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(match &self.0 {
            Value::Null => ToSqlOutput::Borrowed(ValueRef::Null),
            Value::Bool(v) => ToSqlOutput::from(*v as i64),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    ToSqlOutput::from(i)
                } else if let Some(f) = n.as_f64() {
                    ToSqlOutput::from(f)
                } else {
                    ToSqlOutput::Borrowed(ValueRef::Null)
                }
            }
            Value::String(s) => ToSqlOutput::from(s.as_str()),
            other => ToSqlOutput::from(other.to_string()),
        })
    }
}

fn val(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => serde_json::Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::String(format!("blob:{}", b.len())),
    }
}

fn row_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let mut map = Map::new();
    for i in 0..row.as_ref().column_count() {
        let name = row.as_ref().column_name(i)?.to_string();
        map.insert(name, val(row.get_ref(i)?));
    }
    Ok(Value::Object(map))
}

fn bind(ps: &[Value]) -> Vec<P> {
    ps.iter().map(|p| P(p.clone())).collect()
}

impl Db {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA cache_size = -20000;
             PRAGMA temp_store = MEMORY;
             CREATE TABLE IF NOT EXISTS users (
               id TEXT PRIMARY KEY,
               email TEXT UNIQUE NOT NULL,
               name TEXT NOT NULL,
               password_hash TEXT NOT NULL,
               role TEXT NOT NULL DEFAULT 'tech',
               api_key TEXT,
               workforce_access INTEGER NOT NULL DEFAULT 0,
               created_at TEXT NOT NULL,
               updated_at TEXT
             );
             CREATE TABLE IF NOT EXISTS devices (
               id TEXT PRIMARY KEY,
               name TEXT NOT NULL,
               hostname TEXT,
               os TEXT,
               arch TEXT,
               kind TEXT DEFAULT 'native',
               token TEXT UNIQUE NOT NULL,
               unattended INTEGER DEFAULT 0,
               status TEXT DEFAULT 'offline',
               last_seen TEXT,
               mac TEXT,
               created_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS session_devices (
               session_id TEXT NOT NULL,
               device_id TEXT NOT NULL,
               first_seen TEXT NOT NULL,
               last_seen TEXT NOT NULL,
               state TEXT NOT NULL DEFAULT 'online',
               PRIMARY KEY (session_id, device_id)
             );
             CREATE TABLE IF NOT EXISTS sessions (
               id TEXT PRIMARY KEY,
               code TEXT UNIQUE NOT NULL,
               device_id TEXT,
               tech_id TEXT,
               status TEXT NOT NULL DEFAULT 'waiting',
               consent INTEGER DEFAULT 0,
               note TEXT,
               created_at TEXT NOT NULL,
               ended_at TEXT
             );
             CREATE TABLE IF NOT EXISTS events (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               session_id TEXT,
               type TEXT NOT NULL,
               detail TEXT,
               actor TEXT,
               created_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS messages (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               session_id TEXT NOT NULL,
               role TEXT NOT NULL,
               body TEXT NOT NULL,
               created_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS tools (
               id TEXT PRIMARY KEY,
               name TEXT NOT NULL,
               filename TEXT NOT NULL,
               size INTEGER NOT NULL,
               uploaded_by TEXT,
               created_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS settings (
               key TEXT PRIMARY KEY,
               value TEXT
             );
             CREATE TABLE IF NOT EXISTS employees (
               id TEXT PRIMARY KEY,
               device_id TEXT UNIQUE NOT NULL,
               name TEXT NOT NULL,
               email TEXT,
               department TEXT,
               job_role TEXT,
               monitored INTEGER DEFAULT 0,
               consent_at TEXT,
               policy_version TEXT,
               created_at TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS monitor_samples (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               employee_id TEXT NOT NULL,
               device_id TEXT,
               captured_at TEXT NOT NULL,
               active INTEGER DEFAULT 1,
               idle_seconds INTEGER DEFAULT 0,
               foreground_app TEXT,
               foreground_title TEXT,
               screenshot TEXT,
               width INTEGER,
               height INTEGER
             );
             CREATE TABLE IF NOT EXISTS consents (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               device_id TEXT NOT NULL,
               method TEXT NOT NULL CHECK (method IN ('interactive','deferred','attested')),
               state TEXT NOT NULL CHECK (state IN ('pending','granted','declined','revoked')),
               text_version TEXT NOT NULL,
               text_sha256 TEXT NOT NULL,
               text_snapshot TEXT NOT NULL,
               attested_by TEXT,
               policy_version INTEGER NOT NULL DEFAULT 1,
               granted_at TEXT,
               created_at TEXT NOT NULL DEFAULT (datetime('now'))
             );
             CREATE TABLE IF NOT EXISTS enrollment_tokens (
               id TEXT PRIMARY KEY,
               token_sha256 TEXT UNIQUE NOT NULL,
               mode TEXT NOT NULL DEFAULT 'attended',
               consent_method TEXT NOT NULL DEFAULT 'interactive',
               created_by TEXT,
               created_at TEXT NOT NULL,
               expires_at TEXT,
               max_uses INTEGER NOT NULL DEFAULT 1,
               uses INTEGER NOT NULL DEFAULT 0,
               last_used_at TEXT,
               revoked_at TEXT
             );
             CREATE INDEX IF NOT EXISTS idx_sessions_created ON sessions(created_at DESC);
             CREATE INDEX IF NOT EXISTS idx_sessions_device_status ON sessions(device_id, status, created_at DESC);
             CREATE INDEX IF NOT EXISTS idx_events_session ON events(session_id);
             CREATE INDEX IF NOT EXISTS idx_events_created ON events(created_at DESC);
             CREATE INDEX IF NOT EXISTS idx_messages_session ON messages(session_id);
             CREATE INDEX IF NOT EXISTS idx_devices_status_seen ON devices(status, last_seen);
             CREATE INDEX IF NOT EXISTS idx_employees_device ON employees(device_id);
             CREATE INDEX IF NOT EXISTS idx_monitor_samples_employee ON monitor_samples(employee_id, captured_at DESC);
             CREATE INDEX IF NOT EXISTS idx_monitor_samples_captured ON monitor_samples(captured_at DESC);
             CREATE INDEX IF NOT EXISTS idx_consents_device ON consents(device_id, id DESC);
             CREATE INDEX IF NOT EXISTS idx_enroll_tokens_hash ON enrollment_tokens(token_sha256);
             CREATE UNIQUE INDEX IF NOT EXISTS idx_users_api_key ON users(api_key);",
        )?;
        let db = Self { conn: Mutex::new(conn) };
        db.migrate();
        db.seed();
        Ok(db)
    }

    fn migrate(&self) {
        let conn = self.conn.lock().unwrap();
        let cols = |table: &str| -> Vec<String> {
            let mut st = conn
                .prepare(&format!("PRAGMA table_info({table})"))
                .unwrap();
            st.query_map([], |r| r.get::<_, String>(1))
                .unwrap()
                .filter_map(|r| r.ok())
                .collect()
        };
        let add = |table: &str, column: &str, ddl: &str| {
            if !cols(table).iter().any(|c| c == column) {
                conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {ddl}"), [])
                    .ok();
            }
        };
        add("sessions", "workforce", "workforce INTEGER DEFAULT 0");
        add("employees", "allow_remote", "allow_remote INTEGER DEFAULT 1");
        add("employees", "allow_files", "allow_files INTEGER DEFAULT 1");
        add("employees", "allow_cmd", "allow_cmd INTEGER DEFAULT 1");
        add("employees", "allow_clipboard", "allow_clipboard INTEGER DEFAULT 1");
        add("employees", "disabled", "disabled INTEGER DEFAULT 0");
        add("employees", "disabled_at", "disabled_at TEXT");
        add("employees", "last_action", "last_action TEXT");
        add("employees", "consent_method", "consent_method TEXT");
        add("employees", "consent_actor", "consent_actor TEXT");
        add("employees", "quiet", "quiet INTEGER DEFAULT 0");
        add("sessions", "admin_access", "admin_access INTEGER DEFAULT 0");
        add("devices", "install_mode", "install_mode TEXT NOT NULL DEFAULT 'attended'");
        add("devices", "fingerprint", "fingerprint TEXT");
        add("devices", "enrollment_token_id", "enrollment_token_id TEXT");
        add("devices", "revoked_at", "revoked_at TEXT");
        add("enrollment_tokens", "org", "org TEXT");
        add("enrollment_tokens", "session_code", "session_code TEXT");
        add("users", "api_key", "api_key TEXT");
        add("users", "workforce_access", "workforce_access INTEGER NOT NULL DEFAULT 0");
        add("users", "updated_at", "updated_at TEXT");
    }

    fn seed(&self) {
        let conn = self.conn.lock().unwrap();
        let defaults = [
            ("monitor_interval_seconds", "60"),
            ("monitor_idle_threshold", "300"),
            ("monitor_retention_days", "30"),
            ("monitor_screenshots", "1"),
            ("monitor_policy_version", "2026-11-06.2"),
            ("workforce_plan", "business"),
        ];
        for (k, v) in defaults {
            conn.execute(
                "INSERT OR IGNORE INTO settings (key, value) VALUES (?, ?)",
                params![k, v],
            )
            .ok();
        }
        conn.execute(
            "UPDATE settings SET value = '2026-11-06.2' WHERE key = 'monitor_policy_version' AND value = '2026-11-06'",
            [],
        )
        .ok();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
            .unwrap_or(0);
        if n == 0 {
            let id = Uuid::new_v4().to_string();
            let email = std::env::var("ADMIN_EMAIL")
                .unwrap_or_else(|_| "admin@screenlink.local".into())
                .to_lowercase();
            let password = std::env::var("ADMIN_PASSWORD")
                .unwrap_or_else(|_| "screenlink123".into());
            let hash = bcrypt::hash(password, 10).unwrap_or_default();
            conn.execute(
                "INSERT INTO users (id, email, name, password_hash, role, created_at) VALUES (?, ?, ?, ?, ?, ?)",
                params![id, email, "Administrator", hash, "admin", now()],
            )
            .ok();
        }
    }

    pub fn get(&self, sql: &str, ps: &[Value]) -> Option<Value> {
        let conn = self.conn.lock().unwrap();
        let mut st = conn.prepare(sql).ok()?;
        let ps = bind(ps);
        let mut rows = st
            .query_map(params_from_iter(ps.iter()), row_json)
            .ok()?;
        rows.next()?.ok()
    }

    pub fn all(&self, sql: &str, ps: &[Value]) -> Vec<Value> {
        let conn = self.conn.lock().unwrap();
        let ps = bind(ps);
        let mut st = match conn.prepare(sql) {
            Ok(s) => s,
            Err(_) => return vec![],
        };
        st.query_map(params_from_iter(ps.iter()), row_json)
            .map(|it| it.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    }

    pub fn run(&self, sql: &str, ps: &[Value]) -> i64 {
        let conn = self.conn.lock().unwrap();
        let ps = bind(ps);
        conn.execute(sql, params_from_iter(ps.iter())).unwrap_or(0) as i64
    }

    pub fn get_setting(&self, key: &str, fallback: &str) -> String {
        self.get("SELECT value FROM settings WHERE key = ?", &[Value::from(key)])
            .and_then(|v| v["value"].as_str().map(str::to_string))
            .unwrap_or_else(|| fallback.to_string())
    }

    pub fn set_setting(&self, key: &str, value: &str) {
        self.run(
            "INSERT INTO settings (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            &[Value::from(key), Value::from(value)],
        );
    }

    pub fn log_event(&self, session: Option<&str>, kind: &str, detail: Option<&str>, actor: &str) {
        self.run(
            "INSERT INTO events (session_id, type, detail, actor, created_at) VALUES (?, ?, ?, ?, ?)",
            &[
                session.map(Value::from).unwrap_or(Value::Null),
                Value::from(kind),
                detail.map(Value::from).unwrap_or(Value::Null),
                Value::from(actor),
                Value::from(now()),
            ],
        );
    }
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn new_code() -> String {
    const A: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let id = Uuid::new_v4();
    let mut out = String::new();
    for b in id.as_bytes().iter().take(9) {
        out.push(A[(*b as usize) % A.len()] as char);
    }
    out
}

pub fn new_token() -> String {
    let a = Uuid::new_v4();
    let b = Uuid::new_v4();
    let mut bytes = Vec::with_capacity(32);
    bytes.extend_from_slice(a.as_bytes());
    bytes.extend_from_slice(b.as_bytes());
    bytes[..32]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("SCREENLINK_DATA") {
        return PathBuf::from(d);
    }
    root().join("data")
}

pub fn public_dir() -> PathBuf {
    root().join("public")
}

pub fn agent_dir() -> PathBuf {
    root().join("agent")
}

pub fn root() -> PathBuf {
    if let Ok(r) = std::env::var("SCREENLINK_ROOT") {
        return PathBuf::from(r);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("public").exists() {
        return cwd;
    }
    if let Some(p) = cwd.parent() {
        if p.join("public").exists() {
            return p.to_path_buf();
        }
    }
    cwd
}

pub fn public_user(u: &Value) -> Value {
    serde_json::json!({
        "id": u["id"],
        "email": u["email"],
        "name": u["name"],
        "role": u["role"],
        "workforceAccess": u["role"] == "admin" || u["workforce_access"].as_i64().unwrap_or(0) != 0,
        "createdAt": u["created_at"],
    })
}
