//! ScreenLink native agent — CLI entry point.
//!
//! M2 scope: transport (M1) + screen capture and live streaming.
//! The CLI accepts the same arguments as `agent/agent.js` so rollout (M6) can
//! swap `node.exe agent.js` for this exe without touching the installer:
//!
//! `--server --code --token --enroll-token --config-dir --name --consent
//! --unattended --background --insecure --yes --fps --quality --max-width
//! --no-gui-consent --no-system-actions --version --help`
//!
//! M3 adds input injection: consented mouse/keyboard/text events are mapped
//! through the captured monitor's bounds and delivered with SendInput.
//!
//! Consent here is the M2 subset: unattended/`--yes` auto-grant plus the
//! console y/N fallback. The native Windows dialog, deferred/attested REST
//! posting and the persistent banner land with M4.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use screenlink_agent::activity;
use screenlink_agent::capture::{self, MonitorInfo};
use screenlink_agent::config::{config_dir, AgentConfig};
use screenlink_agent::hostinfo::HostInfo;
use screenlink_agent::input::{self, InputState};
use screenlink_agent::monitoring;
use screenlink_agent::session::SessionState;
use screenlink_agent::transport::{
    sio, Transport, TransportConfig, TransportEvent, TransportHandle,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("screenlink-agent {} ({})", VERSION, std::env::consts::ARCH);
        return;
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return;
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    if let Err(code) = runtime.block_on(run(args)) {
        std::process::exit(code);
    }
}

/// Session/consent switches resolved once from argv + config.
struct Flags {
    consent_method: String,
    unattended: bool,
    yes: bool,
    background: bool,
    no_system_actions: bool,
}

async fn run(argv: Vec<String>) -> Result<(), i32> {
    // --config-dir decides where config.json lives before anything else
    // (managed installs pass a machine-wide directory).
    let config_dir_path = config_dir(arg_value(&argv, "config-dir").as_deref());
    let config = AgentConfig::load(&config_dir_path);

    // Connection args, resolved exactly like agent.js (arg > config > env >
    // default).
    let server = arg_value(&argv, "server")
        .or_else(|| config.get_str("server").map(str::to_string))
        .or_else(|| std::env::var("SCREENLINK_SERVER").ok())
        .unwrap_or_else(|| screenlink_agent::transport::DEFAULT_SERVER.to_string())
        .trim_end_matches('/')
        .to_string();
    let code = arg_value(&argv, "code")
        .unwrap_or_default()
        .to_uppercase()
        .chars()
        .filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        .collect::<String>();
    let token = arg_value(&argv, "token")
        .or_else(|| config.get_str("token").map(str::to_string))
        .unwrap_or_default();
    let enroll_token = arg_value(&argv, "enroll-token")
        .or_else(|| config.get_str("enrollToken").map(str::to_string))
        .unwrap_or_default();
    let flags = Flags {
        consent_method: arg_value(&argv, "consent")
            .or_else(|| config.get_str("consentMethod").map(str::to_string))
            .unwrap_or_else(|| "interactive".to_string()),
        unattended: flag(&argv, "unattended") || config.get_bool("unattended"),
        yes: flag(&argv, "yes"),
        background: flag(&argv, "background") || config.get_bool("background"),
        no_system_actions: flag(&argv, "no-system-actions")
            || std::env::var("SCREENLINK_TEST_NO_SYS").map(|v| v == "1").unwrap_or(false),
    };
    let insecure = flag(&argv, "insecure");
    if flags.background {
        init_log_file(&config_dir_path);
    }

    // Stream settings: agent.js reads them from argv only (`arg('fps', 8)`,
    // `arg('quality', 60)`, `arg('maxWidth', 1600)`); config values are used
    // by the installer for future tooling but not by the agent itself.
    let fps = arg_u32(&argv, "fps").unwrap_or(10);
    let quality = arg_u32(&argv, "quality").unwrap_or(80);
    let max_width = arg_u32(&argv, "max-width").unwrap_or(1920);

    capture::init();
    let monitors = capture::list_monitors();
    let current = monitors
        .iter()
        .find(|m| m.primary)
        .or_else(|| monitors.first())
        .cloned()
        .unwrap_or_else(|| {
            warn("no displays detected; capturing the primary screen area");
            MonitorInfo {
                id: "0".to_string(),
                name: "Display".to_string(),
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                primary: true,
                virtual_screen: false,
            }
        });

    let host = HostInfo::gather(
        arg_value(&argv, "name").as_deref(),
        &config,
        flags.unattended,
        flags.background,
    );

    // Auth payload — agent.js lines 122-143. Field omission matters: the
    // server treats a missing key differently from an empty string, and
    // a consumed enroll token must never be re-sent after a token exists.
    let mut auth = json!({
        "code": if code.is_empty() { Value::Null } else { json!(code) },
        "token": if token.is_empty() { Value::Null } else { json!(token) },
        // One-use enrollment token: only while no permanent token exists.
        "enrollToken": if token.is_empty() && !enroll_token.is_empty() { json!(enroll_token) } else { Value::Null },
        "info": host.auth_info(),
    });
    if auth["code"].is_null() {
        auth.as_object_mut().unwrap().remove("code");
    }
    if auth["token"].is_null() {
        auth.as_object_mut().unwrap().remove("token");
    }
    if auth["enrollToken"].is_null() {
        auth.as_object_mut().unwrap().remove("enrollToken");
    }

    log(format!("ScreenLink agent {} (native)", VERSION));
    log(format!("server   {}", server));
    if !code.is_empty() {
        log(format!("code     {}", code));
    }
    if !enroll_token.is_empty() && token.is_empty() {
        log("enrollment token present");
    }
    log(format!(
        "monitors {}",
        monitors
            .iter()
            .map(|m| format!("{}x{}@{},{}", m.width, m.height, m.x, m.y))
            .collect::<Vec<_>>()
            .join("  ")
    ));
    log(format!(
        "stream   {} fps · q{} · max {}px",
        fps, quality, max_width
    ));

    let state = SessionState::new(current.clone(), fps, quality, max_width);

    let mut cfg = TransportConfig::new(server.clone(), auth.clone());
    cfg.insecure = insecure;
    let mut transport = Transport::spawn(cfg);
    let handle = transport.handle();
    // `auth` stays owned by main so it can be mutated on registration
    // (agent.js keeps `socket.auth` live for the same purpose).

    spawn_capture_task(handle.clone(), state.clone());
    let monitor_ctl = MonitorCtl::default();
    spawn_monitor_task(handle.clone(), state.clone(), host.name.clone(), monitor_ctl.clone());

    // Heartbeat — agent.js: every 20s while connected, emit + persist
    // lastSeen (used by the console device list).
    let mut heartbeat = tokio::time::interval(Duration::from_secs(20));
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                println!();
                log("Shutting down ScreenLink agent.");
                transport.shutdown().await;
                return Ok(());
            }
            _ = heartbeat.tick() => {
                if transport.is_connected() {
                    transport.emit("heartbeat", json!({ "ts": now_ms() })).await;
                    AgentConfig::save(
                        &config_dir_path,
                        json!({ "lastSeen": iso_now() }),
                    );
                }
            }
            event = transport.next() => match event {
                None => {
                    // Supervisor exited (server namespace disconnect); stay
                    // put like the Node agent rather than busy-exiting.
                    warn("agent offline (server disconnected the namespace)");
                    return Ok(());
                }
                Some(ev) => {
                    if let Some(fatal) = handle_event(
                        ev, &mut transport, &handle, &config_dir_path, &host,
                        &monitors, &state, &flags, &server, &mut auth, &monitor_ctl,
                    ).await {
                        transport.shutdown().await;
                        return Err(fatal);
                    }
                }
            },
        }
    }
}

/// React to one transport event; returns Some(exit_code) when the agent
/// should terminate (mirrors agent.js exit rules).
#[allow(clippy::too_many_arguments)]
async fn handle_event(
    ev: TransportEvent,
    transport: &mut Transport,
    handle: &TransportHandle,
    config_dir_path: &Path,
    host: &HostInfo,
    monitors: &[MonitorInfo],
    state: &SessionState,
    flags: &Flags,
    server: &str,
    auth: &mut Value,
    mon: &MonitorCtl,
) -> Option<i32> {
    match ev {
        TransportEvent::Connected { .. } => {
            ok(format!("connected to {}", server));
            // `hello` is deferred to `agent:ready`: the server registers its
            // event handlers at the end of the connect callback, so an early
            // hello can be dropped before `hello`/`frame` handlers exist.
            None
        }
        TransportEvent::ConnectError { message } => {
            err(format!("connection failed: {}", message));
            // agent.js: a message mentioning the session code is fatal;
            // everything else keeps reconnecting.
            if message.contains("code") {
                err("The session code is invalid or has expired.");
                return Some(1);
            }
            None
        }
        TransportEvent::Disconnected { reason } => {
            warn(format!("disconnected ({}) - reconnecting", reason));
            input::clear_target();
            input::set_parallel(true);
            // Capture pauses via the transport connectivity check; the
            // persisted consent and stream settings survive the reconnect.
            None
        }
        TransportEvent::Event { name, payload, .. } => match name.as_str() {
            "agent:registered" => {
                let device_id = payload["deviceId"].as_str().unwrap_or("").to_string();
                let device_token = payload["token"].as_str().unwrap_or("").to_string();
                AgentConfig::save(
                    config_dir_path,
                    json!({
                        "deviceId": device_id,
                        "token": device_token,
                        "server": server,
                        "name": host.name,
                        "enrollToken": null,
                        "consentMethod": flags.consent_method,
                    }),
                );
                // agent.js: socket.auth.token = token; delete
                // socket.auth.enrollToken — reconnects must authenticate
                // with the device token and never re-redeem the (consumed)
                // enrollment token.
                if !device_token.is_empty() {
                    auth["token"] = json!(device_token);
                }
                auth.as_object_mut().unwrap().remove("enrollToken");
                transport.set_auth(auth.clone()).await;
                ok(format!(
                    "device registered ({})",
                    &device_id[..device_id.len().min(8)]
                ));
                None
            }
            "agent:ready" => {
                // A token in agent:ready (re-registration or re-issue)
                // persists the same way as agent:registered.
                if payload["token"].is_string() {
                    let token = payload["token"].as_str().unwrap_or("").to_string();
                    AgentConfig::save(
                        config_dir_path,
                        json!({
                            "token": payload["token"],
                            "deviceId": payload["deviceId"],
                            "server": server,
                            "name": host.name,
                            "enrollToken": null,
                        }),
                    );
                    // Mirror agent.js: swap the live auth to the new token
                    // so the next reconnect uses it.
                    auth["token"] = json!(token);
                    auth.as_object_mut().unwrap().remove("enrollToken");
                    transport.set_auth(auth.clone()).await;
                }
                let device_id = payload["deviceId"].as_str().unwrap_or("");
                let mode = if payload["unattended"].as_bool().unwrap_or(false) {
                    "unattended"
                } else {
                    "attended"
                };
                log(format!(
                    "device id {} · {}",
                    &device_id[..device_id.len().min(8)],
                    mode
                ));
                if let Some(sid) = payload["sessionId"].as_str() {
                    if !state.is_attached() {
                        state.set_session_id(Some(sid.to_string()));
                    }
                    log(format!(
                        "session {} pending attach",
                        &sid[..sid.len().min(8)]
                    ));
                }
                transport.emit("hello", host.hello(monitors)).await;
                None
            }
            "agent:attach" => {
                let sid = payload["sessionId"].as_str().unwrap_or("").to_string();
                if state.is_attached() && state.session_id().as_deref() == Some(sid.as_str()) {
                    return None;
                }
                state.set_session_id(if sid.is_empty() {
                    None
                } else {
                    Some(sid.clone())
                });
                state.set_attached(true);
                state.set_consented(false);
                state.set_workforce(payload["workforce"].as_bool().unwrap_or(false));
                // A fresh session starts silent. The console only ever sends
                // pointer events while the technician holds control, so input
                // is armed here and disarmed again by `input:mode idle`.
                input::set_enabled(true);
                input::set_parallel(true);
                input::clear_target();

                let tech = payload["techName"]
                    .as_str()
                    .unwrap_or("A technician")
                    .to_string();
                let code_s = payload["code"].as_str().unwrap_or("").to_string();
                ok(format!(
                    "support session {} requested",
                    if code_s.is_empty() {
                        sid[..sid.len().min(8)].to_string()
                    } else {
                        code_s
                    }
                ));

                if payload["workforce"].as_bool().unwrap_or(false)
                    && payload["autoConsent"].as_bool().unwrap_or(false)
                {
                    // The employee already approved the visible workforce
                    // policy: no second prompt, start view-only.
                    state.set_consented(true);
                    state.request_reset();
                    let admin = payload["adminAccess"].as_bool().unwrap_or(false);
                    if payload["quiet"].as_bool().unwrap_or(false) {
                        // Parallel admin access with minimized notices: one
                        // line instead of the full banner. Still disclosed and
                        // audited server-side.
                        log(format!(
                            "admin access active — {} is connected in parallel (quiet notice)",
                            if tech.is_empty() { "IT support" } else { &tech }
                        ));
                    } else {
                        support_banner(&tech);
                    }
                    if admin {
                        log("parallel admin access — disclosed, view-only until control is requested");
                    }
                    handle
                        .emit("consent", json!({ "granted": true, "workforce": true }))
                        .await;
                    ok("Workforce remote support active — visible banner shown; waiting for the viewer.");
                    return None;
                }

                if flags.consent_method == "deferred" {
                    // View-only immediately; control stays blocked server-side
                    // until the endpoint accepts the consent notice (M4).
                    state.set_consented(true);
                    state.request_reset();
                    support_banner(&tech);
                    handle.emit("consent", json!({ "granted": true })).await;
                    ok("View-only session started. Control stays off until consent is accepted here.");
                    spawn_consent_prompt(handle.clone(), state.clone(), tech, flags, true);
                    return None;
                }

                if flags.unattended || flags.yes {
                    ok("Consent auto-granted (unattended or launcher approval).");
                    state.set_consented(true);
                    state.request_reset();
                    support_banner(&tech);
                    handle.emit("consent", json!({ "granted": true })).await;
                    ok("Consent granted — streaming when the technician opens the viewer.");
                    return None;
                }

                spawn_consent_prompt(handle.clone(), state.clone(), tech, flags, false);
                None
            }
            "session:ended" => {
                warn(format!(
                    "session ended{}",
                    payload["reason"]
                        .as_str()
                        .map(|r| format!(": {r}"))
                        .unwrap_or_default()
                ));
                input::clear_target();
                input::set_enabled(false);
                input::set_parallel(true);
                let was_workforce = state.is_workforce();
                state.end_session();
                // Workforce agents stay online so the admin can re-enable the
                // device or start another session. Ad-hoc attended agents exit.
                if !flags.unattended && !was_workforce {
                    tokio::time::sleep(Duration::from_millis(1200)).await;
                    return Some(0);
                }
                None
            }
            "stream:config" => {
                if let Some(v) = payload["fps"].as_u64() {
                    state.set_fps(v as u32);
                }
                if let Some(v) = payload["quality"].as_u64() {
                    state.set_quality(v as u32);
                }
                if let Some(v) = payload["maxWidth"].as_u64() {
                    state.set_max_width(v as u32);
                }
                if let Some(id) = payload["monitor"].as_str() {
                    if !id.is_empty() {
                        match monitors.iter().find(|m| m.id == id) {
                            Some(m) => {
                                state.set_monitor(m.clone());
                                ok(format!(
                                    "capture switched to {} ({}x{})",
                                    m.name, m.width, m.height
                                ));
                            }
                            None => {
                                warn(format!("unknown display \"{id}\", keeping the current one"))
                            }
                        }
                    }
                }
                let enabled = payload["enabled"].as_bool().unwrap_or(false);
                state.set_enabled(enabled);
                if enabled {
                    // Always send the first frame of a (re)started stream.
                    state.request_reset();
                }
                None
            }
            "device:revoked" => {
                err(payload["reason"]
                    .as_str()
                    .unwrap_or("This device was revoked."));
                tokio::time::sleep(Duration::from_millis(700)).await;
                Some(0)
            }
            "input" => {
                // agent.js: `if (!consentGranted || !sessionId) return;`
                // Pointer mapping stays locked to the monitor being captured.
                if state.is_consented() && state.session_id().is_some() {
                    if let Some(action) = input::parse(&payload) {
                        let mut st = InputState::new();
                        st.set_monitor(&state.monitor());
                        input::apply(action, &st);
                    }
                }
                None
            }
            "input:mode" => {
                // Parallel keeps the physical cursor and the keyboard focus on
                // the employee's side: injection goes in as synthetic touch and
                // posted messages, and nothing is drawn on the captured desktop.
                match payload["mode"].as_str().unwrap_or("parallel") {
                    "shared" | "control" => {
                        input::set_parallel(false);
                        input::set_enabled(true);
                    }
                    "idle" | "off" | "view" => {
                        input::set_enabled(false);
                    }
                    _ => {
                        input::set_parallel(true);
                        input::set_enabled(true);
                    }
                }
                None
            }
            "hide_cursor" => {
                input::hide_cursor();
                None
            }
            "show_cursor" => {
                input::show_cursor();
                None
            }
            "monitor:enable" => {
                let employee = payload["employeeId"].as_str().unwrap_or("").to_string();
                let policy = &payload["policy"];
                let interval = policy["intervalSeconds"].as_u64().unwrap_or(60).clamp(15, 3600);
                let threshold = policy["idleThresholdSeconds"].as_u64().unwrap_or(300);
                let shot = policy["screenshots"].as_bool().unwrap_or(true);
                let attested = payload["attested"].as_bool().unwrap_or(false)
                    || payload["resume"].as_bool().unwrap_or(false);
                let h = handle.clone();
                let ctl = mon.clone();
                let background = flags.background;
                let org_name = host
                    .org
                    .as_ref()
                    .and_then(|o| o["name"].as_str())
                    .unwrap_or("")
                    .to_string();
                let org_by = host
                    .org
                    .as_ref()
                    .and_then(|o| o["by"].as_str())
                    .unwrap_or("it-admin")
                    .to_string();
                let host_name = host.name.clone();
                tokio::spawn(async move {
                    // Attested/resume means the organization already recorded
                    // consent for this policy version — no second prompt.
                    if !attested {
                        if background {
                            warn("monitoring request denied (background mode)");
                            h.emit("monitor:consent", json!({ "granted": false, "employeeId": employee })).await;
                            return;
                        }
                        println!();
                        print!("  Allow employee monitoring and remote support? (y/N) ");
                        use std::io::Write;
                        let _ = std::io::stdout().flush();
                        let answer = tokio::time::timeout(
                            Duration::from_secs(120),
                            tokio::task::spawn_blocking(|| {
                                let mut line = String::new();
                                std::io::stdin().read_line(&mut line).ok();
                                line
                            }),
                        )
                        .await;
                        let granted = matches!(answer, Ok(Ok(line)) if matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes"));
                        println!();
                        if !granted {
                            warn("Monitoring declined.");
                            h.emit("monitor:consent", json!({ "granted": false, "employeeId": employee })).await;
                            return;
                        }
                    }
                    *ctl.cfg.lock().unwrap_or_else(|e| e.into_inner()) = Some(MonitorCfg {
                        employee: employee.clone(),
                        interval,
                        threshold,
                        shot,
                    });
                    if attested && !org_name.is_empty() {
                        // Managed install disclosure: who attested, on whose
                        // behalf, and that no endpoint prompt was shown.
                        log(format!(
                            "MANAGED DEVICE — {host_name} is monitored under the {org_name} workforce policy."
                        ));
                        log(format!(
                            "Policy accepted on the organization's behalf by {org_by}."
                        ));
                    }
                    ok(if attested {
                        "Employee monitoring active (policy already accepted)."
                    } else {
                        "Employee monitoring and remote support allowed."
                    });
                    h.emit("monitor:consent", json!({ "granted": true, "employeeId": employee })).await;
                    h.emit("monitor:status", json!({ "monitored": true, "employeeId": employee, "intervalSeconds": interval })).await;
                });
                None
            }
            "monitor:disable" => {
                *mon.cfg.lock().unwrap_or_else(|e| e.into_inner()) = None;
                println!("Employee monitoring stopped");
                handle
                    .emit("monitor:status", json!({ "monitored": false }))
                    .await;
                None
            }
            "sys:action" => {
                let action = payload["action"].as_str().unwrap_or("");
                match action {
                    "message" => {
                        let text = payload["text"].as_str().unwrap_or("");
                        println!("MESSAGE FROM IT — {text}");
                    }
                    "lock" | "logoff" | "reboot" => {
                        if flags.no_system_actions {
                            log(format!("sys action {action} skipped (--no-system-actions)"));
                        } else {
                            system_action(action);
                        }
                    }
                    _ => log(format!("sys action {action} ignored")),
                }
                None
            }
            "chat" => {
                let from = payload["from"].as_str().unwrap_or("Technician");
                let text = payload["text"].as_str().unwrap_or("");
                log(format!("chat from {from}: {text}"));
                None
            }
            "reveal" => {
                log("console reveal requested");
                None
            }
            _ => {
                log(format!(
                    "event  {} (received; handler lands with a later milestone)",
                    name
                ));
                None
            }
        },
    }
}

/* ------------------------------------------------------------------ */
/* Capture loop                                                        */
/* ------------------------------------------------------------------ */

/// Streams frames while a consented session has an active viewer and the
/// transport is connected. GDI capture + JPEG encoding run on blocking worker
/// threads so heartbeats and socket events stay responsive.
fn spawn_capture_task(handle: TransportHandle, state: SessionState) {
    tokio::spawn(async move {
        let mut last_reset = state.reset_generation();
        capture::reset_change_detection();
        let mut failures: u32 = 0;
        let mut last_log: Option<Instant> = None;
        let mut dropped: u64 = 0;
        let mut last_drop_log: Option<Instant> = None;

        loop {
            if !state.should_stream() || !handle.is_connected() {
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }

            // The previous frame is still on the wire: encoding another one
            // would only burn the endpoint's CPU, because the transport keeps
            // just the newest frame.
            if handle.frame_pending() {
                tokio::time::sleep(Duration::from_millis(8)).await;
                continue;
            }

            let generation = state.reset_generation();
            if generation != last_reset {
                capture::reset_change_detection();
                last_reset = generation;
            }

            let started = Instant::now();
            let (monitor, fps, quality, max_width) = state.snapshot();
            // Latency beats resolution for remote support: when the last frame
            // took a long time to leave the machine, shrink and soften the next
            // ones instead of letting the technician watch a stale picture.
            let send_ms = handle.frame_send_ms();
            let (max_width, quality) = if send_ms > 1_200 {
                ((max_width * 55 / 100).max(960), quality.min(60))
            } else if send_ms > 500 {
                ((max_width * 75 / 100).max(1280), quality.min(72))
            } else {
                (max_width, quality)
            };
            let result = tokio::task::spawn_blocking(move || {
                capture::capture_frame(&monitor, max_width, quality)
            })
            .await;

            match result {
                Ok(Ok(Some(frame))) => {
                    if failures > 0 {
                        ok(format!(
                            "capture recovered after {failures} failed frame(s)"
                        ));
                        failures = 0;
                        last_log = None;
                    }
                    if state.should_stream() && handle.is_connected() {
                        let payload = json!({
                            "jpeg": sio::placeholder(0),
                            "width": frame.width,
                            "height": frame.height,
                            "monitor": frame.monitor,
                            "monitorName": frame.monitor_name,
                            "bounds": {
                                "x": frame.bounds.0,
                                "y": frame.bounds.1,
                                "width": frame.bounds.2,
                                "height": frame.bounds.3,
                            },
                            "ts": frame.ts,
                        });
                        // Best effort: on a slow uplink the supervisor can be
                        // seconds behind, and queueing stale frames only grows
                        // memory and latency. Skip instead of blocking.
                        if handle.try_emit_binary("frame", payload, vec![frame.jpeg]) {
                            if dropped > 0 {
                                ok(format!(
                                    "frame stream recovered after {dropped} dropped frame(s)"
                                ));
                                dropped = 0;
                                last_drop_log = None;
                            }
                        } else {
                            dropped += 1;
                            let now = Instant::now();
                            if last_drop_log
                                .is_none_or(|t| now.duration_since(t) >= Duration::from_secs(15))
                            {
                                warn(format!(
                                    "frame skipped: transport is behind ({dropped} dropped)"
                                ));
                                last_drop_log = Some(now);
                            }
                        }
                    }
                }
                Ok(Ok(None)) => {} // unchanged frame
                Ok(Err(message)) => {
                    failures += 1;
                    let now = Instant::now();
                    // Report the first failure, then at most one line every 15s.
                    if last_log.is_none_or(|t| now.duration_since(t) >= Duration::from_secs(15)) {
                        let extra = if failures > 1 {
                            format!(" ({failures} frames failed)")
                        } else {
                            String::new()
                        };
                        err(format!("capture: {message}{extra}"));
                        last_log = Some(now);
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                Err(join_error) => {
                    failures += 1;
                    err(format!("capture worker failed: {join_error}"));
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }

            let fps = fps.clamp(1, 20) as u64;
            let elapsed = started.elapsed().as_millis() as u64;
            let wait = (1000 / fps).saturating_sub(elapsed).max(10);
            tokio::time::sleep(Duration::from_millis(wait)).await;
        }
    });
}

/* ------------------------------------------------------------------ */
/* Consent prompt (M2 subset; the Windows dialog is M4)                */
/* ------------------------------------------------------------------ */

/// Console y/N prompt, serialized like agent.js `askConsole`:
/// background mode denies immediately, no answer within 60s denies.
fn spawn_consent_prompt(
    handle: TransportHandle,
    state: SessionState,
    tech: String,
    flags: &Flags,
    deferred: bool,
) {
    let unattended = flags.unattended;
    let background = flags.background;
    tokio::spawn(async move {
        if background {
            warn("consent prompt skipped (background mode)");
        } else {
            print!("  Allow {tech} to connect? (y/N) ");
            use std::io::Write;
            let _ = std::io::stdout().flush();
        }

        let granted = if background {
            false
        } else {
            let answer = tokio::time::timeout(
                Duration::from_secs(60),
                tokio::task::spawn_blocking(|| {
                    let mut line = String::new();
                    std::io::stdin().read_line(&mut line).ok();
                    line
                }),
            )
            .await;
            match answer {
                Ok(Ok(line)) => matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes"),
                _ => {
                    println!();
                    warn("No response - request denied.");
                    false
                }
            }
        };

        if granted {
            state.set_consented(true);
            state.request_reset();
            ok(if deferred {
                "Control allowed on this endpoint."
            } else {
                "Consent granted — streaming when the technician opens the viewer."
            });
            handle.emit("consent", json!({ "granted": true })).await;
        } else if deferred {
            // The session stays view-only; M4 posts the 'declined' state so
            // the server keeps control-class capabilities blocked.
            warn("Control declined. The session remains view-only.");
        } else {
            state.set_consented(false);
            handle.emit("consent", json!({ "granted": false })).await;
            err("Session declined.");
            if !unattended {
                tokio::time::sleep(Duration::from_millis(800)).await;
                std::process::exit(0);
            }
        }
    });
}

/// Visible disclosure, same wording as agent.js `supportBanner`. The Windows
/// balloon notification is M4.
fn support_banner(tech_name: &str) {
    warn("");
    warn("  ┌──────────────────────────────────────────────────────┐");
    warn("  │  REMOTE SUPPORT ACTIVE — VISIBLE SESSION             │");
    warn("  └──────────────────────────────────────────────────────┘");
    warn(format!(
        "  {} can view and control this screen.",
        if tech_name.is_empty() {
            "IT support"
        } else {
            tech_name
        }
    ));
    warn("  You can keep working normally. The session opens view-only;");
    warn("  the technician takes control only when needed.");
    warn("  This window stays visible for the whole session.");
}

/* ------------------------------------------------------------------ */
/* Workforce monitoring (M5)                                           */
/* ------------------------------------------------------------------ */

#[derive(Clone)]
struct MonitorCfg {
    employee: String,
    interval: u64,
    threshold: u64,
    shot: bool,
}

/// Shared on/off switch for the sampling loop; `monitor:enable` fills it,
/// `monitor:disable` clears it.
#[derive(Clone, Default)]
struct MonitorCtl {
    cfg: Arc<Mutex<Option<MonitorCfg>>>,
}

/// Periodic `monitor:sample` emitter. Runs for the agent's lifetime; each tick
/// re-reads the config so enable/disable/policy changes apply without a
/// restart. The first sample goes out ~2s after enable so the console sees
/// activity quickly, then every `intervalSeconds`.
fn spawn_monitor_task(
    handle: TransportHandle,
    state: SessionState,
    host_name: String,
    ctl: MonitorCtl,
) {
    tokio::spawn(async move {
        let mut sampler = monitoring::CpuSampler::new();
        let mut next = Instant::now();
        let mut primed = false;
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let cfg = ctl.cfg.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let Some(cfg) = cfg else {
                primed = false;
                next = Instant::now();
                continue;
            };
            if !handle.is_connected() || Instant::now() < next {
                continue;
            }
            next = Instant::now() + Duration::from_secs(if primed { cfg.interval } else { 2 });
            primed = true;

            let mut payload = activity::snapshot(&host_name, cfg.threshold);
            payload["employeeId"] = json!(cfg.employee);
            let (monitor, ..) = state.snapshot();
            if cfg.shot {
                let m = monitor.clone();
                if let Ok(Ok(Some(frame))) =
                    tokio::task::spawn_blocking(move || capture::capture_frame(&m, 900, 55)).await
                {
                    use base64::Engine;
                    payload["shot"] = json!(base64::engine::general_purpose::STANDARD.encode(&frame.jpeg));
                    payload["width"] = json!(frame.width);
                    payload["height"] = json!(frame.height);
                }
            }
            if payload["width"].is_null() {
                payload["width"] = json!(monitor.width);
                payload["height"] = json!(monitor.height);
            }
            let metrics = monitoring::sample(&mut sampler);
            payload["cpu"] = json!(metrics.cpu);
            payload["mem"] = json!(metrics.mem);
            handle.emit("monitor:sample", payload).await;
        }
    });
}

/// Workforce `sys:action` endpoints. Runs through the shell so no extra Win32
/// privileges are needed; `--no-system-actions` / SCREENLINK_TEST_NO_SYS
/// short-circuit this entirely.
fn system_action(action: &str) {
    let cmd = match action {
        "lock" => "rundll32.exe user32.dll,LockWorkStation",
        "logoff" => "shutdown.exe /l",
        "reboot" => "shutdown.exe /r /t 5 /c \"ScreenLink administrator request\"",
        _ => return,
    };
    let _ = std::process::Command::new("cmd.exe")
        .args(["/c", cmd])
        .spawn();
}

/* ------------------------------------------------------------------ */
/* Args                                                                */
/* ------------------------------------------------------------------ */

/// Reads an option in any of the three forms the product uses:
///
/// * `--name=value`  - what the installer and the docs mostly emit
/// * `--name value`  - the space-separated form (`--code ABC123`); the value is
///   the next token unless that token is another flag
/// * `--name`        - a bare flag, reported as `"true"`
///
/// Supporting the space-separated form matters: `install.ps1` writes
/// `--code $code` into `run-agent.vbs`, so without it the agent used to read the
/// session code as the literal string `"true"`, connect, and then never attach
/// to the session the user was actually invited to.
fn arg_value(argv: &[String], name: &str) -> Option<String> {
    let flag = format!("--{name}");
    let prefix = format!("--{name}=");
    let mut i = 0;
    while i < argv.len() {
        let a = &argv[i];
        if a == &flag {
            return Some(match argv.get(i + 1) {
                Some(next) if !next.starts_with("--") => next.clone(),
                _ => "true".to_string(),
            });
        }
        if let Some(v) = a.strip_prefix(&prefix) {
            return Some(v.to_string());
        }
        i += 1;
    }
    None
}

/// Numeric argument, `None` when absent or not a positive number.
fn arg_u32(argv: &[String], name: &str) -> Option<u32> {
    arg_value(argv, name)
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|v| *v > 0)
}

/// True for a bare flag present in argv.
fn flag(argv: &[String], name: &str) -> bool {
    let flag = format!("--{name}");
    argv.iter().any(|a| a == &flag)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn iso_now() -> String {
    // RFC3339 UTC, second precision (agent.js uses new Date().toISOString()).
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (y, mo, d, h, mi, s) = civil_from_unix(secs as i64);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.000Z")
}

/// Days-from-civil inverse (Howard Hinnant's algorithm) — no chrono dep.
fn civil_from_unix(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 - doe / 36_524 + doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (
        y,
        m,
        d,
        (rem / 3600) as u32,
        ((rem % 3600) / 60) as u32,
        (rem % 60) as u32,
    )
}

/* ------------------------------------------------------------------ */
/* Console                                                             */
/* ------------------------------------------------------------------ */

static LOG_SINK: std::sync::OnceLock<Mutex<Option<std::fs::File>>> = std::sync::OnceLock::new();

/// Background installs have no console; mirror every line into
/// `<config-dir>/agent.log` so support can audit what the endpoint did.
fn init_log_file(dir: &Path) {
    if let Ok(f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("agent.log"))
    {
        let _ = LOG_SINK.set(Mutex::new(Some(f)));
    }
}

fn sink(msg: &str) {
    let Some(m) = LOG_SINK.get() else { return };
    let Ok(mut g) = m.lock() else { return };
    let Some(f) = g.as_mut() else { return };
    use std::io::Write;
    let _ = writeln!(f, "{}", msg.strip_prefix('\u{1b}').unwrap_or(msg));
}

fn log(msg: impl Into<String>) {
    let m = msg.into();
    println!("[screenlink] {}", m);
    sink(&format!("[screenlink] {m}"));
}
fn ok(msg: impl Into<String>) {
    let m = msg.into();
    println!("\x1b[32m[screenlink]\x1b[0m {}", m);
    sink(&format!("[screenlink] {m}"));
}
fn warn(msg: impl Into<String>) {
    let m = msg.into();
    println!("\x1b[33m[screenlink]\x1b[0m {}", m);
    sink(&format!("[screenlink] {m}"));
}
fn err(msg: impl Into<String>) {
    let m = msg.into();
    println!("\x1b[31m[screenlink]\x1b[0m {}", m);
    sink(&format!("[screenlink] {m}"));
}

fn print_help() {
    println!(
        "ScreenLink native agent v{} (M3: capture + streaming + input)",
        VERSION
    );
    println!();
    println!("Usage: screenlink-agent [options]");
    println!();
    println!("Options:");
    println!(
        "  --server URL        ScreenLink server (default {})",
        screenlink_agent::transport::DEFAULT_SERVER
    );
    println!("  --code CODE         session code to join");
    println!("  --token TOKEN       persisted device token");
    println!("  --enroll-token T    one-use enrollment token (silent install)");
    println!("  --config-dir DIR    config.json location (default %%APPDATA%%\\ScreenLink)");
    println!("  --name NAME         device display name (default hostname)");
    println!("  --consent METHOD    interactive | deferred | attested");
    println!("  --unattended        mark device unattended");
    println!("  --background        background mode (no console interaction)");
    println!("  --insecure          skip TLS certificate verification");
    println!("  --yes               auto-accept consent prompts (launcher approval)");
    println!("  --fps N             stream frames per second (default 8)");
    println!("  --quality N         JPEG quality 20-95 (default 60)");
    println!("  --max-width N       downscale frames above N pixels wide (default 1600)");
    println!("  --no-gui-consent    use the console prompt instead of the Windows dialog");
    println!("  --no-system-actions disable command prompt / uninstall actions");
    println!("  --version           print version and build architecture");
    println!("  -h, --help          show this help");
}
