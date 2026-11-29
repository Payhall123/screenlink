'use strict';

const { spawn } = require('node:child_process');
const path = require('node:path');
const fs = require('node:fs');
const os = require('node:os');
const AGENT = require('./agent-exe');

const BASE = 'http://localhost:3100';
const NAME = `WF-E2E-${Date.now().toString().slice(-5)}`;
const CONFIG_ROOT = fs.mkdtempSync(path.join(os.tmpdir(), 'screenlink-e2e-'));
let cookie = '';
let agent = null;
let employeeId = null;
let deviceId = null;
let supportSessionId = null;

async function api(pathname, opts = {}) {
  const res = await fetch(`${BASE}${pathname}`, {
    ...opts,
    headers: {
      ...(opts.body ? { 'Content-Type': 'application/json' } : {}),
      ...(cookie ? { Cookie: cookie } : {}),
      ...(opts.headers || {})
    }
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) {
    const error = new Error(data.error || `HTTP ${res.status}`);
    error.status = res.status;
    throw error;
  }
  return data;
}

async function expectStatus(pathname, opts, status, label) {
  try {
    await api(pathname, opts);
  } catch (e) {
    if (e.status === status) {
      console.log(`[test] ${label}: HTTP ${status} as expected`);
      return;
    }
    throw new Error(`${label}: expected HTTP ${status}, got ${e.status || 'error'} (${e.message})`);
  }
  throw new Error(`${label}: expected HTTP ${status}, request succeeded`);
}

async function login() {
  const res = await fetch(`${BASE}/api/auth/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email: 'admin@screenlink.local', password: 'screenlink123' })
  });
  if (!res.ok) throw new Error(`login ${res.status}`);
  cookie = (res.headers.get('set-cookie') || '').split(';')[0];
}

async function waitFor(fn, timeoutMs, label) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    const value = await fn();
    if (value) return value;
    await new Promise((r) => setTimeout(r, 500));
  }
  throw new Error(`timeout waiting for ${label}`);
}

function waitForLog(text, timeoutMs, label) {
  return waitFor(async () => log.includes(text), timeoutMs, label || text);
}

let log = '';

async function employee() {
  const { employees } = await api('/api/workforce');
  return employees.find((x) => x.id === employeeId) || null;
}

async function sessionRow(id) {
  const { sessions } = await api('/api/sessions?limit=50');
  return sessions.find((s) => s.id === id) || null;
}

async function cleanup() {
  try { if (supportSessionId) await api(`/api/sessions/${supportSessionId}/end`, { method: 'POST' }); } catch {}
  try { if (employeeId) await api(`/api/workforce/employees/${employeeId}/stop`, { method: 'POST' }); } catch {}
  try { if (employeeId) await api(`/api/workforce/employees/${employeeId}`, { method: 'DELETE' }); } catch {}
  if (agent) { try { agent.kill(); } catch {} }
  try { if (deviceId) await api(`/api/devices/${deviceId}`, { method: 'DELETE' }); } catch {}
  try { fs.rmSync(CONFIG_ROOT, { recursive: true, force: true }); } catch {}
}

(async () => {
  await login();
  const { token: enrollToken } = await api('/api/devices/enroll-tokens', {
    method: 'POST',
    body: JSON.stringify({ mode: 'attended', consentMethod: 'interactive', maxUses: 1, expiresInHours: 1 })
  });
  agent = spawn(AGENT, [`--server=${BASE}`, `--name=${NAME}`, `--enroll-token=${enrollToken}`], {
    env: { ...process.env, APPDATA: CONFIG_ROOT, SCREENLINK_TEST_NO_SYS: '1' },
    stdio: ['pipe', 'pipe', 'pipe']
  });
  agent.stdout.on('data', (d) => { log += d; process.stdout.write(d); });
  agent.stderr.on('data', (d) => { log += d; process.stdout.write(d); });

  const device = await waitFor(async () => {
    const { devices } = await api('/api/devices');
    return devices.find((d) => d.status === 'online' && d.kind === 'native');
  }, 20000, 'agent registration');
  deviceId = device.id;
  console.log('\n[test] device', device.id);

  const { employee: enrolled } = await api('/api/workforce/employees', {
    method: 'POST',
    body: JSON.stringify({ deviceId: device.id, name: 'E2E Employee', department: 'QA' })
  });
  employeeId = enrolled.id;
  console.log('[test] employee', employeeId);

  await api(`/api/workforce/employees/${employeeId}/start`, { method: 'POST' });
  console.log('[test] start requested, waiting for consent prompt');

  await waitForLog('Allow employee monitoring and remote support?', 20000, 'monitor consent prompt');
  agent.stdin.write('y\n');
  console.log('[test] consent sent');

  const consented = await waitFor(async () => {
    const e = await employee();
    return e?.consentAt ? e : null;
  }, 20000, 'server consent');
  console.log('[test] consent recorded', consented.consentAt);

  if (!consented.features?.remote || !consented.features?.files ||
      !consented.features?.commandLine || !consented.features?.clipboard) {
    throw new Error('expected every feature allowed after consent');
  }
  if (!consented.supportReady) throw new Error('expected supportReady after consent');
  console.log('[test] features open, support ready');

  const sample = await waitFor(async () => {
    const { samples } = await api(`/api/workforce/samples?employeeId=${employeeId}&limit=5`);
    return samples[0] || null;
  }, 30000, 'monitor sample');
  console.log('[test] sample', JSON.stringify({ id: sample.id, active: sample.active, app: sample.foregroundApp, screenshot: sample.screenshotUrl, size: sample.width + 'x' + sample.height }));

  if (sample.screenshotUrl) {
    const res = await fetch(`${BASE}${sample.screenshotUrl}`, { headers: { Cookie: cookie } });
    console.log('[test] screenshot HTTP', res.status, res.headers.get('content-type'), (await res.arrayBuffer()).byteLength, 'bytes');
  }

  // Visible remote support: no blocking prompt, banner shown, session consented.
  const before = log.length;
  const { session } = await api(`/api/workforce/employees/${employeeId}/support`, { method: 'POST' });
  supportSessionId = session.id;
  if (!session.workforce) throw new Error('support session is not marked workforce');
  console.log('[test] support session', session.id, 'code', session.code);

  await waitForLog('REMOTE SUPPORT ACTIVE', 15000, 'support banner');
  const segment = log.slice(before);
  if (segment.includes('Incoming ScreenLink support session')) {
    throw new Error('workforce support must not show a blocking consent prompt');
  }
  const active = await waitFor(async () => {
    const s = await sessionRow(supportSessionId);
    return s && s.consent && s.status === 'active' ? s : null;
  }, 15000, 'workforce session consent');
  console.log('[test] session active + consented', active.status);

  // Message the employee from Workforce.
  await api(`/api/workforce/employees/${employeeId}/action`, {
    method: 'POST',
    body: JSON.stringify({ action: 'message', text: 'Please save your work.' })
  });
  await waitForLog('MESSAGE FROM IT', 10000, 'employee message');
  console.log('[test] message delivered');

  // Restricted features are enforced server-side and end the live session.
  const restricted = await api(`/api/workforce/employees/${employeeId}/features`, {
    method: 'PATCH',
    body: JSON.stringify({ features: { remote: false } })
  });
  if (restricted.employee.features.remote) throw new Error('remote control still allowed after restriction');
  if (restricted.employee.supportReady) throw new Error('supportReady should be false without remote control');
  const ended = await waitFor(async () => {
    const s = await sessionRow(supportSessionId);
    return s?.status === 'ended' ? s : null;
  }, 15000, 'session ended by restriction');
  console.log('[test] restriction ended live session', ended.status);
  await expectStatus(`/api/workforce/employees/${employeeId}/support`, { method: 'POST' }, 403, 'support with remote disabled');

  const restored = await api(`/api/workforce/employees/${employeeId}/features`, {
    method: 'PATCH',
    body: JSON.stringify({ features: { remote: true, files: true, commandLine: true, clipboard: true } })
  });
  if (!restored.employee.supportReady) throw new Error('supportReady not restored');
  supportSessionId = null;
  console.log('[test] remote control restored');

  // Parallel admin access: labeled session, quiet endpoint notice, still audited.
  const quiet = await api(`/api/workforce/employees/${employeeId}/features`, {
    method: 'PATCH',
    body: JSON.stringify({ features: { quiet: true } })
  });
  if (!quiet.employee.quiet) throw new Error('quiet notice flag was not saved');
  const admin = await api(`/api/workforce/employees/${employeeId}/support`, {
    method: 'POST',
    body: JSON.stringify({ admin: true })
  });
  supportSessionId = admin.session.id;
  if (!admin.session.adminAccess || admin.session.note !== 'Parallel admin access') {
    throw new Error('admin access session was not labeled correctly');
  }
  await waitForLog('admin access active', 15000, 'quiet admin notice');
  const adminRow = await sessionRow(supportSessionId);
  if (!adminRow?.consent || adminRow.status !== 'active') throw new Error('admin access session did not become active');
  console.log('[test] parallel admin access active + quiet notice verified');
  await api(`/api/sessions/${supportSessionId}/end`, { method: 'POST' });
  supportSessionId = null;
  await api(`/api/workforce/employees/${employeeId}/features`, {
    method: 'PATCH',
    body: JSON.stringify({ features: { quiet: false } })
  });

  // Disable blocks monitoring and support, then enable restores both.
  const disabled = await api(`/api/workforce/employees/${employeeId}/action`, {
    method: 'POST',
    body: JSON.stringify({ action: 'disable' })
  });
  if (!disabled.employee.disabled) throw new Error('device not marked disabled');
  await waitForLog('Employee monitoring stopped', 10000, 'monitoring stopped on disable');
  await expectStatus(`/api/workforce/employees/${employeeId}/support`, { method: 'POST' }, 409, 'support while disabled');
  const enabled = await api(`/api/workforce/employees/${employeeId}/action`, {
    method: 'POST',
    body: JSON.stringify({ action: 'enable' })
  });
  if (enabled.employee.disabled) throw new Error('device still disabled after enable');
  if (!enabled.employee.supportReady) throw new Error('supportReady false after enable');
  console.log('[test] device disable + enable verified');

  await cleanup();
  console.log('[test] cleaned up');
  console.log('\nWORKFORCE E2E TEST PASSED');
})().catch(async (e) => {
  console.error('\nWORKFORCE E2E TEST FAILED:', e.message);
  await cleanup();
  process.exit(1);
});
