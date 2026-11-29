# ScreenConnect feature research → ScreenLink coverage

Research date: November 2026. Sources: public ScreenConnect product, features and pricing pages.

This document is a product-planning artifact, not marketing copy. It lists what the incumbent ships, what we shipped in v0.1, and what we deliberately defer.

---

## 1. What ScreenConnect sells

ScreenConnect is now positioned as three products plus add-ons:

1. **Remote Support** — attended, on-demand sessions for help desks.
2. **Remote Access** — unattended access to servers/workstations.
3. **Privileged Access (PAM)** — least-privilege elevation, one-time admin, approval workflows.
4. **ScreenConnect View** — live end-user camera sharing for physical/hardware issues.
5. **Backstage** — background troubleshooting without interrupting the user.
6. **Toolbox** — shared library of scripts/executables, push and run.
7. **Extensions / Marketplace** — 100+ integrations and custom extensions.
8. **On-premise** — self-hosted deployment for regulated buyers.

### Pricing (public, 2026)

| Plan | Annual (per tech/mo) | Monthly (per tech/mo) | Sessions/tech | Unattended agents |
|---|---|---|---|---|
| One | $30 (annual only) | — | 1 | 10 |
| Standard | $47 | $62 | 3 | Unlimited |
| Premium | $57 | $72 | 10 | Unlimited |
| Enterprise | Custom | Custom | Custom | Custom |

Standard includes Backstage, remote command line, Wake-on-LAN, recording, VoIP audio, mobile guest clients. Premium adds video auditing, diagnostics toolkit, camera sharing.

---

## 2. Feature inventory

### Connection & session basics

| Capability | ScreenConnect | ScreenLink v0.1 |
|---|---|---|
| On-demand session code | 5-digit code | 9-char code (no ambiguous chars) |
| Join link | Yes | Yes (`/join/CODE`) |
| Ad-hoc guest join | Yes | Yes (agent or browser) |
| Unattended access | Yes | Yes (persistent device token) |
| Session limits per tech | 1 / 3 / 10 by plan | Not enforced (single-tenant) |
| Multi-monitor | Yes | Yes |
| Session switching / handoff | Yes | Roadmap |
| Mobile guest clients (iOS/Android) | Standard+ | Roadmap |
| Browser-based guest | Limited | Yes, view-only |
| Per-session EXE launcher | Yes | Yes (Windows host; session code baked in) |

### Remote control & input

| Capability | ScreenConnect | ScreenLink v0.1 |
|---|---|---|
| Mouse / keyboard control | Yes | Yes |
| Unicode text input | Yes | Yes |
| Clipboard sync | Yes | Push text (pull is roadmap) |
| Blank guest monitor | Yes | Roadmap |
| Pause guest input | Yes | Yes (Control toggle) |
| UAC / elevated windows | Yes (elevation) | Only if agent runs elevated (UIPI) |
| Keyboard shortcuts / Ctrl+Alt+Del | Yes | Standard keys; SAS not implemented |
| Remote printing | Yes | Roadmap |

### Viewing & media

| Capability | ScreenConnect | ScreenLink v0.1 |
|---|---|---|
| Live screen streaming | Yes | Yes (JPEG over WSS) |
| Adaptive quality | Yes | Manual low/balanced/sharp + fps |
| WebRTC transport | Yes | Roadmap (currently JPEG relay) |
| Sound capture / VoIP | Standard+ | Roadmap |
| Camera sharing (View) | Premium add-on | Roadmap |
| Session recording | Standard+ | Client-side WebM (server archive roadmap) |
| Video auditing | Premium | Roadmap |

### Tools & troubleshooting

| Capability | ScreenConnect | ScreenLink v0.1 |
|---|---|---|
| In-session chat | Yes | Yes |
| File transfer | Yes | Yes (push chunked, pull by path) |
| Drag-and-drop transfer | Yes | Yes (push) |
| Remote command line | Standard+ | Yes (PowerShell) |
| Backstage (no user disruption) | Standard+ | Partial: commands/files without screen share |
| Toolbox | Yes | Yes (upload, push, run) |
| Wake-on-LAN | Standard+ | Yes |
| Reboot / lock / logoff | Yes | Yes |
| Remote diagnostics toolkit | Premium | Roadmap |
| Automations (if/then on events) | Yes | Roadmap |
| Extensions / marketplace | Yes | Roadmap (HTTP API first) |
| Consent-based employee monitoring | Not a core feature | Business add-on ($99/mo): idle/app/screenshot samples, visible remote support/control, device lock/restart/disable, per-device feature restrictions, no keystrokes |

### Security, admin & compliance

| Capability | ScreenConnect | ScreenLink v0.1 |
|---|---|---|
| Encryption in transit | AES-256 / TLS | TLS/WSS |
| Consent options | Multiple modes | Native Allow/Block dialog (console fallback); unattended opt-in |
| Audit log | Yes | Yes |
| CSV / custom reports | Yes | Sessions CSV + audit UI |
| SSO / SAML / LDAP / OAuth | Yes | Roadmap |
| Two-factor auth | Yes | Roadmap |
| Brute-force prevention | Yes | Login rate limit |
| Granular access / roles | Yes | Single admin role (roadmap) |
| Host pass / vendor access | Yes | Roadmap |
| MSI mass deployment | Yes | PowerShell installer (MSI roadmap) |
| On-premise | Paid license | Free, self-hosted |
| PAM | Separate product | Out of scope |

---

## 3. What we shipped (v0.1)

**Working end-to-end, tested:**

- Technician auth, dashboard, device list, session history
- 9-character session codes + share links
- Windows agent with GDI capture and Win32 input injection
- Consent prompt, visible agent, unattended opt-in
- Live canvas viewer with fit, fullscreen, monitor switch, quality/fps
- Mouse + keyboard control with normalized coordinates
- Chat, clipboard push, PowerShell, file push/pull, toolbox
- Lock / logoff / reboot actions
- Session recording (browser WebM)
- Audit events + CSV export
- Wake-on-LAN
- Browser view-only fallback (no install)
- Per-session Windows `.exe` launcher generated from the session code
- Business Workforce add-on: consent-first employee monitoring, visible remote
  support/full control, lock/restart/disable device, per-device feature
  restrictions, activity timeline, screenshots, retention, CSV export, $99/mo plan
- Responsive dark UI, marketing site, pricing page

**Partial:**

- Backstage: commands and file transfer work without viewing the screen, but there is no dedicated "background session" mode.
- Recording: client-side only; recordings are not uploaded to the server.
- Multi-user: one technician per session; no collaboration or handoff.

---

## 4. Deliberate omissions (and why)

| Omitted | Why |
|---|---|
| PAM / privilege elevation | Different buyer, compliance-heavy, not needed for the beachhead |
| VoIP / sound capture | Low usage in break/fix support; adds media complexity |
| Remote printing | Driver management is a product in itself |
| Mobile guest clients | Requires native apps and app-store cycles |
| Extensions marketplace | Premature; an HTTP API + webhooks is the 10x cheaper first step |
| Video audit archive | Storage/retention burden; add after recording upload |
| MSI packaging | PowerShell + scheduled task is enough for early design partners |

---

## 5. Where ScreenLink can win

1. **Price.** $12 vs $47–$72 per tech/month. Self-hosted is free. No annual lock-in.
2. **Simplicity.** One binary + one server + one SQLite file. No RMM bundle, no sales call.
3. **Data ownership.** Regulated/small buyers can run it on their own VPS; sessions never touch a vendor cloud.
4. **Consent-first UX.** Visible agent, explicit approval, plain-language audit log — a trust advantage over tools abused by scammers.
5. **Fast onboarding.** Agent install is one PowerShell line; browser fallback needs nothing.

## 6. Moats to build (next 12 months)

- WebRTC transport with adaptive bitrate → latency parity with incumbents
- Signed macOS/Linux agents → cross-platform parity
- Session recording archive + retention policies → compliance deals
- SSO + roles + tenant isolation → MSP multi-client deals
- Public API + webhooks → integrations without a marketplace
- Transparent status page + security whitepaper → trust for SMB buyers
