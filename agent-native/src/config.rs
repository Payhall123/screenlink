use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

/// Agent configuration, loaded from and saved to `config.json`.
///
/// Mirrors the `config` object in `agent/agent.js`: the file is a plain JSON
/// object shared with the installer (device token, `deviceId`, `lastSeen`,
/// `monitorConsent`, ...), so `save` is a **merge patch** — keys this struct
/// does not know about must survive untouched.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct AgentConfig {
    pub server: Option<String>,
    pub token: Option<String>,
    #[serde(rename = "enrollToken", alias = "enroll_token")]
    pub enroll_token: Option<String>,
    #[serde(rename = "consentMethod", alias = "consent_method")]
    pub consent_method: Option<String>,
    pub name: Option<String>,
    pub unattended: bool,
    pub yes: bool,
    pub background: bool,
    pub fps: Option<u32>,
    pub quality: Option<u32>,
    #[serde(rename = "maxWidth", alias = "max_width")]
    pub max_width: Option<u32>,
    #[serde(rename = "monitorConsent", alias = "monitor_consent")]
    pub monitor_consent: Option<Value>,
    #[serde(rename = "orgConsent", alias = "org_consent")]
    pub org_consent: Option<Value>,
}

impl AgentConfig {
    /// Read `config.json` from `dir`. Missing or malformed files yield the
    /// defaults (agent.js wraps the parse in `try {} catch {}`). A UTF-8 BOM
    /// is stripped first: Windows PowerShell's `Set-Content -Encoding UTF8`
    /// writes one, and `JSON.parse` (and serde) reject it.
    pub fn load(dir: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(dir.join("config.json")) else {
            return Self::default();
        };
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_default()
    }

    /// Merge `patch` into the on-disk document and write it back.
    ///
    /// `null` removes the key — the Rust equivalent of agent.js passing
    /// `undefined` (`JSON.stringify` drops those properties), used to clear a
    /// consumed `enrollToken`. Unknown keys are preserved.
    pub fn save(dir: &Path, patch: Value) {
        let path = dir.join("config.json");
        let mut base: Map<String, Value> = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();

        if let Some(obj) = patch.as_object() {
            for (k, v) in obj {
                if v.is_null() {
                    base.remove(k);
                } else {
                    base.insert(k.clone(), v.clone());
                }
            }
        }

        let Ok(body) = serde_json::to_string_pretty(&Value::Object(base)) else {
            return;
        };
        if fs::create_dir_all(dir).is_err() {
            return;
        }
        // Write a sibling temp file and rename over the target so a crash
        // mid-write cannot leave a truncated config behind.
        let tmp = dir.join("config.json.tmp");
        if fs::write(&tmp, &body).is_err() {
            return;
        }
        if fs::rename(&tmp, &path).is_err() {
            // Windows refuses the rename while another process holds the
            // target open. Fall back to a direct write rather than losing the
            // patch (the file is tiny; truncation risk is minimal).
            let _ = fs::write(&path, &body);
            let _ = fs::remove_file(&tmp);
        }
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        match key {
            "server" => self.server.as_deref(),
            "token" => self.token.as_deref(),
            "enrollToken" | "enroll_token" => self.enroll_token.as_deref(),
            "consentMethod" | "consent_method" => self.consent_method.as_deref(),
            "name" => self.name.as_deref(),
            _ => None,
        }
    }

    pub fn get_bool(&self, key: &str) -> bool {
        match key {
            "unattended" => self.unattended,
            "yes" => self.yes,
            "background" => self.background,
            _ => false,
        }
    }
}

/// Where `config.json` lives. `--config-dir` overrides; the default is
/// `%APPDATA%\ScreenLink` (agent.js falls back to `~/AppData/Roaming`).
pub fn config_dir(cli_dir: Option<&str>) -> PathBuf {
    if let Some(d) = cli_dir {
        return PathBuf::from(d);
    }
    let appdata = std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir());
    appdata.join("ScreenLink")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "screenlink-cfg-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn load_tolerates_bom_and_unknown_keys() {
        let dir = temp_dir("bom");
        fs::write(
            dir.join("config.json"),
            "\u{feff}{\"token\":\"t1\",\"deviceId\":\"d1\",\"unattended\":true,\"installerExtra\":7}",
        )
        .unwrap();
        let cfg = AgentConfig::load(&dir);
        assert_eq!(cfg.get_str("token"), Some("t1"));
        assert!(cfg.get_bool("unattended"));
        assert!(!cfg.get_bool("background"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn load_missing_or_broken_file_is_default() {
        let dir = temp_dir("missing");
        assert!(AgentConfig::load(&dir).get_str("token").is_none());
        fs::write(dir.join("config.json"), "{not json").unwrap();
        assert!(AgentConfig::load(&dir).get_str("token").is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_merges_and_preserves_unknown_keys() {
        let dir = temp_dir("merge");
        fs::write(
            dir.join("config.json"),
            r#"{"token":"old","deviceId":"dev-1","lastSeen":"2026-01-01T00:00:00.000Z"}"#,
        )
        .unwrap();

        AgentConfig::save(
            &dir,
            serde_json::json!({"token": "new", "enrollToken": null, "name": "PC"}),
        );

        let raw = fs::read_to_string(dir.join("config.json")).unwrap();
        let v: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(v["token"], "new");
        assert_eq!(v["deviceId"], "dev-1");
        assert_eq!(v["lastSeen"], "2026-01-01T00:00:00.000Z");
        assert_eq!(v["name"], "PC");
        assert!(v.get("enrollToken").is_none());
        assert!(!dir.join("config.json.tmp").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn save_creates_dir_and_file() {
        let base = temp_dir("create");
        let dir = base.join("nested").join("ScreenLink");
        AgentConfig::save(&dir, serde_json::json!({"server": "https://example.test"}));
        assert_eq!(
            AgentConfig::load(&dir).get_str("server"),
            Some("https://example.test")
        );
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn camel_case_aliases_round_trip() {
        let dir = temp_dir("aliases");
        fs::write(
            dir.join("config.json"),
            r#"{"enrollToken":"e1","consentMethod":"deferred","maxWidth":1280,"orgConsent":{"name":"Acme","by":"it"}}"#,
        )
        .unwrap();
        let cfg = AgentConfig::load(&dir);
        assert_eq!(cfg.get_str("enrollToken"), Some("e1"));
        assert_eq!(cfg.get_str("consentMethod"), Some("deferred"));
        assert_eq!(cfg.max_width, Some(1280));
        assert_eq!(cfg.org_consent.as_ref().unwrap()["name"], "Acme");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn config_dir_override_wins() {
        assert_eq!(
            config_dir(Some(r"C:\custom\dir")),
            PathBuf::from(r"C:\custom\dir")
        );
        assert!(config_dir(None).ends_with("ScreenLink"));
    }
}
