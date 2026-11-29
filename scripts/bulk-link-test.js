'use strict';

const { io } = require('socket.io-client');

const BASE = process.env.BASE || 'http://localhost:3100';
const ORG = process.env.TEST_ORG || 'Bulk QA';
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function login() {
  const res = await fetch(`${BASE}/api/auth/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email: process.env.ADMIN_EMAIL || 'admin@screenlink.local', password: process.env.ADMIN_PASSWORD || 'screenlink123' })
  });
  if (!res.ok) throw new Error(`login failed: ${res.status}`);
  const cookie = res.headers.getSetCookie?.()[0] || res.headers.get('set-cookie');
  return cookie.split(';')[0];
}

function api(cookie, pathname, opts = {}) {
  return fetch(`${BASE}${pathname}`, {
    ...opts,
    headers: {
      ...(opts.body ? { 'Content-Type': 'application/json' } : {}),
      Cookie: cookie,
      ...(opts.headers || {})
    }
  }).then(async (res) => {
    const data = await res.json().catch(() => ({}));
    if (!res.ok) {
      const error = new Error(data.error || `HTTP ${res.status}`);
      error.status = res.status;
      throw error;
    }
    return data;
  });
}

function agent(session, enroll, org, name, mac) {
  return new Promise((resolve, reject) => {
    const socket = io(`${BASE}/agent`, {
      transports: ['websocket'],
      forceNew: true,
      reconnection: false,
      auth: {
        code: session.code,
        enrollToken: enroll,
        info: {
          name,
          hostname: name,
          os: 'Windows 11',
          arch: 'x64',
          mac,
          kind: 'native',
          unattended: true,
          background: true,
          org: { name: org, by: 'it-admin', at: new Date().toISOString() }
        }
      }
    });
    let ready = null;
    const timer = setTimeout(() => reject(new Error(`${name} attach timeout`)), 20000);
    socket.on('agent:ready', (payload) => { ready = payload; });
    socket.on('agent:attach', (payload) => {
      clearTimeout(timer);
      resolve({ socket, deviceId: ready?.deviceId });
    });
    socket.on('connect_error', (e) => { clearTimeout(timer); reject(e); });
  });
}

async function main() {
  const cookie = await login();
  const { session } = await api(cookie, '/api/sessions', {
    method: 'POST',
    body: JSON.stringify({ note: 'bulk link test' })
  });
  const cleanup = async () => {
    try { await api(cookie, `/api/sessions/${session.id}/end`, { method: 'POST' }); } catch {}
  };
  process.on('exit', cleanup);

  const link = await api(cookie, `/api/sessions/${session.id}/bulk-link`, {
    method: 'POST',
    body: JSON.stringify({ org: ORG, maxDevices: 3, expiresInHours: 1 })
  });
  if (!link.hta || !link.exe || !link.command) throw new Error('bulk link response is incomplete');
  const params = new URL(link.hta).searchParams;
  const enroll = params.get('enroll');
  const code = params.get('code');
  if (!enroll || code !== session.code) throw new Error('bulk HTA link is missing its token/code binding');

  const hta = await fetch(link.hta);
  if (hta.status !== 200) throw new Error(`bulk HTA download failed: ${hta.status}`);
  const htaText = await hta.text();
  if (!htaText.includes('/api/agent/install.ps1?') || !htaText.includes(`enroll=${enroll}`)) {
    throw new Error('bulk HTA does not wrap the tokenized silent installer');
  }

  const exe = await fetch(link.exe);
  if (exe.status !== 200) throw new Error(`bulk EXE download failed: ${exe.status}`);
  const exeBytes = Buffer.from(await exe.arrayBuffer());
  if (exeBytes.length < 1000 || !exeBytes.includes(Buffer.from(`enroll=${enroll}`))) {
    throw new Error('bulk EXE is missing its embedded install URL/token');
  }

  const script = await fetch(`${BASE}/api/agent/install.ps1?silent=1&org=${encodeURIComponent(ORG)}&enroll=${encodeURIComponent(enroll)}&code=${encodeURIComponent(code)}`).then((r) => r.text());
  for (const needle of ['enrollToken', 'orgConsent', `code = '${code}'`, 'Register-ScheduledTask', 'BUILTIN\\Users']) {
    if (!script.includes(needle)) throw new Error(`silent installer missing ${needle}`);
  }
  console.log('[test] bulk HTA/EXE/script links OK');

  const first = await agent(session, enroll, ORG, 'BulkBox-1', '02:00:00:00:00:01');
  const second = await agent(session, enroll, ORG, 'BulkBox-2', '02:00:00:00:00:02');
  console.log('[test] two agents attached to the same session');

  const consoleSocket = io(`${BASE}/console`, {
    transports: ['websocket'],
    forceNew: true,
    extraHeaders: { Cookie: cookie },
    reconnection: false
  });
  const ack = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('console join timeout')), 15000);
    consoleSocket.on('connect', () => consoleSocket.emit('session:join', { sessionId: session.id }, (a) => {
      clearTimeout(timer);
      resolve(a);
    }));
    consoleSocket.on('connect_error', (e) => { clearTimeout(timer); reject(e); });
  });
  if (!ack?.ok) throw new Error(`console join failed: ${ack?.error || 'no ack'}`);
  if ((ack.devices || []).length !== 2) throw new Error(`expected 2 session devices, got ${(ack.devices || []).length}`);
  if (!ack.workforce) throw new Error('bulk session was not marked workforce');
  console.log('[test] console sees both devices on the workforce session');

  await sleep(500);
  const { employees } = await api(cookie, '/api/workforce');
  const ids = new Set([first.deviceId, second.deviceId].filter(Boolean));
  const auto = employees.filter((e) => ids.has(e.deviceId) && e.consentMethod === 'admin-attested' && e.monitored);
  if (auto.length !== 2) throw new Error(`expected 2 auto-enrolled employees, got ${auto.length}`);
  console.log(`[test] workforce auto-enrolled ${auto.length} managed devices`);

  first.socket.close();
  second.socket.close();
  consoleSocket.close();
  await cleanup();
  for (const e of auto) {
    try { await api(cookie, `/api/workforce/employees/${e.id}`, { method: 'DELETE' }); } catch {}
    try { await api(cookie, `/api/devices/${e.deviceId}`, { method: 'DELETE' }); } catch {}
  }
  console.log('\nBULK LINK TEST PASSED');
}

main().catch((e) => { console.error('FAILED:', e.message); process.exit(1); });
