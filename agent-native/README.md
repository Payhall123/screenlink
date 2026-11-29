# ScreenLink native agent (Rust)

Single self-contained Windows executable replacing the Node.js endpoint
agent (Node runtime + node_modules, ~70 MB download, ~6 min cold setup) with
a ~4–6 MB download and ~10–30 s setup. Plan, parity inventory and
milestones: [`../docs/NATIVE-AGENT-PLAN.md`](../docs/NATIVE-AGENT-PLAN.md).

**Status: M3 — input injection.** The exe connects to the ScreenLink
server (engine.io v4 / socket.io v5 over WebSocket), registers with an
enrollment token or device token, sends `hello`/`heartbeat` with real monitor
metadata, survives reconnects, handles `agent:attach`/consent/`stream:config`/
`session:ended`, streams change-detected GDI captures as JPEG frames
(server-driven fps/quality/maxWidth, monitor switching, failure backoff), and
injects consented mouse/keyboard/text input mapped through the captured
monitor's bounds. Parallel mode is the default: it leaves the physical mouse
cursor in place, shows a separate click-through pointer marker on the endpoint,
and uses synthetic touch for primary clicks with posted window messages as a
fallback. Shared-cursor mode remains available for applications that reject
parallel input. Conformance-tested against socket.io 4.8.4 and gated live
against the production server (frames verified in a real technician session;
input verified with a real textbox and exact cursor placement). See
`M3-HANDOFF.md`.

Windows still has one keyboard focus per desktop. Synthetic touch clicks can
activate the target window, and applications vary in their support for
window-targeted input; use Shared cursor when parallel input is not accepted.
Parallel mode preserves the user's physical mouse position, but it does not
provide an independent keyboard focus or guarantee that the foreground window
will remain unchanged.

## Build

```powershell
.\build.ps1                 # builds dist\screenlink-agent-{x64,arm64}.exe + manifest.json
.\build.ps1 -Targets x64    # one architecture only
```

Output in `dist\`:

| File | Purpose |
|---|---|
| `screenlink-agent-x64.exe` / `screenlink-agent-arm64.exe` | release binaries |
| `manifest.json` | version, sha256 and byte size per file — the format `install.ps1`'s native-first path verifies (plan §5) |

## Prerequisites (one-time)

1. **Rust** — install via https://rustup.rs (`rustup-init.exe`, default
   stable-msvc). `rust-toolchain.toml` pins the channel, components and both
   targets; rustup auto-installs anything missing on the first `cargo` run.
2. **MSVC linker + Windows SDK** — Rust's `*-pc-windows-msvc` targets need
   `link.exe` and the Windows SDK libraries from VS 2022 Build Tools with the
   "Desktop development with C++" workload, including the ARM64 build tools
   component so arm64 exes can be cross-linked from an x64 host:

   ```powershell
   winget install Rustlang.Rustup
   winget install Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended --add Microsoft.VisualStudio.Component.VC.Tools.ARM64"
   ```

   (The VS Build Tools install needs an elevated shell; ~2–3 GB disk.)
3. **LLVM (clang)** — required by `ring` (rustls's crypto) to cross-compile
   for Windows ARM64:

   ```powershell
   winget install LLVM.LLVM
   ```

   `build.ps1` finds it automatically at `C:\Program Files\LLVM\bin`.

## Tests

```powershell
cargo test
```

37 unit tests (codecs, config, URL building, backoff, capture/resize/JPEG,
session state, input/activity/system helpers) plus 3 conformance tests that
run against the real `socket.io` 4.8.4 library via `tests/mock-server.mjs`
(needs `node` on PATH; `socket.io` resolves from the repo-root `node_modules`).

Two `#[ignore]`d manual tests exercise real capture:

```powershell
cargo test --release --lib -- --ignored captures_a_real_frame --nocapture
```

## Live gate (M2)

```powershell
# from the repo root; needs the server + an admin login
node scripts/native-m2-test.js
```

It logs in, creates an ad-hoc session, launches `dist\screenlink-agent-x64.exe`
(or `target\release\screenlink-agent.exe`) with `--code --yes`, joins as a
technician, animates a window, and asserts monitor metadata, consent and a
stream of valid JPEG frames.

## Layout

```
src/lib.rs              modules: config, hostinfo, transport, capture, session, ...
src/main.rs             CLI entry + M2 lifecycle (attach, consent, stream, capture loop)
src/transport/mod.rs    supervisor: connect, reconnect/backoff, ping watchdog
src/transport/engine.rs engine.io v4 codec
src/transport/sio.rs    socket.io v5 codec (JSON + binary events)
src/config.rs           config.json (BOM-tolerant, atomic, merge-patch save)
src/hostinfo.rs         host facts for auth info / hello (windows-sys)
src/capture.rs          GDI capture, change detection, box downscale, JPEG 4:2:0
src/session.rs          session/stream state (consent, monitor, fps/quality, reset)
src/input.rs            parallel and shared Win32 input injection
src/touch.rs            synthetic touch pointer for parallel primary clicks
src/ghost.rs            endpoint-side remote pointer marker
src/activity.rs         idle detection + activity summary (M5)
src/system.rs           remote commands / info (M5)
src/monitoring.rs       Workforce monitor sampling (M5)
src/files.rs            file transfer store (M5)
tests/mock-server.mjs   socket.io mock server for conformance tests
tests/conformance.rs    transport conformance tests
```

Consent UI, banners/balloons and reveal land with M4.

## Notes

- The Node agent stays deployed as the automatic fallback during rollout
  (plan §7).
- No code signing yet — planned for M7.
- Config (`config.json` keys, BOM tolerance) and CLI args stay identical so
  existing installs carry over unchanged (plan §3).
