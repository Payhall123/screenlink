'use strict';

/**
 * M2 live gate for the native agent: capture + streaming.
 *
 *  - logs in, creates an ad-hoc session
 *  - launches agent-native with --code/--yes
 *  - joins as a technician over Socket.IO
 *  - verifies hello.monitors, consent and a stream of real JPEG frames
 *
 * Usage:
 *   node scripts/native-m2-test.js
 *   BASE=http://localhost:3100 node scripts/native-m2-test.js
 *   AGENT_EXE=.../screenlink-agent.exe node scripts/native-m2-test.js
 */

const { spawn } = require('node:child_process');
const path = require('node:path');
const os = require('node:os');
const fs = require('node:fs');
const { io } = require('socket.io-client');

const BASE = process.env.BASE || 'https://screenlink.diveru.ink';
const AGENT = process.env.AGENT_EXE || path.join(__dirname, '..', 'agent-native', 'target', 'release', 'screenlink-agent.exe');
const CONFIG_DIR = path.join(os.tmpdir(), `screenlink-native-m2-${Date.now()}`);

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
 * Animate a small topmost window so the capture loop has something to see.
 * Without this a static desktop legitimately produces a single frame (identical
 * frames are suppressed by change detection).
 */
function startAnimator() {
  const ps = `
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$f = New-Object System.Windows.Forms.Form
$f.FormBorderStyle = 'None'
$f.StartPosition = 'Manual'
$f.Location = New-Object System.Drawing.Point(120, 120)
$f.Size = New-Object System.Drawing.Size(480, 320)
$f.TopMost = $true
$t = New-Object System.Windows.Forms.Timer
$t.Interval = 100
$i = 0
$t.Add_Tick({
  $script:i++
  $f.BackColor = [System.Drawing.Color]::FromArgb(($script:i * 37) % 256, ($script:i * 73) % 256, ($script:i * 113) % 256)
})
$t.Start()
$f.Show()
[System.Windows.Forms.Application]::Run($f)
`;
  const child = spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', ps], {
    stdio: 'ignore',
    windowsHide: true
  });
  return child;
}

async function main() {
  console.log('1. login', BASE);
  const cookie = await login();

  console.log('2. create session');
  const created = await fetchRetry(`${BASE}/api/sessions`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Cookie: cookie },
    body: JSON.stringify({ note: 'native M2 gate' })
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
    '--name=NativeM2',
    `--config-dir=${CONFIG_DIR}`,
    '--fps=8',
    '--quality=70',
    '--max-width=1600'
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

  const cleanup = () => {
    try { agent.kill(); } catch { /* already gone */ }
    try { animator && animator.kill(); } catch { /* already gone */ }
  };
  process.on('exit', cleanup);

  console.log('4. join as technician');
  const socket = io(`${BASE}/console`, {
    transports: ['websocket'],
    extraHeaders: { Cookie: cookie },
    reconnection: false
  });

  let animator = null;
  const frames = [];
  let monitors = [];
  let joinAck = null;
  const consents = [];

  const result = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`timeout\n--- agent log ---\n${agentLog}`)), 45_000);

    // The first join can land before the agent's `hello` has been processed,
    // in which case the ack carries no monitor list. Re-join once the agent is
    // online (and again on every later online transition) to read the stored
    // hello data, then let the animator provide something to capture.
    const doJoin = (why) => {
      socket.emit('session:join', { sessionId: session.id }, (ack) => {
        if (!ack?.ok) return reject(new Error(ack?.error || 'join failed'));
        joinAck = ack;
        if (ack.monitors) monitors = ack.monitors;
        console.log(`   join(${why}): agentOnline=${ack.agentOnline} monitors=${JSON.stringify(ack.monitors)}`);
        if (ack.monitors?.length && !animator) {
          setTimeout(() => { animator = startAnimator(); }, 800);
        }
      });
    };

    socket.on('connect', () => doJoin('initial'));
    // `agent:online` is also re-emitted on every console join, so only use the
    // first one to re-join (the ack then carries the stored hello data).
    let rejoined = false;
    socket.on('agent:online', () => {
      if (rejoined) return;
      rejoined = true;
      setTimeout(() => doJoin('agent:online'), 700);
    });

    socket.on('consent', (c) => {
      consents.push(c);
      console.log(`   consent: granted=${c?.granted} workforce=${c?.workforce}`);
    });

    socket.on('frame', (f) => {
      const jpeg = f?.jpeg ? Buffer.from(f.jpeg) : Buffer.alloc(0);
      const valid = jpeg.length > 2 && jpeg[0] === 0xff && jpeg[1] === 0xd8;
      frames.push({
        at: Date.now(),
        width: f.width,
        height: f.height,
        bytes: jpeg.length,
        valid,
        monitor: f.monitor,
        monitorName: f.monitorName,
        bounds: f.bounds
      });
      if (frames.length === 1) {
        console.log(`   first frame: ${f.width}x${f.height} ${jpeg.length}B monitor=${f.monitor} (${f.monitorName}) bounds=${JSON.stringify(f.bounds)} jpeg=${valid ? 'ok' : 'BAD'}`);
      }
      if (frames.length === 2) {
        console.log(`   second frame: ${f.width}x${f.height} ${jpeg.length}B (${Date.now() - frames[0].at}ms after first)`);
      }
      if (frames.length > 1) {
        const gap = frames[frames.length - 1].at - frames[frames.length - 2].at;
        console.log(`   frame #${frames.length}: ${jpeg.length}B +${gap}ms`);
      }
      if (frames.length >= 12) finish();
    });

    const finish = () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve({ joinAck, monitors, frames, consents });
    };
    let settled = false;

    socket.on('connect_error', (e) => reject(new Error(`socket: ${e.message}`)));
    // End after 8s of collecting once the first frame arrived (a static
    // desktop may only send one; the animator normally produces many).
    socket.on('frame', () => {
      if (frames.length === 1) {
        setTimeout(finish, 8000);
      }
    });
  });

  console.log('5. end session');
  try {
    await fetchRetry(`${BASE}/api/sessions/${session.id}/end`, {
      method: 'POST', headers: { Cookie: cookie }
    });
  } catch (e) {
    // Cleanup only: the evidence is already collected. The session is ended
    // by the server when the agent disconnects, or by the operator later.
    console.log(`   warning: end-session request failed (${e.message})`);
  }
  socket.close();
  await sleep(500);
  cleanup();

  const first = frames[0];
  const span = frames.length > 1 ? frames[frames.length - 1].at - first.at : 0;
  const fps = span > 0 ? ((frames.length - 1) / span) * 1000 : 0;
  const distinctSizes = new Set(frames.map((f) => f.bytes)).size;

  console.log('\n--- evidence ---');
  console.log(`monitors from hello: ${monitors.length}`);
  for (const m of monitors) console.log(`  ${m.id} ${m.name} ${m.width}x${m.height} primary=${m.primary} virtual=${!!m.virtual}`);
  console.log(`consent events: ${consents.length} (${consents.map((c) => c.granted).join(',') || 'none'})`);
  console.log(`frames: ${frames.length} over ${span}ms ~${fps.toFixed(1)} fps`);
  console.log(`frame sizes: ${first?.width}x${first?.height}, jpeg ${first?.bytes}B, distinct payload sizes ${distinctSizes}`);
  console.log(`all jpegs valid: ${frames.every((f) => f.valid)}`);
  console.log(`agent saw consent: ${/Consent auto-granted|Consent granted|view-only/i.test(agentLog)}`);

  const ok = frames.length >= 3
    && frames.every((f) => f.valid)
    && first.width > 0 && first.width <= 1600
    && monitors.length >= 1
    && consents.some((c) => c.granted === true)
    && distinctSizes > 1;

  console.log(ok ? '\nM2 LIVE GATE PASSED' : '\nM2 LIVE GATE FAILED');
  if (!ok) {
    console.log('\n--- agent log ---');
    console.log(agentLog);
    process.exitCode = 1;
  }
}

main().catch((e) => { console.error('FAILED:', e.message); process.exit(1); });
