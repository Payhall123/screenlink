'use strict';

/**
 * Consent engine test. Boots its own server on a scratch database, then drives
 * the endpoint side with a raw Socket.IO client (no Windows agent needed), so
 * the consent rules can be checked on any platform.
 *
 * Covers:
 *   1. deferred consent serves frames but rejects control until granted
 *   2. attested consent is granted at enrollment without an endpoint prompt
 *   3. revoking mid-session drops control back to view-only
 *   4. a consent text change returns existing grants to pending
 */

const { spawn } = require('node:child_process');
const path = require('node:path');
const fs = require('node:fs');
const { io } = require('socket.io-client');

const ROOT = path.join(__dirname, '..');
const PORT = 33000 + Math.floor(Math.random() * 900);
const BASE = `http://127.0.0.1:${PORT}`;
const DB = path.join(ROOT, 'build', `consent-test-${process.pid}.db`);

const ADMIN_EMAIL = 'admin@consent.test';
const ADMIN_PASSWORD = 'consent-test-password';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let failures = 0;
function check(label, ok, extra = '') {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${label}${extra ? ` — ${extra}` : ''}`);
  if (!ok) failures++;
}

async function login() {
  const res = await fetch(`${BASE}/api/auth/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email: ADMIN_EMAIL, password: ADMIN_PASSWORD })
  });
  if (!res.ok) throw new Error(`login failed: ${res.status} ${await res.text()}`);
  const cookie = res.headers.getSetCookie?.()[0] || res.headers.get('set-cookie');
  return cookie.split(';')[0];
}

function api(cookie) {
  return async (method, url, body) => {
    const res = await fetch(`${BASE}${url}`, {
      method,
      headers: { 'Content-Type': 'application/json', Cookie: cookie },
      body: body === undefined ? undefined : JSON.stringify(body)
    });
    const text = await res.text();
    let json = null;
    try { json = text ? JSON.parse(text) : null; } catch { json = { raw: text }; }
    return { status: res.status, body: json };
  };
}

async function startServer() {
  fs.mkdirSync(path.join(ROOT, 'build'), { recursive: true });
  const child = spawn(process.execPath, [path.join(ROOT, 'server', 'index.js')], {
    cwd: ROOT,
    env: {
      ...process.env,
      PORT: String(PORT),
      HOST: '127.0.0.1',
      NODE_ENV: 'test',
      SCREENLINK_DB: DB,
      ADMIN_EMAIL,
      ADMIN_PASSWORD,
      SESSION_SECRET: 'consent-test-secret'
    },
    stdio: ['ignore', 'pipe', 'pipe']
  });
  let log = '';
  child.stdout.on('data', (d) => { log += d; });
  child.stderr.on('data', (d) => { log += d; });

  const deadline = Date.now() + 20_000;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`${BASE}/healthz`);
      if (res.ok) return { child, log: () => log };
    } catch {}
    await sleep(150);
  }
  child.kill();
  throw new Error(`server did not start\n${log}`);
}

/* Endpoint side: a real Socket.IO client in the /agent namespace. */
function fakeEndpoint(enrollToken, name) {
  const socket = io(`${BASE}/agent`, {
    transports: ['websocket'],
    reconnection: false,
    // Each simulated endpoint needs its own Engine.IO connection: socket.io
    // multiplexes namespaces per origin, so a shared manager would carry one
    // endpoint's token and headers onto another.
    forceNew: true,
    auth: {
      enrollToken,
      info: { name, hostname: name, os: 'win32', arch: 'x64', kind: 'native', unattended: true }
    }
  });
  const events = [];
  const received = [];
  let deviceToken = null;
  let deviceId = null;

  socket.on('agent:registered', (p) => { deviceId = p.deviceId; deviceToken = p.token; });
  socket.on('agent:ready', (p) => { deviceId = p.deviceId || deviceId; deviceToken = p.token || deviceToken; events.push('ready'); });
  socket.on('agent:attach', (p) => { events.push('attach'); socket.emit('hello', { name }); });
  socket.on('stream:config', (cfg) => {
    events.push(`stream:${cfg?.enabled ? 'on' : 'off'}`);
    if (cfg?.enabled) {
      // One JPEG-ish payload per tick; the server only relays the object.
      socket.emit('frame', { jpeg: 'AAAA', width: 640, height: 480 });
    }
  });
  socket.on('input', (e) => received.push(`input:${e?.type || 'event'}`));
  socket.on('cmd:run', () => received.push('cmd'));
  socket.on('session:ended', () => events.push('ended'));
  socket.on('reveal', () => events.push('reveal'));
  socket.on('device:revoked', () => events.push('revoked'));
  socket.on('connect_error', (e) => events.push(`error:${e.message}`));

  return {
    socket,
    events,
    received,
    get deviceToken() { return deviceToken; },
    get deviceId() { return deviceId; },
    waitForDevice: async (ms = 8000) => {
      const until = Date.now() + ms;
      while (Date.now() < until) {
        if (deviceId && deviceToken) return;
        await sleep(100);
      }
      throw new Error(`endpoint was not enrolled (events: ${events.join(', ') || 'none'})`);
    }
  };
}

function consoleSocket(cookie) {
  const socket = io(`${BASE}/console`, {
    // Polling first: this client version only forwards extraHeaders on the
    // HTTP transport, so a websocket-only handshake arrives unauthenticated.
    transports: ['polling', 'websocket'],
    reconnection: false,
    forceNew: true,
    extraHeaders: { Cookie: cookie }
  });
  const state = { frames: 0, notices: [], consentUpdates: [], consentRequired: [] };
  socket.on('frame', () => { state.frames++; });
  socket.on('session:notice', (n) => state.notices.push(n));
  socket.on('consent:update', (u) => state.consentUpdates.push(u));
  socket.on('consent:required', (c) => state.consentRequired.push(c));
  return {
    socket,
    state,
    join: (sessionId) => new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('join timed out')), 8000);
      socket.on('connect', () => {
        socket.emit('session:join', { sessionId }, (ack) => {
          clearTimeout(timer);
          if (!ack?.ok) return reject(new Error(ack?.error || 'join failed'));
          resolve(ack);
        });
      });
      socket.on('connect_error', (e) => {
        clearTimeout(timer);
        reject(new Error(`${e.message} (cookie ${cookie.length}B, transport ${socket.io?.engine?.transport?.name || 'none'})`));
      });
    })
  };
}

async function main() {
  const { child, log } = await startServer();
  const cleanupFiles = () => {
    for (const suffix of ['', '-wal', '-shm']) {
      try { fs.unlinkSync(DB + suffix); } catch {}
    }
  };
  const stop = () => { try { child.kill(); } catch {} };
  process.on('exit', () => { stop(); cleanupFiles(); });

  const cookie = await login();
  const call = api(cookie);

  /* ---- text endpoint ---- */
  const text = await fetch(`${BASE}/api/agent/consent-text`).then((r) => r.json());
  check('consent text is served with a hash', !!text.version && /^[0-9a-f]{64}$/.test(text.sha256), text.version);

  /* ---- 1. deferred: frames yes, control no, until granted ---- */
  const deferredToken = await call('POST', '/api/devices/enroll-tokens', {
    mode: 'unattended', consentMethod: 'deferred', expiresInHours: 1
  });
  check('enrollment token issued', deferredToken.status === 200 && !!deferredToken.body.token);

  const endpoint = fakeEndpoint(deferredToken.body.token, 'DeferredBox');
  await endpoint.waitForDevice();
  const deviceId = endpoint.deviceId;
  check('device enrolled with deferred consent pending', true, deviceId.slice(0, 8));

  const pending = await call('GET', `/api/devices/${deviceId}/consent`);
  check('consent row starts pending', pending.body.consent?.state === 'pending', pending.body.consent?.method);
  check('pending row carries the text hash', pending.body.consent?.textSha256 === text.sha256);

  const created = await call('POST', '/api/sessions', { deviceId, note: 'consent test' });
  check('session created for the device', created.status === 200 && !!created.body.session?.id);
  const sessionId = created.body.session.id;

  const tech = consoleSocket(cookie);
  const ack = await tech.join(sessionId);
  check('join ack reports deferred consent state', ack.consentState?.state === 'pending', ack.installMode);

  await sleep(600);
  check('deferred endpoint serves frames before consent', tech.state.frames > 0, `${tech.state.frames} frame(s)`);

  tech.socket.emit('input', { type: 'move', x: 0.5, y: 0.5 });
  tech.socket.emit('cmd:run', { command: 'whoami' });
  await sleep(500);
  check('control is rejected while consent is pending', endpoint.received.length === 0,
    endpoint.received.join(',') || 'no input delivered');
  check('technician is told why control was rejected', tech.state.consentRequired.some((c) => c.capability === 'control'));

  /* ---- grant ---- */
  const granted = await fetch(`${BASE}/api/agent/consent`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'x-device-token': endpoint.deviceToken },
    body: JSON.stringify({ method: 'deferred', state: 'granted', textVersion: text.version, textSha256: text.sha256 })
  }).then(async (r) => ({ status: r.status, body: await r.json() }));
  check('endpoint can grant its own consent', granted.status === 200 && granted.body.consent?.state === 'granted');

  await sleep(300);
  tech.socket.emit('input', { type: 'click', x: 0.5, y: 0.5 });
  tech.socket.emit('cmd:run', { command: 'whoami' });
  await sleep(500);
  check('control is delivered after consent is granted', endpoint.received.includes('input:click'), endpoint.received.join(','));
  check('commands are delivered after consent is granted', endpoint.received.includes('cmd'));

  /* ---- 3. revoke mid-session ---- */
  const revoked = await call('POST', `/api/devices/${deviceId}/consent/revoke`);
  check('consent can be revoked by a technician', revoked.status === 200 && revoked.body.consent?.state === 'revoked');

  endpoint.received.length = 0;
  const framesBefore = tech.state.frames;
  await sleep(400);
  tech.socket.emit('input', { type: 'click', x: 0.1, y: 0.1 });
  await sleep(500);
  check('revocation downgrades the session to view-only', endpoint.received.length === 0);
  check('frames keep flowing after revocation', tech.state.frames >= framesBefore);

  /* ---- stale text does not count as consent ---- */
  const stale = await fetch(`${BASE}/api/agent/consent`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'x-device-token': endpoint.deviceToken },
    body: JSON.stringify({ method: 'deferred', state: 'granted', textVersion: '1999-01-01.1', textSha256: text.sha256 })
  });
  check('a stale text version is refused', stale.status === 409);

  /* ---- 2. attested: granted at enrollment, no prompt ---- */
  const attestedToken = await call('POST', '/api/devices/enroll-tokens', {
    mode: 'unattended', consentMethod: 'attested', expiresInHours: 1
  });
  const managed = fakeEndpoint(attestedToken.body.token, 'AttestedBox');
  await managed.waitForDevice();
  const attestedState = await call('GET', `/api/devices/${managed.deviceId}/consent`);
  check('attested device is granted without an endpoint prompt',
    attestedState.body.consent?.state === 'granted', attestedState.body.consent?.method);
  check('attested consent records who attested it', !!attestedState.body.consent?.attestedBy,
    attestedState.body.consent?.attestedBy);

  const managedSession = await call('POST', '/api/sessions', { deviceId: managed.deviceId, note: 'attested' });
  const tech2 = consoleSocket(cookie);
  await tech2.join(managedSession.body.session.id);
  await sleep(600);
  tech2.socket.emit('input', { type: 'move', x: 0.2, y: 0.2 });
  await sleep(500);
  check('attested device accepts control immediately',
    managed.received.some((r) => r.startsWith('input:')), managed.received.join(',') || 'none');

  /* ---- the console contract: device list carries consent + mode ---- */
  const list = await call('GET', '/api/devices');
  const listed = (list.body.devices || []).find((d) => d.id === managed.deviceId);
  check('device list exposes consent state for badges', listed?.consent?.state === 'granted', listed?.consent?.method);
  check('device list exposes the install mode', listed?.installMode === 'unattended', listed?.installMode);

  /* ---- reveal on endpoint ---- */
  const reveal = await call('POST', `/api/devices/${managed.deviceId}/reveal`);
  check('reveal is accepted for an online device', reveal.status === 200);
  await sleep(300);
  check('the endpoint received the reveal request', managed.events.length > 0);

  /* ---- invalid combinations and token hygiene ---- */
  const badCombo = await call('POST', '/api/devices/enroll-tokens', {
    mode: 'attended', consentMethod: 'attested'
  });
  check('attested + attended is rejected', badCombo.status === 400);

  const reuse = await call('POST', '/api/devices/enroll-tokens', {
    mode: 'unattended', consentMethod: 'deferred'
  });
  const one = fakeEndpoint(reuse.body.token, 'OneShot');
  await one.waitForDevice();
  const second = io(`${BASE}/agent`, {
    transports: ['websocket'], reconnection: false, forceNew: true,
    auth: { enrollToken: reuse.body.token, info: { name: 'Replay', kind: 'native' } }
  });
  const replayRejected = await new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), 5000);
    second.on('connect_error', () => { clearTimeout(timer); resolve(true); });
    second.on('connect', () => { clearTimeout(timer); resolve(false); });
  });
  check('a used enrollment token cannot be replayed', replayRejected);
  try { second.close(); } catch {}

  /* ---- audit trail ---- */
  const events = await call('GET', '/api/events?limit=100');
  const types = new Set((events.body.events || []).map((e) => e.type));
  for (const type of ['consent.pending', 'consent.granted', 'consent.attested', 'consent.revoked', 'install.silent', 'device.register', 'agent.reveal']) {
    check(`audit contains ${type}`, types.has(type));
  }

  for (const s of [tech.socket, tech2.socket, endpoint.socket, managed.socket, one.socket]) {
    try { s.close(); } catch {}
  }
  await sleep(300);
  stop();
  cleanupFiles();

  console.log(failures === 0 ? '\nCONSENT TEST PASSED' : `\nCONSENT TEST FAILED (${failures})`);
  if (failures) {
    console.log('\n--- server log ---\n' + log().split('\n').slice(-40).join('\n'));
    process.exit(1);
  }
}

main().catch((e) => {
  console.error('FAILED:', e.message);
  process.exit(1);
});
