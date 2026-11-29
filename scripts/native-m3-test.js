'use strict';

/**
 * M3 live gate for the native agent: input injection.
 *
 *  - logs in, creates an ad-hoc session
 *  - launches agent-native with --code/--yes
 *  - joins as a technician over Socket.IO
 *  - opens a topmost WinForms textbox on the endpoint
 *  - sends move/click/text/key events and verifies the effects:
 *      * cursor lands at the normalized position inside the captured monitor
 *      * the textbox receives the typed text and an Enter key
 *
 * Usage:
 *   node scripts/native-m3-test.js
 *   BASE=http://localhost:3100 node scripts/native-m3-test.js
 *   AGENT_EXE=.../screenlink-agent.exe node scripts/native-m3-test.js
 */

const { spawn, execFileSync } = require('node:child_process');
const path = require('node:path');
const os = require('node:os');
const fs = require('node:fs');
const { io } = require('socket.io-client');

const BASE = process.env.BASE || 'https://screenlink.diveru.ink';
const AGENT = process.env.AGENT_EXE || path.join(__dirname, '..', 'agent-native', 'target', 'release', 'screenlink-agent.exe');
const CONFIG_DIR = path.join(os.tmpdir(), `screenlink-native-m3-${Date.now()}`);
const TYPED_FILE = path.join(os.tmpdir(), `screenlink-m3-typed-${Date.now()}.txt`);

const TYPED_LINE_1 = 'ScreenLink M3 gate';
const TYPED_LINE_2 = 'second line';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** fetch with one retry for transient network failures (Cloudflare/WAN). */
async function fetchRetry(url, options, attempts = 2) {
  let last;
  for (let i = 0; i < attempts; i++) {
    try {
      return await fetch(url, options);
    } catch (e) {
      last = e;
      if (i + 1 < attempts) await sleep(500);
    }
  }
  throw last;
}

async function login() {
  const res = await fetchRetry(`${BASE}/api/auth/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      email: process.env.ADMIN_EMAIL || 'admin@screenlink.local',
      password: process.env.ADMIN_PASSWORD || 'screenlink123'
    })
  });
  if (!res.ok) throw new Error(`login failed: ${res.status} ${await res.text()}`);
  const cookie = res.headers.getSetCookie?.()[0] || res.headers.get('set-cookie');
  return cookie.split(';')[0];
}

/**
 * A topmost window with a focused multiline TextBox. It writes its contents to
 * TYPED_FILE on every change so the test can observe what the agent typed
 * without any test-only hooks in the agent or server.
 */
function startTypingWindow() {
  const file = TYPED_FILE.replace(/'/g, "''");
  const ps = `
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition 'using System.Runtime.InteropServices; public class SlDpi { [DllImport("user32.dll")] public static extern bool SetProcessDPIAware(); }'
[SlDpi]::SetProcessDPIAware() | Out-Null
$file = '${file}'
$f = New-Object System.Windows.Forms.Form
$f.FormBorderStyle = 'None'
$f.StartPosition = 'Manual'
$f.Location = New-Object System.Drawing.Point(120, 120)
$f.Size = New-Object System.Drawing.Size(480, 320)
$f.TopMost = $true
$tb = New-Object System.Windows.Forms.TextBox
$tb.Multiline = $true
$tb.Dock = 'Fill'
$tb.Font = New-Object System.Drawing.Font('Consolas', 14)
$f.Controls.Add($tb)
$save = { try { [System.IO.File]::WriteAllText($file, $tb.Text) } catch {} }
$tb.Add_TextChanged($save)
$t = New-Object System.Windows.Forms.Timer
$t.Interval = 100
$t.Add_Tick($save)
$t.Start()
$f.Add_Shown({ $f.Activate(); $tb.Focus() })
[System.Windows.Forms.Application]::Run($f)
`;
  return spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', ps], {
    stdio: 'ignore',
    windowsHide: true
  });
}

function cursorPosition() {
  const out = execFileSync(
    'powershell.exe',
    [
      '-NoProfile',
      '-NonInteractive',
      '-Command',
      "Add-Type -AssemblyName System.Windows.Forms; Add-Type -TypeDefinition 'using System.Runtime.InteropServices; public class SlDpi2 { [DllImport(\"user32.dll\")] public static extern bool SetProcessDPIAware(); }'; [SlDpi2]::SetProcessDPIAware() | Out-Null; $p=[System.Windows.Forms.Cursor]::Position; \"$($p.X),$($p.Y)\""
    ],
    { encoding: 'utf8' }
  ).trim();
  const [x, y] = out.split(',').map(Number);
  return { x, y };
}

function readTyped() {
  try {
    return fs.readFileSync(TYPED_FILE, 'utf8');
  } catch {
    return '';
  }
}

async function main() {
  console.log('1. login', BASE);
  const cookie = await login();

  console.log('2. create session');
  const created = await fetchRetry(`${BASE}/api/sessions`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Cookie: cookie },
    body: JSON.stringify({ note: 'native M3 gate' })
  }).then((r) => r.json());
  const session = created.session;
  if (!session) throw new Error(`session create failed: ${JSON.stringify(created)}`);
  console.log(`   code=${session.code} id=${session.id}`);

  console.log('3. start native agent');
  console.log(`   ${AGENT}`);
  const agent = spawn(AGENT, [
    `--server=${BASE}`,
    `--code=${session.code}`,
    '--yes',
    '--name=NativeM3',
    `--config-dir=${CONFIG_DIR}`,
    '--fps=2',
    '--quality=50',
    '--max-width=1280'
  ], { stdio: ['ignore', 'pipe', 'pipe'] });

  let agentLog = '';
  const record = (d) => {
    const text = d.toString();
    agentLog += text;
    for (const line of text.split(/\r?\n/)) {
      if (line.trim()) console.log(`   [agent] ${line}`);
    }
  };
  agent.stdout.on('data', record);
  agent.stderr.on('data', record);

  let typingWindow = null;
  const cleanup = () => {
    try { agent.kill(); } catch { /* already gone */ }
    try { typingWindow && typingWindow.kill(); } catch { /* already gone */ }
    try { fs.rmSync(CONFIG_DIR, { recursive: true, force: true }); } catch { /* best effort */ }
    try { fs.rmSync(TYPED_FILE, { force: true }); } catch { /* best effort */ }
  };
  process.on('exit', cleanup);

  console.log('4. join as technician');
  const socket = io(`${BASE}/console`, {
    transports: ['websocket'],
    extraHeaders: { Cookie: cookie },
    reconnection: false
  });

  let monitors = [];
  let consented = false;
  let joined = false;

  await new Promise((resolve, reject) => {
    let settled = false;
    const timer = setTimeout(
      () => reject(new Error(`timeout waiting for attach\n--- agent log ---\n${agentLog}`)),
      30_000
    );
    // The join ack only carries `hello.monitors` once the agent's hello has
    // been processed, and that can race the first join — re-join until it
    // does (the M2 gate hit the same thing).
    const poll = setInterval(() => {
      if (!settled) doJoin();
    }, 800);
    const finish = () => {
      if (settled || !consented || !joined || !monitors.length) return;
      settled = true;
      clearTimeout(timer);
      clearInterval(poll);
      resolve();
    };

    const doJoin = () => {
      socket.emit('session:join', { sessionId: session.id }, (ack) => {
        if (!ack?.ok) return reject(new Error(ack?.error || 'join failed'));
        joined = true;
        if (ack.monitors) monitors = ack.monitors;
        if (ack.agentOnline || ack.monitors) {
          console.log(`   join: agentOnline=${ack.agentOnline} monitors=${JSON.stringify(ack.monitors)}`);
        }
        finish();
      });
    };

    socket.on('connect', doJoin);
    // No `agent:online` listener: the server re-emits it on every join, which
    // would make a join-on-online handler loop. The poll above is enough.
    socket.on('consent', (c) => {
      if (c?.granted) consented = true;
      console.log(`   consent: granted=${c?.granted} workforce=${c?.workforce}`);
      finish();
    });
    socket.on('connect_error', (e) => reject(new Error(`socket: ${e.message}`)));
  });

  const monitor = monitors.find((m) => m.primary) || monitors[0];
  if (!monitor) throw new Error('no monitor advertised in hello');

  console.log('5. open typing window');
  typingWindow = startTypingWindow();
  await sleep(1500);

  // --- move: normalized (0.5, 0.5) maps through the captured monitor ---
  const before = cursorPosition();
  socket.emit('input', { type: 'move', x: 0.5, y: 0.5 });
  await sleep(400);
  const after = cursorPosition();
  const expected = {
    x: Math.round(monitor.x + 0.5 * monitor.width),
    y: Math.round(monitor.y + 0.5 * monitor.height)
  };
  const distance = Math.hypot(after.x - expected.x, after.y - expected.y);
  console.log(`   cursor before=${before.x},${before.y} after=${after.x},${after.y} expected=${expected.x},${expected.y} (${distance.toFixed(1)}px)`);

  // --- click inside the textbox, then type text + Enter + text ---
  const boxCenter = { x: 360, y: 280 }; // window at (120,120), 480x320
  const nx = (boxCenter.x - monitor.x) / monitor.width;
  const ny = (boxCenter.y - monitor.y) / monitor.height;
  console.log(`   click textbox at ${boxCenter.x},${boxCenter.y} (normalized ${nx.toFixed(3)},${ny.toFixed(3)})`);
  socket.emit('input', { type: 'click', x: nx, y: ny, button: 0 });
  await sleep(250);

  console.log(`   type "${TYPED_LINE_1}"`);
  socket.emit('input', { type: 'text', text: TYPED_LINE_1 });
  await sleep(250);
  console.log('   press Enter');
  socket.emit('input', { type: 'key', action: 'down', key: 'Enter' });
  socket.emit('input', { type: 'key', action: 'up', key: 'Enter' });
  await sleep(250);
  console.log(`   type "${TYPED_LINE_2}"`);
  socket.emit('input', { type: 'text', text: TYPED_LINE_2 });
  await sleep(600);

  const typed = readTyped();

  console.log('6. end session');
  try {
    await fetchRetry(`${BASE}/api/sessions/${session.id}/end`, {
      method: 'POST', headers: { Cookie: cookie }
    });
  } catch (e) {
    console.log(`   warning: end-session request failed (${e.message})`);
  }
  socket.close();
  await sleep(300);
  cleanup();

  console.log('\n--- evidence ---');
  console.log(`monitor: ${monitor.id} ${monitor.name} ${monitor.width}x${monitor.height} @${monitor.x},${monitor.y}`);
  console.log(`cursor: before ${before.x},${before.y} -> after ${after.x},${after.y}; expected ${expected.x},${expected.y}; error ${distance.toFixed(1)}px`);
  console.log(`typed (${typed.length} chars): ${JSON.stringify(typed)}`);
  console.log(`agent saw consent: ${/Consent auto-granted|Consent granted/i.test(agentLog)}`);

  const lines = typed.split(/\r?\n/);
  const ok = distance <= 3
    && typed.includes(TYPED_LINE_1)
    && typed.includes(TYPED_LINE_2)
    && lines.length >= 2
    && /Consent auto-granted|Consent granted/i.test(agentLog);

  console.log(ok ? '\nM3 LIVE GATE PASSED' : '\nM3 LIVE GATE FAILED');
  if (!ok) {
    console.log('\n--- agent log ---');
    console.log(agentLog);
    process.exitCode = 1;
  }
}

main().catch((e) => { console.error('FAILED:', e.message); process.exit(1); });
