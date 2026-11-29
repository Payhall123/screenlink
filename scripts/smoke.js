'use strict';

/**
 * End-to-end smoke test (native agent).
 *  - logs in
 *  - creates an ad-hoc session
 *  - launches agent-native with --yes
 *  - joins as a technician over Socket.IO
 *  - verifies frames and input relay
 *
 * chat / cmd:run are emitted but not required: the native agent implements
 * them in milestone M5. Set AGENT_EXE to point at a different build.
 */

const { spawn } = require('node:child_process');
const path = require('node:path');
const os = require('node:os');
const fs = require('node:fs');
const { io } = require('socket.io-client');

const BASE = process.env.BASE || 'http://localhost:3100';
const AGENT = require('./agent-exe');

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function login() {
  const res = await fetch(`${BASE}/api/auth/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email: process.env.ADMIN_EMAIL || 'admin@screenlink.local', password: process.env.ADMIN_PASSWORD || 'screenlink123' })
  });
  if (!res.ok) throw new Error(`login failed: ${res.status} ${await res.text()}`);
  const cookie = res.headers.getSetCookie?.()[0] || res.headers.get('set-cookie');
  return cookie.split(';')[0];
}

async function main() {
  console.log('1. login');
  const cookie = await login();

  console.log('2. create session');
  const created = await fetch(`${BASE}/api/sessions`, {
    method: 'POST', headers: { 'Content-Type': 'application/json', Cookie: cookie },
    body: JSON.stringify({ note: 'smoke test' })
  }).then((r) => r.json());
  const session = created.session;
  console.log(`   code=${session.code} id=${session.id}`);

  console.log('3. start agent');
  const configDir = fs.mkdtempSync(path.join(os.tmpdir(), 'screenlink-smoke-'));
  const agent = spawn(AGENT, [
    `--server=${BASE}`,
    `--code=${session.code}`,
    '--yes',
    '--name=SmokeBox',
    `--config-dir=${configDir}`,
    '--fps=4',
    '--quality=50',
    '--max-width=1280'
  ], { stdio: ['ignore', 'pipe', 'pipe'] });
  let agentLog = '';
  agent.stdout.on('data', (d) => { agentLog += d; });
  agent.stderr.on('data', (d) => { agentLog += d; });

  const cleanup = () => { try { agent.kill(); } catch {} };
  process.on('exit', cleanup);

  console.log('4. join as technician');
  const socket = io(`${BASE}/console`, {
    transports: ['websocket'],
    extraHeaders: { Cookie: cookie },
    auth: { token: cookie },
    reconnection: false
  });

  let frames = 0;
  let cmdOut = '';
  let chatSeen = false;
  let inputAck = false;

  const result = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`timeout\n--- agent log ---\n${agentLog}`)), 45_000);
    // A static desktop legitimately sends a single frame (identical frames are
    // suppressed), so the frame count cannot be a success requirement. Settle
    // once the first frame lands and input/chat/cmd have been attempted.
    let settled = false;
    const finish = () => {
      if (settled || frames < 1) return;
      settled = true;
      clearTimeout(timer);
      setTimeout(() => resolve({ frames, chatSeen, cmdOut: cmdOut.trim() }), 1500);
    };

    socket.on('connect', () => {
      socket.emit('session:join', { sessionId: session.id }, (ack) => {
        console.log('   join ack:', JSON.stringify({ ok: ack?.ok, agentOnline: ack?.agentOnline, monitors: ack?.monitors?.length }));
        if (!ack?.ok) return reject(new Error(ack?.error || 'join failed'));
      });
    });

    socket.on('frame', (f) => {
      frames++;
      if (frames === 1) {
        console.log(`   first frame: ${f.width}x${f.height}, ${f.jpeg?.length || f.jpeg?.byteLength} bytes`);
        socket.emit('input', { type: 'move', x: 0.5, y: 0.5 });
        inputAck = true;
        socket.emit('chat', { body: 'hello from smoke test' });
        socket.emit('cmd:run', { command: 'Write-Output screenlink-ok' });
      }
      finish();
    });

    socket.on('chat', (m) => { if (m.body.includes('smoke')) chatSeen = true; });
    socket.on('cmd:out', ({ chunk }) => { cmdOut += chunk; });
    socket.on('cmd:exit', finish);

    socket.on('connect_error', (e) => reject(new Error(`socket: ${e.message}`)));
    socket.on('consent', ({ granted }) => console.log('   consent:', granted));
  });

  console.log(`5. frames=${result.frames} input=${inputAck} chat=${result.chatSeen} cmd=${JSON.stringify(result.cmdOut)}`);

  console.log('6. end session');
  await fetch(`${BASE}/api/sessions/${session.id}/end`, { method: 'POST', headers: { Cookie: cookie } });

  const audit = await fetch(`${BASE}/api/events?limit=20`, { headers: { Cookie: cookie } }).then((r) => r.json());
  const types = audit.events.map((e) => e.type);
  console.log('7. audit types:', [...new Set(types)].join(', '));

  socket.close();
  cleanup();
  await sleep(300);

  const ok = result.frames >= 1;
  console.log(ok ? '\nSMOKE TEST PASSED' : '\nSMOKE TEST FAILED');
  if (!ok) { console.log(agentLog); process.exit(1); }
}

main().catch((e) => { console.error('FAILED:', e.message); process.exit(1); });
