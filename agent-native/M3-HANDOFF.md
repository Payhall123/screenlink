# M1 + M2 + M3 complete — handoff to M4 (consent + session lifecycle)

Durable record so this work can be resumed without the original chat. Updated
2026-11-11. Project root: `C:\Users\USER\Desktop\screenlink`.

## M3 — DONE (2026-11-11)

Exit criteria met: pointer mapping is exact across monitors/scale, and
keyboard, wheel and text input reach the endpoint.

### What landed

| File | Contents |
|---|---|
| `src/input.rs` | `Action` + `parse(&Value)` decode the console `input` payload (`move`/`down`/`up`/`click`/`wheel`/`key`/`text`); `apply()` drives the existing Win32 primitives. `Modifiers::from_event` reads `ctrlKey`/`altKey`/`metaKey`. `is_printable_key` uses UTF-16 length so it matches agent.js's `key.length === 1` (non-BMP chars go through `text`). |
| `src/session.rs` | `monitor()` accessor so input mapping is locked to the display being captured. |
| `src/main.rs` | `input` events are consent-gated (`is_consented() && session_id().is_some()`, same as agent.js) and mapped through the current monitor's bounds. |
| `scripts/native-m3-test.js` | live gate: click + type into a topmost WinForms textbox, measure the cursor with a DPI-aware helper. |

### Evidence

- `cargo test`: 39 unit + 3 conformance green; `cargo fmt`/`clippy -D warnings`
  clean.
- Unit: payload decode (move/down/up/wheel/key/text, unknown ignored, missing
  button → left), UTF-16 printable-key parity, normalized pointer
  mapping/clamping, monitor-set validation, vk table.
- Live gate (local server, temp DB): a topmost WinForms textbox is clicked and
  typed into through the console socket.
  - `move (0.5, 0.5)` → cursor `960,540` on the 1920×1080 display, **0.0 px**
    from expected (DPI-aware measurement).
  - `click` focused the textbox; `text` + `key Enter` + `text` produced exactly
    `"ScreenLink M3 gate\r\nsecond line"`.
  - Consent was auto-granted and the server relayed input (control gate open).
- The gate was re-run against the staged `dist\screenlink-agent-x64.exe`
  (server on :3101) with the same result — the uploaded artifact is the one
  validated, not just `target\release`.
- The test uses no test-only hooks in the agent or server: it observes the
  cursor via `Cursor.Position` and the textbox via its own file mirror.

### M3 gotchas

- Run the gate's helper processes DPI-aware (`SetProcessDPIAware`), otherwise
  `Cursor.Position` reports logical pixels on a scaled desktop (1920×1080
  physical at 150% reads as 1280×720). The agent itself is DPI-aware because
  `capture::init()` runs at startup.
- The console `session:join` ack only has `hello.monitors` after the agent's
  hello is processed; poll/re-join until it appears. Do **not** join from an
  `agent:online` handler — the server re-emits it on every join and it loops.
- Text is ASCII-only in practice: both agent.js and the native port mask the
  Unicode code point with `& 0xff` before
  `keybd_event(KEYEVENTF_UNICODE)`. Non-ASCII needs `SendInput` (a later
  polish item), not a parity change.

## M2 — DONE (2026-11-11)

Exit criteria met: the viewer receives live JPEG frames from the native agent;
change detection, monitor switching, server-driven fps/quality/maxWidth and
capture-failure backoff all behave like `agent/agent.js` + `capture.js`.

### What landed

| File | Contents |
|---|---|
| `src/capture.rs` | monitor enumeration (`EnumDisplayMonitors` + `MONITORINFOEXW`, synthetic `all` virtual display, primary-first/x-sorted), cached GDI surfaces per size, BitBlt fallback chain (screen DC + `CAPTUREBLT` → `CreateDCW("DISPLAY")` → fresh `GetDC`), top-down 32bpp `GetDIBits`, FNV-1a change detection (same `step = max(4, len/8192)` formula as capture.js), single-pass BGRA→box-filtered RGB (precomputed spans + fixed-point reciprocals), `jpeg-encoder` 4:2:0 |
| `src/session.rs` | `SessionState`: attached/consented/enabled/workforce atomics, session id, fps/quality/max_width, current monitor, reset generation (`request_reset` forces the next frame through change detection) |
| `src/main.rs` | `hello` with real `monitors`; `agent:attach` (workforce auto-consent, deferred view-only, `--yes`/unattended auto-grant, console y/N prompt with 60s timeout and background deny); `stream:config` (fps/quality/maxWidth/monitor id); `session:ended` exit rules; capture task (`spawn_blocking` per frame, 15s error-log throttle, 500ms failure backoff, `1000/fps` pacing, best-effort frame emit) |
| `src/transport/mod.rs` | `TransportHandle` (cloneable emit/emit_binary/set_auth), `try_emit_binary` (drop stale frames when the supervisor is behind), and a correctness fix: drain stale offline commands **before** announcing `Connected`, or the handler's first emit (`hello`) could be dropped |
| `src/config.rs`, `src/hostinfo.rs` | restored to M1 parity: merge-patch save preserving unknown keys (`deviceId`, `lastSeen`), atomic tmp+rename, BOM tolerance; `auth_info` field set matches agent.js; MAC via `GetAdaptersAddresses` |
| `src/input.rs`, `activity.rs`, `system.rs`, `monitoring.rs` | written for M3/M5 (compiled + unit-tested, not wired to events yet) |

### Evidence

- `cargo test`: 37 unit + 3 conformance tests (2 `#[ignore]` manual capture
  benchmarks), `cargo fmt`/`clippy` clean.
- `cargo test --lib -- --ignored captures_a_real_frame` writes a real
  1600×900 JPEG to `%TEMP%\screenlink-frame.jpg`; decode verified with
  System.Drawing (1600×900 JPEG).
- Local live gate (`scripts/native-m2-test.js`, loopback server): 12 frames
  in 1.5s ≈ **7.2 fps**, ~107KB/frame, monitor `0`, bounds 1920×1080.
- Production gate (`https://screenlink.diveru.ink`): `--code` join →
  `hello.monitors` present in the console `session:join` ack (1 display),
  `consent {granted:true}` relayed to the technician, 20 valid JPEG frames in
  10s, monitor metadata + bounds correct. Frame rate there is limited by this
  host's ~35KB/s WAN uplink (55–110KB frames); the drop policy keeps latency
  and memory bounded (bursts at ~2ms, gaps up to ~1.7s).
- Production test devices/sessions/audit rows removed afterwards.

### Deployed artifacts (2026-11-11)

`build.ps1` rebuilt both arches after M3 and the release artifacts were
uploaded to the VPS distribution directory (plan §5); `manifest.json` says
`built: 2026-11-11T22:36:48Z`.

| File | Bytes | sha256 |
|---|---|---|
| `screenlink-agent-x64.exe` | 2,979,328 | `f7b62c3519e388438e4b7c16a7814e2375fbffb668a6d6bea529c9c05b53ab3d` |
| `screenlink-agent-arm64.exe` | 2,581,504 | `443f5e1c7432f9439894c2fa0526206c579ad30ee26e8391aa39f98fb20b782f` |
| `manifest.json` | 893 | `3adc6ecf3f8240aebc2d8fe7c3df1fb01e9cf08ca16e2ebd07d551fe656c3d71` |

Location: `/opt/screenlink/agent-native/` (owner `screenlink:screenlink`,
directory 755, files 644). `sha256sum` on the VPS matches `dist\manifest.json`
byte-for-byte. The deployable server tree (`server/`, `public/`, `deploy/`,
`agent/`, `package*.json`) is byte-identical to the VPS copy, and the running
service is executing it (started 03:41:27Z, four seconds after the last
`server/index.js` write).

Still M6: `GET /api/agent/native/:file` and the `install.ps1` native-first
path. The binaries are staged for distribution but are not yet served or
downloaded by the installer.

### M2 gotchas

- The console `session:join` ack only carries `hello` data **after** the
  agent's `hello` has been processed. Join again on `agent:online` (the server
  re-emits it on every join — guard the re-join to avoid a loop). Never assert
  `ack.monitors` on the very first join.
- Attended ad-hoc agents exit 1.2s after `session:ended` (agent.js parity);
  unattended/workforce agents stay online for the next session.
- Change detection samples every 4th byte of the BGRA buffer (identical to
  capture.js), i.e. effectively the blue channel — any visible change perturbs
  it.
- `windows-sys` locations: `GetTickCount64` is in
  `Win32::System::SystemInformation` (not `Threading`); `GetLastInputInfo`,
  `mouse_event`, `keybd_event`, `BlockInput` are in
  `Win32::UI::Input::KeyboardAndMouse`; `MONITORINFOEXW.monitorInfo` holds the
  RECT.
- This VM is slow (software GDI): release capture is ~140ms/frame for
  1920×1080→1600×900, hence ~7fps; real desktops should be faster.
- `try_emit_binary` is for the frame stream only; `hello`/`consent`/`set_auth`
  keep the awaiting send so control-plane messages are never dropped.


## M1 — DONE (2026-11-11)

Exit criteria met: transport module conformance-tested against a real
socket.io 4.8.4 server **and** gated live against the production VPS
(`https://screenlink.diveru.ink`), including `hello`/`heartbeat`.

### What landed

| File | Contents |
|---|---|
| `src/lib.rs` | module wiring (`config`, `hostinfo`, `transport`) |
| `src/transport/mod.rs` | supervisor + session loop: connect/auth, ping watchdog, reconnect backoff, `SetAuth`, TLS / `--insecure`, `build_ws_url` |
| `src/transport/engine.rs` | engine.io v4 codec (OPEN / ping / pong / message / close) |
| `src/transport/sio.rs` | socket.io v5 codec (CONNECT, DISCONNECT, EVENT, BINARY_EVENT, CONNECT_ERROR) |
| `src/config.rs` | BOM-tolerant `config.json`, merge-patch save preserving unknown keys, atomic write |
| `src/hostinfo.rs` | Windows host facts via `windows-sys` (`GetComputerNameExW`, `RtlGetVersion`, `GlobalMemoryStatusEx`), Node-style arch mapping |
| `src/main.rs` | CLI subset parity + connection lifecycle (see below) |

Transport surface (narrowed to what `agent/agent.js` actually uses):

- WS-only (no polling), namespace `/agent`, no socket.io ACK packets (the
  Node agent never uses them — verified).
- Reconnect backoff `min(1500ms * 2^n, 8s)` with ±50% jitter, 15s connect
  timeout, 1s watchdog tick against `pingInterval + pingTimeout` (deployed:
  20000 + 20000).
- `41/agent` from the server → `Disconnected` and **no** auto-reconnect
  (matches socket.io-client: `ondisconnect` → `destroy()`, which explicitly
  "ensures that reconnections don't get triggered"). Transport-level loss →
  `Disconnected` + reconnect.
- `44/agent,{...}` → `ConnectError { message }`; `main` exits 1 when the
  message contains `code` (agent.js parity), otherwise keeps retrying.
- `Transport::set_auth` — the Rust analogue of agent.js mutating
  `socket.auth` after registration (token set, `enrollToken` deleted), so a
  reconnect never re-redeems a consumed enrollment token.
- Binary attachments (`45<n>-ns,[...]` + raw frames) both directions.

`main.rs` lifecycle (agent.js parity):

- `hello` re-emitted on **every** connect/reconnect.
- `heartbeat {ts}` every 20s while connected + `lastSeen` persisted.
- `agent:registered` → persist `deviceId`/`token`/`server`/`name`/
  `consentMethod` (+ `enrollToken: null`) and swap live auth; console line
  matches agent.js (`device registered (xxxxxxxx)`).
- `agent:ready` → same persistence/auth swap when a token is present;
  `device id xxxxxxxx · attended|unattended`.
- `device:revoked` → error line + exit 0; supervisor exit (namespace
  disconnect) → warn + exit 0; Ctrl-C → graceful `Close` + exit 0.

## Wire format facts (verified, keep for future debugging)

- `sio::SioPacket::encode/decode` speak **socket.io strings only**; the
  engine layer adds the `4` MESSAGE prefix (`send_sio`). (A double-`4`
  encode bug was found and fixed with the raw wire probe.)
- Namespace prefix is `ns,` **only when a payload follows**; root-namespace
  packets have no comma.
- `BINARY_EVENT` = `5<n>-ns,[...]` followed by `n` binary WS frames.
- engine.io: OPEN `0{...}`, ping `2` (server → client; answer `3`), close
  `1`. Pongs from the server are ignored (engine.io v4 has no server pongs).
- Deployed server: socket.io **4.8.4**, pingInterval 20000, pingTimeout
  20000, maxPayload 8388608.

## Tests

```powershell
cargo test        # 37 unit + 3 conformance (2 manual capture tests ignored)
```

- Unit (37): engine/sio codecs, config merge/BOM, URL building, backoff,
  box downscale, JPEG encode, monitor JSON, session state, input/activity/
  system/monitoring helpers.
- Conformance (`tests/conformance.rs`) against the **real socket.io 4.8.4
  library** (`tests/mock-server.mjs`, fast pings 200/400ms):
  1. `handshake_json_binary_ping_and_reconnect` — auth echo, JSON + binary
     round-trips, ping-cycle survival, forced transport drop → backoff →
     reconnect → `agent:ready`, `set_auth` applies to the next handshake
     (reconnect echoes the swapped token, no enroll token).
  2. `auth_rejection_surfaces_as_connect_error` — `44/agent` → `ConnectError`
     with the server's message; supervisor keeps retrying; shutdown works
     while offline.
  3. `namespace_disconnect_stops_reconnection` — `41/agent` → `Disconnected`,
     then the event channel closes (no reconnect).
- `tests/wire-probe.mjs` — raw WS probe for byte-level debugging (not part
  of `cargo test`). Mock pings are 200ms by design: a client that doesn't
  pong is closed at ~600ms ("ping timeout"), which is expected.

Requires `node` on PATH; `socket.io` resolves from the repo-root
`node_modules` (4.8.4, same as deployed).

## Live gate evidence (production VPS, 2026-11-11)

All checks green against `https://screenlink.diveru.ink` (TLS via rustls +
webpki roots, no `--insecure`):

1. Enrollment token → `agent:registered`; DB `devices` row with correct
   `hostname`, `os` (`Windows_NT 10.0.26200`), `arch` (`x64`), `kind`
   (`native`), `install_mode` (`unattended`), linked `enrollment_token_id`.
2. `agent:ready` → `device id xxxxxxxx · unattended`.
3. `hello` accepted (server-side `device:update` path).
4. `heartbeat` → `devices.last_seen` advanced **while connected** (queried
   mid-run).
5. 75s run = 3+ full server ping cycles, no disconnect.
6. Restart with the persisted device token only → same device id, no
   re-registration (token auth path).
7. **Forced mid-session reconnect**: SSH local-forward to the server's
   loopback `:3000`, tunnel killed mid-session → immediate
   `disconnected (read failed: ... 10054) — reconnecting` → reconnect with
   the **device token**: same device id, `uses` on the enrollment token
   stayed 1, no duplicate device row. This is the live proof of the
   `set_auth` fix.
8. Consent-gating preserved: enrollment with `interactive` method creates a
   `pending` consent row — the native agent granted nothing silently.

Test devices/consents/tokens/audit rows were removed from the production DB
afterwards.

## Architecture notes / gotchas

- **The VPS is behind Cloudflare** (origin peers on `:443` are CF edge
  IPs). To force a client-side transport drop without touching production,
  use `ssh -N -L 127.0.0.1:9300:127.0.0.1:3000` and kill the tunnel — the
  agent's own reconnect then re-authenticates through the real server. Do
  not kill origin connections blindly (other users share them; mail is
  proxied through the same Caddy).
- **tokio mpsc shutdown**: the supervisor must honor `Shutdown` in its
  offline wait too. Otherwise a client whose handshake is always rejected
  (e.g. auth test) can never stop — `Transport::shutdown` would await
  forever. The offline `select!` also applies `SetAuth` (auth changes are
  never stale; emits queued while offline are dropped by design).
- **Mock `kill`**: `socket.disconnect(true)` server-side sends `41/agent`
  *first*, which by socket.io semantics stops reconnection. To test the
  reconnect path the mock closes the engine connection directly
  (`socket.client.conn.close()`).
- **arm64 build needs LLVM clang**: `ring` (rustls crypto) hard-requires
  clang for `aarch64-pc-windows-msvc` ("On Windows AArch64 we currently
  must use Clang to compile C code" — ring build.rs). Install with
  `winget install LLVM.LLVM`; `build.ps1` auto-adds
  `C:\Program Files\LLVM\bin` when `clang` is not on PATH and errors with
  that hint if it is missing. (The M0 arm64 exe was 137 KB because it
  predated the TLS deps; real arm64 binaries are ~2.2 MB.)
- PowerShell 5.1: `.ps1` files stay pure ASCII without BOM (M0 note still
  applies). Remote scripts over ssh: base64-pipe them
  (`$b64 = [Convert]::ToBase64String(...); ssh ... "echo $b64 | base64 -d | bash"`)
  — PS 5.1 mangles nested quotes.
- Server DB access on the VPS: `node:sqlite` `DatabaseSync` +
  `db.prepare(sql).run(...)` (there is no `db.run`). The `events` table
  keys on `session_id`, not `device_id`.

## Parity TODOs (explicitly deferred)

- `--background` is parsed but behavior (no console interaction, exit
  semantics) lands with M4/M6.
- Hostname fallback if `GetComputerNameExW` fails (agent.js falls back to
  `os.hostname()`); currently returns the machine name or empty.
- Consent UI parity (WinForms dialog, consent text pinning, banners,
  balloons, reveal, exit rules) is M4; M2 ships the minimal consent path only
  (`--yes`/unattended auto-grant, console y/N with 60s timeout, background
  deny).
- Input (`input.rs`), chat/commands (`system.rs`), monitoring
  (`monitoring.rs`), file transfer (`files.rs`) are written and unit-tested
  but not wired to socket events yet (M3/M5).

## Environment facts

- Host AMD64, PowerShell 5.1 (ASCII-only .ps1, no BOM).
- Rust stable 1.99.1; LLVM 23.1.5 installed via winget (arm64 builds).
- Node v22.23.2; repo-root `node_modules` has socket.io 4.8.4.
- `.\build.ps1` → `dist\screenlink-agent-{x64,arm64}.exe` + `manifest.json`
  (x64 smoke-tested automatically; arm64 cannot run on this host, verified
  via manifest sha256).
- VPS: `ssh -i C:\Users\USER\.ssh\kamatera_postal root@104.225.141.23`;
  server at `/opt/screenlink` (node `server/index.js` on `127.0.0.1:3000`,
  Caddy `:443`, DB `/opt/screenlink/data/screenlink.db`). Caddy also serves
  `mail.diveru.ink` (Postal) — do not disturb.
- Minting an enrollment token directly (when the console API is not
  available): insert `sha256(raw_token)` hex into `enrollment_tokens`
  (`id, token_sha256, mode, consent_method, created_by, created_at,
  expires_at, max_uses, uses`).

## Next — M3 (input)

Wire the existing `src/input.rs` to the server's `input` event and gate it on
`consented && enabled` (the server already gates control by consent). Parity
target: agent.js `input` handler — mouse move/click/down/up, wheel, key
down/up, `type` text, `hotkey` combos, plus the `--no-system-actions` guard.
Chat (`chat`) and remote commands (`cmd`) are M5; Windows consent dialog /
banners / balloons are M4.

Full plan: `docs/NATIVE-AGENT-PLAN.md` (§4 protocol, §6 milestones).
