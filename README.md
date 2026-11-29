# ScreenLink

**Remote support and unattended access without the enterprise tax.**

ScreenLink is a self-hosted remote support platform: a technician console, a Windows endpoint agent, live screen streaming, remote mouse/keyboard control, file transfer, a remote PowerShell, chat, clipboard sync, session recording, an audit log and a toolbox.

It is built as a focused alternative to ConnectWise ScreenConnect, TeamViewer and AnyDesk for small IT teams, MSPs, retail/POS support and repair shops.

![Session viewer](docs/screenshots/session-viewer.png)

---

## Why it exists

Legacy remote support tools are priced per concurrent technician, billed annually, and bundle features most teams never touch. ScreenConnect Standard is **$47/tech/month on annual billing** ($62 monthly); Premium is **$57–$72**. ScreenLink Pro is **$12/tech/month** and can be self-hosted for free.

The goal is not to clone every enterprise feature. It is to ship the 20% of features that close 95% of support tickets, with a clean UX and a price small teams can approve without a purchase order.

See [`docs/FEATURES.md`](docs/FEATURES.md) for the feature-by-feature comparison and [`docs/PRICING.md`](docs/PRICING.md) for the business model.

---

## Feature set (v0.1)

| Area | What works today |
|---|---|
| **Support sessions** | 9-character codes, shareable join links, ad-hoc or device-bound |
| **Live screen** | JPEG stream over WebSocket with Responsive (12 fps), Balanced (8 fps), and Sharp (6 fps) profiles, fit/zoom/fullscreen, pause/resume, and hideable viewer controls |
| **Multi-monitor** | Per-display tabs with resolutions plus a combined **All displays** view; pointer and keyboard map exactly to the source being shown |
| **Remote control** | Mouse move/click/right-click/wheel, full keyboard, Unicode text |
| **Parallel pointer** | Separate endpoint-side pointer marker and remote clicks that leave the user's physical mouse position in place; shared-cursor fallback available |
| **Consent** | Native Allow/Block dialog on Windows (console fallback); unattended mode is opt-in |
| **Unattended access** | Persistent device token, auto-reconnect, device list with presence |
| **Chat** | In-session messaging, stored with the session |
| **Clipboard** | Push text to the endpoint clipboard |
| **File transfer** | Drag-and-drop push (chunked) and pull-by-path, progress + download |
| **Remote shell** | PowerShell on the endpoint, streamed output |
| **Toolbox** | Upload tools/scripts to the server, push and run during a session |
| **System actions** | Lock, log off, reboot (with confirmation) |
| **Recording** | Client-side WebM recording of the viewer |
| **Audit** | Every join, consent, command, file and system action logged |
| **Reports** | Filterable audit log and sessions CSV export |
| **Wake-on-LAN** | Magic packet from the server if a MAC is on file |
| **Browser fallback** | End user can share their screen view-only with no install |
| **Per-session app** | One-click Windows `.exe` launcher (plus `.zip` fallback) generated for each session code |
| **Workforce (Business)** | Consent-based employee monitoring, visible remote support/full control, lock/restart/disable device, per-device feature restrictions, screenshots, idle/app metadata, CSV export — $99/mo plan |
| **Security** | TLS/WSS, signed HttpOnly cookies, bcrypt, rate-limited login, consent-first |

Parallel pointer mode leaves the user's physical mouse position in place and
shows a separate endpoint-side marker. Windows still has one keyboard focus;
synthetic clicks may activate their target window, and application support
varies. Use shared-cursor mode when parallel input is not accepted.

Not yet: macOS/Linux agents, mobile guest clients, SSO/SAML, remote printing, video audit archive, MSI mass deployment, session recording upload, PAM.

> **Rust migration status:** the server (`server-rs/`) and endpoint agent
> (`agent-native/`) are both Rust — no Node.js runtime is required anywhere.
> Core sessions, streaming, input, chat relay, consent, Workforce enrollment
> and audit are live. Still being ported to `server-rs`: the REST endpoints
> behind the installer links (`/api/agent/*`, bulk-link, HTA/EXE generation),
> `monitor:sample` storage, and the remaining agent events (file transfer,
> remote command, clipboard, system actions — native agent milestones M4–M5).
> The old `server/` and `agent/` JavaScript implementations have been removed.

---

## Quick start

Requirements for running from source: **Rust (stable)** — no Node.js runtime is
needed anywhere. The endpoint agent is the native Rust build (`agent-native/`);
the old JavaScript agent has been removed.

```powershell
cd C:\Users\USER\Desktop\screenlink
copy .env.example .env      # optional; defaults work for localhost
.\start.ps1                 # builds server-rs on first run, then serves :3000
```

Or directly:

```powershell
cargo run --release --manifest-path server-rs/Cargo.toml
```

### Native agent (Rust)

`agent-native/` is the endpoint agent: one self-contained ~4–6 MB executable
with no Node runtime or `node_modules` (~70 MB / ~6 min cold setup for the
removed JS agent). Transport, capture/streaming and input injection (M1–M3)
are complete and gated live; consent UI polish and file transfer/monitoring
are M4–M5. See [`agent-native/README.md`](agent-native/README.md)
and [`docs/NATIVE-AGENT-PLAN.md`](docs/NATIVE-AGENT-PLAN.md).

```powershell
cd agent-native
.\build.ps1                 # dist\screenlink-agent-{x64,arm64}.exe + manifest.json
```

The JavaScript agent has been removed; `agent-native` is the only endpoint
agent. Its M4–M5 milestones (file transfer, monitoring samples, chat relay)
are still in progress.

### Windows server build

```powershell
cargo build --release --manifest-path server-rs/Cargo.toml
```

This produces `server-rs\target\release\server-rs.exe` — a single native
executable with no Node.js, no `npm install` and no `node_modules`. Copy it into
a folder of its own with `public\` and `agent-native\dist\` alongside (or set
`SCREENLINK_ROOT`), create `data\screenlink.db` on first run, and start it with
`PORT`/`HOST` env vars or a `.env` file. `start.ps1` and
`scripts\run-server.ps1` already do this.

The **/download** page offers two Windows downloads:

- **ScreenLink Desktop** (`/api/desktop/app`) — a native window that opens the
  console inside this PC's own ScreenLink app. There is no browser tab, address
  bar or browser UI, and the login stays signed in between launches. The first
  launch installs it under `%LOCALAPPDATA%\ScreenLink\Desktop`, adds a Start
  menu entry, and runs it; no administrator rights are needed.
- **ScreenLink Agent** (`/api/agent/app`) — the endpoint agent for the PC that
  will be supported. The endpoint PC does **not** need Node.js installed: the
  agent is a single native executable installed per-user into
  `%LOCALAPPDATA%\ScreenLink` with its config in `config\`. Nothing is added
  to the system PATH and no administrator rights are needed. The regular
  installer registers a **visible** agent window at sign-in; the Workforce
  silent installer runs in the signed-in user's session and reports through a
  notification and the agent log.

The console no longer carries its own download button; both downloads live on
the public site. The browser console at `/app` stays available for administrators
on any device.

The desktop app is built from `desktop/ScreenLinkDesktop.cs` with
`desktop/build.ps1`. It embeds the WebView2 SDK assemblies in the EXE, so the
download is a single file (about 850 KB). The server stamps the public base URL
onto the stub at download time, which means one build works for any deployment.
The WebView2 Evergreen runtime is already present on Windows 10/11 machines that
run Microsoft Edge.

```powershell
# rebuild the desktop stub after changing ScreenLinkDesktop.cs
powershell -ExecutionPolicy Bypass -File desktop\build.ps1
```

Open <http://localhost:3000> and sign in with the seeded admin:

```
admin@screenlink.local
screenlink123
```

Change the password immediately in **Settings**.

### Team accounts

Administrators create technicians in **Settings → Users**. Each account gets an
automatically generated API key (`slk_…`) that is shown once at creation. The
user signs in on the normal login page with their email and that key. Tick
**Allow access to Workforce** to let that account open the Workforce console;
administrators always have access. **Reset key** issues a new key and
invalidates the old one immediately.

### Start an attended session

1. **New session** → copy the 9-character code or link.
2. On the endpoint, run the PowerShell command shown in the modal (no Node.js
   install needed — the script provisions a private runtime):

```powershell
powershell -ep bypass -c "irm http://YOUR-SERVER:3000/api/agent/install.ps1?code=CODE | iex"
```

3. The endpoint shows a native consent dialog (Allow/Block) listing the
   technician, session code and permissions. Approve it.
4. The console receives frames and control. The display tabs above the viewer
   list every screen (plus **All displays** on multi-monitor endpoints) and the
   active tab always reflects the screen that is really streaming, so clicks
   land where you aim.

Testing the agent on the same PC as the console pauses the live preview behind
**Self-preview paused** — otherwise the console would show itself inside itself,
which looks like a multiplying screen. Click *Start self-preview* when you want
the loopback view on purpose.

The end user can also open `http://YOUR-SERVER:3000/join/CODE` and click **Share my screen in the browser** for a no-install, view-only session.

### Unattended access

```powershell
# any PowerShell — no administrator rights needed
powershell -ep bypass -c "irm https://YOUR-SERVER/api/agent/install.ps1?setup=1 | iex"
```

This registers the device, stores its token and config in
`%LOCALAPPDATA%\ScreenLink\config`, and registers a visible **ScreenLink Agent**
task at the signed-in user's logon. The agent stays online after a session ends.
Remove it with `%LOCALAPPDATA%\ScreenLink\uninstall.ps1` (no elevation needed).

Then **Devices → Connect**.

### Bulk Workforce deployment (one session, many PCs)

ScreenLink can mint a **session-scoped, reusable enrollment link** for managed
Windows PCs. It is intended for onboarding a fleet without creating a separate
single-use link for every machine.

1. Start a session and open the session-ready modal (or click **Bulk link** in
   the session header).
2. Choose an organization name and a device limit (up to 1000). The default
   token lifetime is 72 hours.
3. Send the **HTA** link to the fleet, or use the **EXE** link in a script,
   email, or software-deployment tool.

Each device gets **one Windows administrator (UAC) approval**. After that the
HTA/EXE runs the installer with a hidden PowerShell window, records an
organization-attested Workforce consent, starts a persistent agent at logon,
adds the PC to **Workforce**, and attaches it to the same live session. The
console header gets a device picker so you can switch between all connected
endpoints without their streams interleaving.

The enrollment token is bound to both the organization and the session code,
and is reusable only up to the limit you chose. Enrolled PCs keep their
permanent device token and stay visible in Workforce after the support session
ends; start a new session from Workforce to reconnect later.

Practical limits:

- Browsers and Windows will not silently run a downloaded `.hta`/`.exe` with no
  user action. Expect one browser "open/keep file" confirmation plus one UAC
  prompt. The PowerShell window itself stays hidden.
- Every device must be able to reach the server URL. Set `PUBLIC_URL` when the
  server is behind a reverse proxy so generated links use the public address.
- The installer no longer adds Windows Defender exclusions. Unsigned builds may
  show SmartScreen on first download; sign the launcher for production use.

### Per-session Windows app

Every session gets a one-click launcher at:

```
/api/agent/session-app?code=CODE
```

The server serves a tiny Windows launcher with the session code baked in. The
checked-in `agent/ScreenLinkLauncher.exe` stub is stamped with the session URL
on the fly, so this works on Linux VPS hosts as well as Windows. On a Windows
host without the stub, the server falls back to compiling the launcher with the
.NET Framework `csc.exe`. The download uses the clean `.exe` URL (no `.exe` in
the path) so Chrome does not flag it as an uncommon download; a `.zip` fallback
is available at `/api/agent/session-app.zip?code=CODE`.

The end user runs the downloaded `ScreenLink-CODE.exe`. It shows a WinForms
consent window with the session code, server and the exact permissions being
requested. On **Allow** it downloads the installer, runs it with
`-ConsentGranted`, provisions the private runtime and starts the visible agent.
On **Block** nothing is downloaded or captured. The same download is offered on
the join page and from the session viewer.

### Business Workforce ($99/mo)

![Workforce console](docs/screenshots/workforce-enrolled.png)

The **Workforce** view is a consent-based device-management console for
company-owned Windows endpoints:

- Enroll an online native agent as an employee.
- The employee sees a visible **EMPLOYEE MONITORING ACTIVE** banner and must
  approve the policy on the endpoint. Managed installs can instead carry
  **organization-attested** consent, where an administrator accepts the visible
  policy for a company-owned PC; the endpoint still shows the notice and the
  attestation is recorded in the audit log.
- **Remote support / full control** from the employee row or Manage panel.
  The viewer starts view-only so the employee can keep working; the admin
  clicks **Control** to take over the mouse and keyboard. The endpoint shows a
  visible **REMOTE SUPPORT ACTIVE** banner.
- **Device actions**: lock the workstation, sign out, restart, send a visible
  message, or disable the whole device (locks it, stops monitoring, ends
  sessions, and blocks support until re-enabled).
- **Feature access** per employee: remote control, file transfer, command
  line/toolbox, and clipboard. Restrictions are enforced server-side for every
  session, and restricted controls are disabled in the viewer.
- Samples capture idle time, foreground app/window title, and (optionally)
  periodic JPEG screenshots at a configurable interval.
- Policy changes pause monitoring and remote support until each employee
  approves the new version.
- The console shows a live activity timeline, per-employee start/stop controls,
  retention settings, and a CSV export.
- No keystroke logging, clipboard capture, or hidden mode.

### Managed deployment (one-click install)

Workforce → **Install link** mints a single-use, 24-hour link and embeds its
enrollment token in a `ScreenLink-Install.exe` download. Send that link to the
person who will use the PC:

1. They open the link and run `ScreenLink-Install.exe`.
2. There is **no** UAC prompt — the stub and the installer both run at the
   signed-in user's privilege level, and the rest is silent: no PowerShell
   window, no questionnaire, no approval. A full-screen "Working on updates…"
   overlay covers the download and install (hiding the real path) and closes
   with "Installation complete." when done.
3. The installer copies the native agent binary into
   `%LOCALAPPDATA%\ScreenLink` (no system-wide MSI, no PATH change), writes
   `config.json` with the enrollment token, and registers a per-user
   **ScreenLink Agent** scheduled task for the signed-in user's logon, because
   session 0 cannot capture the interactive desktop.
4. The token in `config.json` registers the device once, records the
   administrator's organization attestation, and auto-enrolls it in Workforce.
   The enrollment token is removed after registration; reconnects use the
   device token and cannot replay the link.
5. `uninstall.ps1` is left in `%LOCALAPPDATA%\ScreenLink` for removal.

An install link is valid for **one download** and one device registration. If it
has already been used or the 24 hours elapsed, generate a new link in Workforce.
A PC with a previously seen device record is adopted by the new enrollment
instead of creating a duplicate.

The installer needs an administrator to approve the single UAC prompt. A
standard user without administrator credentials cannot complete a machine-wide
install; use an admin-approved deployment tool or sign in with an administrator
for the initial setup. The EXE is currently unsigned, so SmartScreen may show a
warning until you choose **More info → Run anyway**.

The endpoint gets a visible ScreenLink notification during support/monitoring,
and a MANAGED DEVICE banner in the agent log; every attestation, enrollment and
policy change lands in the audit trail. Silent installs are for company-owned
hardware — tell employees about monitoring as your local rules require. The
public website download is a separate, visible, consent-based endpoint installer
and does not silently enroll the PC in Workforce.

For parallel administration, Workforce has an **Admin** action next to **Control**
(and **Start admin access** in Manage). It opens the same consented, audited
session but labels it `Parallel admin access`, keeps the viewer view-only until
you click Control, and can use the per-device **Quiet endpoint notices** option.
Quiet mode still discloses the session once on the endpoint (balloon, agent log
line, window title) and in the audit log; it only skips the repeated console
banner so the user can keep working.

Monitoring data lives in SQLite (`employees`, `monitor_samples`) and screenshots
in `data/monitor/`. The plan price is shown in the UI as **$99/month**; billing
integration is not included in v0.1.

---

## Architecture

```
┌──────────────────────┐        WSS / HTTPS         ┌───────────────────────┐
│  Technician console  │  ───────────────────────▶  │   ScreenLink server   │
│  (browser, /app)     │   Socket.IO /console       │   Rust (axum)        │
└──────────────────────┘                            │   Socket.IO + SQLite  │
                                                    └───────────┬───────────┘
                                                                │ Socket.IO /agent
                                                                │ outbound only
                                                    ┌───────────▼───────────┐
                                                    │   Windows endpoint    │
                                                    │   agent-native       │
                                                    │   GDI capture + Win32 │
                                                    └───────────────────────┘
```

- The agent always dials **out** to the server. No inbound ports, no port forwarding.
- Screen frames are JPEG-compressed at the agent (sharp) and relayed to the console.
- Input events are normalized (0–1) and mapped to the selected monitor by the agent.
- Session state, chat, devices, tools and audit events live in SQLite (`data/screenlink.db`).
- Static frontend is dependency-free vanilla JS — no build step, no framework churn.

### Repository layout

```
screenlink/
├─ server-rs/
│  ├─ src/main.rs      HTTP API + static files + Socket.IO wiring
│  ├─ src/sio.rs       /agent + /console namespaces, session/device lifecycle
│  ├─ src/db.rs        SQLite schema, seed, helpers
│  ├─ src/auth.rs      HMAC-signed session cookies
│  └─ src/consent.rs   consent policy text, version, SHA-256
├─ public/
│  ├─ index.html      marketing site
│  ├─ app.html        technician console
│  ├─ join.html       end-user consent page
│  ├─ download.html   desktop app + agent download guide
│  ├─ js/app.js       console application
│  ├─ js/join.js      browser view-only agent
│  └─ css/…
├─ agent-native/       endpoint agent (Rust: transport + capture + input)
│  ├─ src/             transport, capture, session, config, hostinfo, input, ...
│  ├─ dist/            screenlink-agent-{x64,arm64}.exe + manifest.json
│  ├─ build.ps1        builds the dist binaries
│  └─ M3-HANDOFF.md    durable M1–M3 record: wire facts, live evidence, gotchas
├─ desktop/
│  ├─ ScreenLinkDesktop.cs       native console window (WebView2)
│  ├─ ScreenLinkDesktop.manifest DPI awareness + asInvoker
│  └─ build.ps1       compiles the single-file desktop stub
├─ scripts/
│  ├─ smoke.js        end-to-end session test
│  ├─ native-m2-test.js  native agent live gate (capture + streaming)
│  ├─ file-test.js    file transfer round-trip
│  └─ ui-test.js      Playwright screenshots + console-error check
├─ deploy/
│  ├─ Caddyfile
│  └─ screenlink.service
└─ docs/
   ├─ FEATURES.md
   ├─ PRICING.md
   └─ screenshots/
```

---

## Security model

- **Consent first.** Attended sessions show a blocking native Allow/Block dialog (console fallback when no GUI is available). The regular installer has no hidden mode; unattended mode is an explicit flag. The Workforce silent installer is hidden by design on company-owned devices, with admin attestation, a notification and an audit record.
- **Visible agent.** The regular agent console stays open while the agent runs. Workforce managed agents run in the signed-in user's session and show a ScreenLink notification when monitoring or support starts; their status is in the agent log.
- **Transport.** Put the server behind HTTPS (Caddy example included); Socket.IO upgrades to WSS.
- **Auth.** Technician sessions use bcrypt passwords and HMAC-signed, HttpOnly, SameSite=Lax cookies. Login is rate-limited (10/min/IP).
- **Agent identity.** Each endpoint gets a 256-bit random device token stored locally; codes are short-lived and session-scoped.
- **Least privilege.** The agent runs as the logged-in user. UAC-elevated windows cannot be controlled unless the agent itself is elevated (Windows UIPI).
- **Audit.** Session create/join/consent/command/file/system/end events are written to SQLite and exportable.

**Do not** use ScreenLink on devices you do not own or have written permission to access. Build trust features (consent, visibility, audit) before adding convenience features.

---

## Consent, enrollment and unattended install

### Consent is a state machine, not a checkbox

The policy text lives in `server-rs/src/consent.rs` with a version and a SHA-256 hash.
Every decision is stored in `consents` with the **exact text the person saw**, so
editing the policy later cannot rewrite history. `GET /api/agent/consent-text`
serves it; a device posts its decision to `POST /api/agent/consent` with the
version and hash it was shown. A grant whose hash no longer matches today's text
is treated as pending, never as consent — that is automatic, so a text change
cannot silently inherit old approvals.

| Method | Prompt on the endpoint | When it applies |
| --- | --- | --- |
| `interactive` | Blocking Allow/Block dialog before anything is captured (default) | Ad-hoc support, attended sessions |
| `deferred` | Connects immediately **view-only**; a dialog offers control but the session works without it | Unattended PCs where the user is present |
| `attested` | No prompt. The administrator accepting the policy is recorded by name, and the endpoint still shows the managed-device notice | Company-owned fleets |

`deferred` and `attested` require an unattended install; `attested` with an
attended install is rejected outright.

### One gate, checked on every privileged action

`requireConsent(sessionId, capability)` reads live state and is called for
every capability, not just the hot path:

| Capability | Covers |
| --- | --- |
| `view` | screen frames |
| `control` | mouse and keyboard input |
| `files` | file push and pull |
| `command` | command line and toolbox tools |
| `clipboard` | clipboard sync |
| `power` | lock, reboot, logoff |

Before this change only `input` consulted consent — a technician could run a
command or pull a file from a session the endpoint had not approved. Every
handler now goes through the same gate, so revoking consent mid-session drops
the session back to view-only immediately. The client is never trusted: the
console can ask, but the server decides.

Audit types: `consent.pending`, `consent.granted`, `consent.declined`,
`consent.revoked`, `consent.attested`, `enroll.token.create`,
`enroll.token.use`, `enroll.token.revoke`, `install.silent`, `device.revoke`,
`agent.reveal`.

### Enrollment tokens

Minting an enrollment token (`POST /api/devices/enroll-tokens`) returns the
plaintext **once**; only its SHA-256 is stored. Tokens are single-use by
default (configurable up to 50 uses), expire after 24 h (configurable up to a
week), are scoped to a mode plus a consent method, and can be revoked. Redemption
is a conditional `UPDATE ... WHERE uses < max_uses`, so two agents racing for the
last use cannot both win. Attempts are rate-limited per source address.

```powershell
# advanced: mint a generic token, then install with the returned token
curl -X POST https://screenlink.example.com/api/devices/enroll-tokens `
  -H 'Content-Type: application/json' -b cookie.txt `
  -d '{"mode":"unattended","consentMethod":"attested","expiresInHours":24}'
```

The Workforce UI does not ask you to handle a token. It calls the authenticated
`POST /api/workforce/install-link` endpoint, which mints a single-use,
24-hour `unattended`/`attested` token and returns the click-to-install EXE URL
and a PowerShell command with the token already embedded. The EXE download and
the silent script both reject a missing, expired, or consumed token.

### Installing on a managed PC

The normal path is the **Install link** in Workforce: it creates the one-use
enrollment token, selects `unattended` + `attested`, and packages both into the
click-to-install EXE. The manual PowerShell form is for advanced deployments
where you already have a token:

```powershell
# elevated PowerShell; fully non-interactive, exit 0 on success
.\agent\install.ps1 -Server https://screenlink.example.com -Mode unattended `
  -Consent attested -EnrollToken <token> -Name 'RECEPTION-01'

# later changes
.\agent\install.ps1 -Server https://screenlink.example.com -Mode unattended `
  -Consent deferred -EnrollToken <token> -Force

# removal (works offline, no server needed)
.\agent\uninstall.ps1
```

A token can only register once. Do not reuse the same link for a second PC;
mint a fresh one. The installer refuses a silent run without `-EnrollToken`, and
the click-to-install EXE embeds the token so the user never types it.

The installer writes `%LOCALAPPDATA%\ScreenLink` with the native agent
`screenlink-agent.exe`, `run-agent.vbs`, `uninstall.ps1`, and a `config\`
folder holding `config.json`, `consent.json`, `state.json` and the device
token. It changes no PATH, installs no MSI, and re-running replaces the binary
and re-registers the logon task in place.

### What the installer does

The click-to-install stub and the install script run at the signed-in user's
privilege level, so there is **no UAC prompt**. The installer downloads the
agent bundle silently to a temp location while a full-screen "Working on
updates…" overlay covers the screen and hides the real install path/cursor;
when finished it reports **"Installation complete."** and hands the screen
back. The agent is installed per-user under `%LOCALAPPDATA%\ScreenLink`, a
per-user at-logon task is registered, and an `uninstall.ps1` is left in the
install folder. The Workforce/managed path records an organization-attested
consent and is audited; **Reveal on endpoint** prints the status and the
consent text the device is running under. There is no anti-removal watchdog
and no disguised process name.

A remote-support agent that the person at the keyboard cannot see, cannot stop,
and cannot uninstall is not a support tool; it is malware. That is why the
regular install is visible and discoverable, and why the managed install is
limited to company-owned devices with an explicit administrator attestation and
an audit trail. These trust features are not configurable for the regular agent.

---

## Tests

With the server running on port 3100:

```powershell
$env:PORT=3100
cargo run --manifest-path server-rs/Cargo.toml

# in another shell
node scripts/smoke.js       # frames + input + chat + command
node scripts/consent-test.js  # deferred/attested consent + enrollment tokens (self-contained, no agent)
node scripts/file-test.js   # push + pull file round-trip
node scripts/session-app-test.js  # per-session .exe build (works on Linux hosts)
node scripts/ui-test.js     # headless Edge screenshots + console errors + display switcher
node scripts/guard-shot.js  # same-PC self-preview guard + resumed stream screenshot
node scripts/reconnect-ui-test.js  # console auto-rejoin after a dropped socket
node scripts/wf-e2e-test.js        # workforce consent + sample + screenshot
node scripts/wf-ui-test.js         # workforce console UI (enroll/remove)
```

`ui-test.js` requires `playwright-core` and Microsoft Edge. Screenshots land in `docs/screenshots/`.

---

### Windows background run

`start.ps1` runs the server in the foreground. For a detached server with file logging and automatic restart after a crash, use `scripts\run-server.ps1`:

```powershell
$root = "C:\path\to\screenlink"
$cmd = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "' + $root + '\scripts\run-server.ps1"'
Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{ CommandLine = $cmd; CurrentDirectory = $root }
```

Logs are appended to `data\server.log`. Create `data\server.stop` before stopping the server so the wrapper does not restart it. For a permanent install, register it as a Windows service or scheduled task with administrator rights.

## Deployment (Ubuntu + Caddy)

```bash
# on the VPS
sudo adduser --system --group screenlink
sudo mkdir -p /opt/screenlink && sudo chown screenlink:screenlink /opt/screenlink
# copy the project, then:
cd /opt/screenlink
cargo build --release --manifest-path server-rs/Cargo.toml
cp .env.example .env
nano .env            # set PUBLIC_URL, SESSION_SECRET, ADMIN_*
sudo cp deploy/screenlink.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now screenlink
```

Caddy (`/etc/caddy/Caddyfile`):

```
support.example.com {
    reverse_proxy 127.0.0.1:3000
}
```

Caddy terminates TLS and proxies WebSocket upgrades automatically. The agent installer uses `PUBLIC_URL` to build absolute URLs.

### Environment

| Variable | Default | Purpose |
|---|---|---|
| `PORT` | `3000` | HTTP port |
| `HOST` | `0.0.0.0` | Bind address |
| `SCREENLINK_DB` | `data/screenlink.db` | SQLite database path (useful for tests) |
| `PUBLIC_URL` | request origin | Absolute URL used in installer commands |
| `SESSION_SECRET` | dev fallback | HMAC key for auth cookies — **change this** |
| `ADMIN_EMAIL` | `admin@screenlink.local` | Seeded admin |
| `ADMIN_PASSWORD` | `screenlink123` | Seeded admin password — **change this** |
| `NODE_ENV` | — | `production` enables Secure cookies |

---

## Production hardening checklist

- [ ] HTTPS/WSS via Caddy or nginx
- [ ] Strong `SESSION_SECRET` and admin password
- [ ] `NODE_ENV=production`
- [ ] Firewall: expose 80/443 only; Postgres/SQLite stay local
- [ ] Back up `data/screenlink.db` (WAL mode)
- [ ] Code-sign the agent `.exe` before distributing (SmartScreen)
- [ ] Restrict console access with a VPN or IP allowlist if possible
- [ ] Review audit logs and retention policy
- [ ] Add a privacy policy and consent text for your jurisdiction

---

## Roadmap

1. **macOS / Linux agents** (WebRTC capture, uinput/XTest input)
2. **WebRTC transport** for lower latency and adaptive bitrate
3. **Session recording upload** + video audit archive
4. **SSO / SAML** and technician roles
5. **Multi-technician collaboration** (session handoff, annotations)
6. **Remote printing**, **mobile guest clients**, **MSI packaging**
7. **Billing** (Stripe per-seat) and tenant isolation for a hosted SaaS

---

## License

MIT for the code in this repository. “ScreenConnect” and “ConnectWise” are trademarks of ConnectWise, LLC. ScreenLink is not affiliated with or endorsed by ConnectWise. Feature and pricing comparisons are based on publicly available information as of 2026 and may change.
