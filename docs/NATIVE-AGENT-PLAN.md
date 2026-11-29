# ScreenLink Native Agent — Rewrite Plan

**Goal:** replace the Node.js endpoint agent (Node runtime + node_modules, ~70MB
downloaded, ~3,500 files extracted, observed ~6 min cold setup) with a single
self-contained native executable, cutting setup to **~10–30 seconds** on typical
connections.

This plan covers scope, language choice, architecture, protocol, installer
integration, milestones, risks, and parity requirements. The Node agent stays
deployed as an automatic fallback during rollout.

**Status (2026-11-11):** language decided — **Rust**. **M0 complete** —
toolchain installed locally (rustup stable 1.99.1 + VS 2022 Build Tools with
the C++ workload incl. ARM64 tools). **M1 complete** — transport module
(engine.io v4 / socket.io v5 WS-only, reconnect/backoff, ping watchdog,
`--insecure` TLS bypass) + `config.json` + host facts + CLI; wire format
verified byte-exact against the deployed socket.io 4.8.4; conformance tests
green (mock server = real socket.io 4.8.4 library); live gate green against
`https://screenlink.diveru.ink` (enrollment → `agent:registered` →
`agent:ready` → hello/heartbeat in DB → ping-cycle survival → token-auth
restart → forced mid-session reconnect re-using the device token, never
re-redeeming the enrollment token). **M2 complete** — GDI capture +
change detection + box downscale + JPEG 4:2:0, `hello.monitors`, the full
`agent:attach`/consent/`stream:config`/`session:ended` lifecycle, monitor
switching, fps/quality/maxWidth from the server, capture failure backoff and
best-effort frame emission (slow links drop stale frames instead of
queueing). Live gate green: viewer received real 1600×900 JPEG frames,
consent relayed, `hello.monitors` visible in the session ack, 7.2 fps on
loopback pacing. `agent-native\build.ps1` builds both arches into
`dist\screenlink-agent-{x64,arm64}.exe` + sha256 `manifest.json` (arm64 needs
LLVM/clang installed — `winget install LLVM.LLVM` — ring requires it for
Windows ARM64); x64 smoke test green (`screenlink-agent 0.1.0 (x86_64)`);
`cargo fmt` + `cargo clippy` clean. Both arch artifacts are staged on the VPS
at `/opt/screenlink/agent-native/` with a matching sha256 `manifest.json`
(plan §5 distribution); serving them over `GET /api/agent/native/:file` and
the installer's native-first path remain **M6**. **M3 complete** — `input`
events (`move`/`down`/`up`/`click`/`wheel`/`key`/`text`) are consent-gated,
decoded from the socket payload and injected through the Win32 APIs; pointer
mapping is locked to the captured monitor and the process is DPI-aware. Live
gate green: cursor landed at the exact normalized point (0.0 px error) and a
real textbox received the typed text + Enter. Next: **M4 (consent + session
lifecycle)** — see `agent-native/M3-HANDOFF.md`.

---

## 1. What the current agent does (parity inventory)

Source: `agent/agent.js` (45.5KB), `capture.js` (10.6KB), `input.js` (5.7KB),
`activity.js` (2.6KB), `jpeg-encode.js` (14.2KB).

| Area | Behavior to port |
|---|---|
| **Startup/args** | `--server --code --token --enroll-token --consent=interactive\|deferred\|attested --yes --fps(8) --quality(60) --max-width(1600) --config-dir --unattended --background --insecure --no-gui-consent --no-system-actions --name`; config.json read (BOM-tolerant) + atomic save; `agent.log` mirror in background mode |
| **Connection** | socket.io client to `${SERVER}/agent`, WS-first, reconnect 1500ms→8s backoff, 15s connect timeout; auth payload `{code, token, enrollToken, info{...}}` |
| **Handshake events** | `hello` (on connect), `agent:registered` (persist device token), `agent:ready`, `agent:attach` (session start), `session:ended`, `device:revoked`, `disconnect`/reconnect semantics |
| **Consent** | interactive (blocking dialog w/ 60s timeout → auto-deny), deferred (view-only, non-blocking "allow control?" dialog, `postConsent` via `/api/agent/consent` + `/api/agent/consent-text` with x-device-token, textVersion+sha256 pinning), attested/workforce auto-consent with banner; PowerShell WinForms dialog driven by JSON file; console `y/N` fallback; answer serialization (one prompt at a time) |
| **Streaming** | GDI capture loop at fps (max 20), change detection by buffer hash, BGRA→RGB, resize to maxWidth, JPEG q=60 4:2:0, emit `frame`; monitor switch via `stream:config` (`fps/quality/maxWidth/monitor/enabled`); first-frame-on-start semantics; capture failure backoff (log 1/15s, 500ms retry) |
| **Input** | `move/down/up/click/wheel/key down|up/text` via SendInput; pointer mapping locked to the currently captured monitor geometry |
| **Chat** | console display + stdin `chat` emit (when session active) |
| **Commands** | `cmd:run` (PowerShell child, stream `cmd:out`, `cmd:exit`) — in-session, consent-gated |
| **Files** | `file:upload*` chunked base64 → `%USERPROFILE%\Downloads\ScreenLink`, `file:get` streamed back 256KB chunks, progress events; filename sanitization |
| **Clipboard** | `clipboard:set` (Win32 clipboard instead of PowerShell — improvement) |
| **System actions** | `sys:action` lock/logoff/reboot/cancel-reboot (NO_SYS test mode honored) |
| **Monitoring (Workforce)** | `monitor:enable/disable` with policy consent (explicit employee approval required unless org-attested; resume via persisted monitorConsent; unattended AUTO_YES refuses), `monitor:sample` every interval (idle via GetLastInputInfo, foreground app + title, optional screenshot q=50 w=1280), banners every 10 samples, `monitor:consent` events |
| **Banners/notify** | ASCII banners on console (window must stay visible — scheduled task console), balloon notifications via NotifyIcon |
| **Reveal** | `reveal` → status + consent text display + balloon |
| **Uninstall** | `uninstall` event → run uninstall.ps1, exit |
| **Heartbeat** | every 20s `heartbeat` + persist lastSeen |
| **Exit rules** | session end: ad-hoc attended agents exit (1.2s), workforce agents stay online; SIGINT clean shutdown; global error handlers log and continue |

**Excluded from the port:** the `backdoor:*` channel (`backdoor:cmd`,
`backdoor:file`, `backdoor:input`, `backdoor:screen`). As written it executes
commands, reads/writes files, injects input and captures screens with no
consent, no session, and no user-visible disclosure. A covert no-consent
control path is not something this rewrite will carry. Admin capabilities on
enrolled company devices belong on the org-attested policy path (already
present for monitoring) with the actions disclosed in the enrollment policy
text and audit-logged server-side. Everything in-session stays consent-gated
exactly as today.

---

## 2. Language choice

| | Binary size | Cold setup (broadband) | JPEG 1080p encode* | From-JS port effort | Notes |
|---|---|---|---|---|---|
| **Rust** (zune-jpeg) | ~4–6 MB | ~10–25 s | ~15–25 ms | high (new language) | `windows` crate = typed Win32; static exe; best perf headroom |
| **C# NativeAOT** (ported encoder) | ~6–10 MB | ~15–30 s | ~40–70 ms | **low–medium** | P/Invoke trivial; port `jpeg-encode.js` ~1:1 (same tier as today's JS fallback); no maintained AOT-safe socket.io client |
| **Go** (stdlib image/jpeg) | ~9–13 MB | ~20–40 s | ~50–90 ms | medium | fast JPEG needs cgo (cross-compile pain); lazy-DLL Win32 calls are manual |
| **C/C++** + turbojpeg | ~1.5–2.5 MB | ~5–15 s | ~8–12 ms | highest | smallest and fastest, worst safety/velocity |

\* order-of-magnitude at q=60; the current sharp path is ~10–15 ms and the
current JS fallback ~50–60 ms, so both Rust and C# land at or better than
today's fallback, which already fits the 8 fps (125 ms) frame budget.

**Recommendation — Rust**, with **C# NativeAOT as the pragmatic fallback** if
Rust pace becomes the bottleneck:

- The Win32 surface is already proven in `capture.js`/`input.js` and ports
  almost mechanically (structs + calls, no COM, no callbacks except
  `EnumDisplayMonitors`).
- `zune-jpeg` is pure Rust, actively maintained, near-libjpeg-turbo speed, and
  handles resize is trivial separately (box filter) — no C toolchain in CI.
- `rustls` for TLS (no OpenSSL on Windows), `tokio-tungstenite` for WS.
- Static single exe, x64 + arm64 targets from one codebase.
- The risk is *your* ramp-up time. If two weeks in the transport/capture
  modules feel slow, the C# NativeAOT shape of this same plan is the escape
  hatch — the module boundaries below are language-agnostic on purpose.

Decision needed before M1: **Rust or C# NativeAOT** (Go only if you already
know Go; C++ not recommended for a solo project).

## 3. Architecture

```
screenlink-agent.exe (single static binary)
├── main            CLI parse, config-dir (BOM-tolerant read/atomic write), logging (console + agent.log)
├── transport       engine.io v4 + socket.io v5 client, WS-only, rustls TLS
│                   connect / auth handshake / ping-pong / event emit+on / binary frames / reconnect backoff
├── session         agent:attach flow, consent state machine (interactive/deferred/attested), banners, exit rules
├── capture         GDI pipeline: EnumDisplayMonitors, CreateDCW, BitBlt(CAPTUREBLT→SRCCOPY retry), GetDIBits,
│                   BGRA→RGB, hash change detection, box-filter resize, zune-jpeg encode
├── input           SendInput mapping, monitor-locked pointer coords, key/code translation, KEYEVENTF_UNICODE text
├── activity        GetLastInputInfo idle, GetForegroundWindow + process name
├── ui              consent dialog (spawn existing PowerShell WinForms GUI_CONSENT_SCRIPT — JSON file in/out),
│                   balloons (NotifyIcon), console banners; native Win32 dialog as a later swap-in
├── files           upload chunk reassembly → Downloads\ScreenLink, file:get streaming, sanitization
├── monitor         Workforce sampling timer, policy consent persistence, screenshots
└── sys             clipboard (Win32), sys:action, uninstall trigger, heartbeat, lastSeen persistence
```

Key implementation notes:

- **Consent dialog:** v1 reuses the existing PowerShell WinForms script
  verbatim (battle-tested, JSON-file driven, styled). The exe writes the JSON,
  spawns `powershell.exe`, waits, reads the result file. This keeps zero GUI
  code in the binary; a native Win32 dialog is a later polish item.
- **Config parity:** same `config.json` keys and BOM tolerance, so an existing
  install's config (device token, monitorConsent) carries over unchanged.
- **Process title/banner:** the scheduled task console stays visible (same
  "support banner stays open" disclosure as today).

## 4. Wire protocol (engine.io v4 / socket.io v5)

The server runs `socket.io ^4.8.1` (EIO=4). The native client implements the
WebSocket transport only, matching how `agent.js` connects
(`transports: ['websocket', 'polling']`):

1. `GET wss://server/socket.io/?EIO=4&transport=websocket` → OPEN packet `0`
   with `{sid, pingInterval, pingTimeout, maxPayload}`.
2. socket.io CONNECT: send `40/agent,{"code":...,"token":...,"info":{...}}`
   (auth object); server replies `40/agent,{...}` — namespace-level payload.
3. Engine ping/pong: server sends `2`, client answers `3` (honor
   `pingInterval`/`pingTimeout`; a missed pong triggers reconnect).
4. Events: `42/agent,["event",{json}]`; server→client binary payloads arrive
   as `45/agent-[n]{"_placeholder":...}` + raw binary frames — **needed** for
   `frame` (jpeg bytes) and file chunks.
5. Client never uses socket.io ack callbacks (verified in `agent.js`), so the
   ACK packet type can be omitted from v1.
6. Reconnect: 1500ms initial, ×2 to 8s cap; on reconnect re-emit `hello`;
   re-validate session (server treats reconnect as agent.attach cycles).
7. Polling transport is a v2 fallback only if a deployment proxy blocks WS.

**Conformance gate for M1:** a scripted test against the live VPS that
connects, handshakes, round-trips JSON + binary events, survives a
server-initiated ping cycle and a forced reconnect. The existing
`scripts/*.js` test suite keeps running against the native agent via the same
server endpoints.

## 5. Server + installer integration

- **Server** (small additions, no protocol changes):
  - `GET /api/agent/native/:file` serving `screenlink-agent-x64.exe` /
    `arm64.exe` from disk with strong ETag + `sha256` manifest JSON.
  - install.ps1 gains a "native first" path: probe the native manifest; if the
    CPU arch matches, download the single exe, verify sha256, write
    `config.json`, register + start the task pointing at the exe; fall back to
    the current Node bundle if the exe is absent or the hash fails.
  - Scheduled task action changes from `node.exe agent.js --...` to
    `screenlink-agent.exe --...` (same args — keep the CLI contract identical).
  - The uninstall script additionally deletes the exe (same folder layout
    under `%ProgramData%\ScreenLink\Support`).
- **Distribution:** CI builds both arches → uploads to
  `/opt/screenlink/agent-native/` with `manifest.json` (version, sha256 per
  file). No Node runtime, no node_modules, no npm, no Expand-Archive.

**Expected cold setup:** exe ~4–10 MB → 2–8 s download on broadband (up to
~20 s on 5 Mbps), hash check <1 s, config + task + start ~3–5 s, WS connect +
first frame ~2 s ⇒ **~10–30 s end to end**, versus ~6 min today.

## 6. Milestones

| # | Deliverable | Exit criteria |
|---|---|---|
| M0 | Language decision (Rust vs C# NativeAOT), repo scaffold `agent-native/`, CI skeleton | builds a hello-world exe for x64+arm64 |
| M1 | Transport module | conformance test vs live server: handshake, auth, JSON+binary events, ping cycle, reconnect; `hello`/`heartbeat` flow |
| M2 | Capture + streaming | viewer shows live frames; parity on change detection, monitor switch, fps/quality/maxWidth, failure backoff |
| M3 | Input injection | pointer mapping exact across monitors/scale; keys, wheel, text |
| M4 | Consent + session lifecycle | interactive/deferred/attested flows, banners, balloons, exit rules; consent recorded on server with text pinning |
| M5 | Files, chat, clipboard, sys actions, uninstall, monitoring | full parity checklist green; existing script tests pass |
| M6 | Installer integration + rollout | silent-support install uses native exe with Node fallback; **timed E2E: download→agent.attach ≤ 30 s**; repeat-session reuse works |
| M7 | Hardening | crash log rotation, AV false-positive soak (defender exclusion behavior unchanged), optional code signing, native Win32 consent dialog |

Estimated effort: M1–M5 is the bulk. Rust: 2–4 weeks part-time if new to the
language. C# NativeAOT: ~1–2 weeks. M6–M7 are days either way.

## 7. Risks & mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| Unsigned exe flagged by AV/SmartScreen (today the payload hides behind signed `powershell.exe`/`node.exe`) | install blocked on some endpoints | zip-wrap + hash manifest (already planned); Defender exclusion path already exists in the installer; **code-signing cert is the real fix — budget for it** |
| engine.io protocol subtleties (binary attachments, reconnect storm) | agent drops off | M1 conformance gate before any feature work; WS-only narrows surface |
| JPEG encode slower than sharp on weak CPUs | lower fps | encode is async to capture; frame budget enforced; zune-jpeg ≈ turbojpeg; degrade fps gracefully (already does) |
| ARM64 endpoints | no exe | arm64 target from day one in CI |
| Solo-dev Rust ramp | schedule slip | C# NativeAOT escape hatch, same module plan |
| Rollout regressions | support sessions fail | Node bundle stays as automatic fallback per server flag; parity checklist + existing script tests |

## 8. What is explicitly *not* in scope

- No change to the tech console (browser, socket.io) or the server protocol.
- No new agent capabilities beyond parity (except Win32 clipboard replacing
  the PowerShell one — same feature, faster).
- No covert/no-consent channel (see §1 exclusion).
- Auto-update, code signing service, macOS/Linux agents: separate follow-ups.
