'use strict';

/**
 * Managed (silent) deployment test.
 *
 * Verifies the click-to-install Workforce flow end to end without touching the
 * Windows installer itself:
 *  - an authenticated admin can mint a single-use install link,
 *  - the link wraps a requireAdministrator EXE and a tokenized silent script,
 *  - an agent started with the enrollment token + organization attestation
 *    auto-enrolls into Workforce and starts monitoring without an endpoint
 *    prompt,
 *  - the enrollment link cannot be reused after registration.
 *
 * Run against a disposable/test server, not a production database.
 */

const { spawn } = require('node:child_process');
const path = require('node:path');
const fs = require('node:fs');
const os = require('node:os');
const AGENT = require('./agent-exe');

const BASE = process.env.BASE || 'http://localhost:3100';
const ROOT = path.join(__dirname, '..');
const ORG = process.env.TEST_ORG || 'Acme QA';
const DEVICE_NAME = process.env.TEST_DEVICE_NAME || 'MANAGED-QA';
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function login() {
  const res = await fetch(`${BASE}/api/auth/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email: process.env.ADMIN_EMAIL || 'admin@screenlink.local', password: process.env.ADMIN_PASSWORD || 'screenlink123' })
  });
  if (!res.ok) throw new Error(`login failed: ${res.status}`);
  const c = res.headers.getSetCookie?.()[0] || res.headers.get('set-cookie');
  return c.split(';')[0];
}

async function main() {
  const cookie = await login();

  console.log('1. click-to-install link + UAC wrapper');
  const linkRes = await fetch(`${BASE}/api/workforce/install-link`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Cookie: cookie },
    body: JSON.stringify({ org: ORG })
  });
  if (!linkRes.ok) throw new Error(`install-link failed: ${linkRes.status}`);
  const link = await linkRes.json();
  const installUrl = new URL(link.url);
  const token = installUrl.searchParams.get('enroll');
  if (!token) throw new Error('install link has no enrollment token');
  if (!link.command.includes('install.ps1')) throw new Error('install command does not use the silent installer');
  if (!link.expiresAt) throw new Error('install link has no expiry');

  const exeRes = await fetch(link.url);
  if (!exeRes.ok) throw new Error(`workforce EXE download failed: ${exeRes.status}`);
  const exe = Buffer.from(await exeRes.arrayBuffer());
  if (!exe.includes(Buffer.from('requireAdministrator'))) throw new Error('workforce EXE is not requireAdministrator');
  if (!exe.includes(Buffer.from(`enroll=${token}`))) throw new Error('workforce EXE is missing its enrollment token');
  console.log('   single-use token, UAC manifest and embedded token - OK');

  console.log('2. tokenized silent installer script');
  const missing = await fetch(`${BASE}/api/agent/install.ps1?silent=1&org=${encodeURIComponent(ORG)}`);
  if (missing.status !== 400) throw new Error(`tokenless silent installer returned ${missing.status}, expected 400`);
  const installer = await fetch(`${BASE}/api/agent/install.ps1?silent=1&org=${encodeURIComponent(ORG)}&enroll=${encodeURIComponent(token)}`).then((r) => r.text());
  for (const needle of ['ProgramData', 'Register-ScheduledTask', 'BUILTIN\\Users', 'orgConsent', 'enrollToken', '--background', '--config-dir=', '--omit=dev', 'run-agent.vbs']) {
    if (!installer.includes(needle)) throw new Error(`silent installer missing ${needle}`);
  }
  console.log('   machine-wide, user-session startup task, enrollment config - OK');

  console.log('3. managed agent registration');
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'sl-managed-'));
  fs.writeFileSync(path.join(dir, 'config.json'), JSON.stringify({
    server: BASE,
    name: DEVICE_NAME,
    unattended: true,
    background: true,
    consentMethod: 'attested',
    enrollToken: token,
    orgConsent: { name: ORG, by: 'it-admin', at: new Date().toISOString() }
  }));

  const agent = spawn(AGENT, ['--unattended', '--background', `--config-dir=${dir}`], {
    stdio: 'ignore',
    env: { ...process.env, SCREENLINK_TEST_NO_SYS: '1' }
  });
  const agentLogFile = path.join(dir, 'agent.log');
  let agentLog = '';
  const cleanup = () => { try { agent.kill(); } catch {} };
  process.on('exit', cleanup);

  let employee = null;
  for (let i = 0; i < 30; i++) {
    await sleep(1000);
    const wf = await fetch(`${BASE}/api/workforce`, { headers: { Cookie: cookie } }).then((r) => r.json());
    employee = (wf.employees || []).find((e) =>
      (e.deviceName === DEVICE_NAME || e.name === DEVICE_NAME) && e.consentMethod === 'admin-attested'
    );
    if (employee?.monitored && employee.consentAt) break;
  }
  if (!employee) throw new Error('managed agent was not auto-enrolled');
  if (employee.consentMethod !== 'admin-attested') throw new Error(`expected admin-attested consent, got ${employee.consentMethod}`);
  if (employee.consentedBy !== 'it-admin') throw new Error(`expected attester it-admin, got ${employee.consentedBy}`);
  if (!employee.monitored) throw new Error('employee not monitored after attestation');
  console.log(`   auto-enrolled: ${employee.name} - consent=${employee.consentMethod} by ${employee.consentedBy}`);

  console.log('4. endpoint notice + audit');
  // Background mode mirrors output to agent.log in the config directory. The
  // employee row can also be visible a moment before monitor:enable arrives.
  for (let i = 0; i < 10; i++) {
    try { agentLog = fs.readFileSync(agentLogFile, 'utf8'); } catch {}
    if (/MANAGED DEVICE/.test(agentLog)) break;
    await sleep(500);
  }
  if (!/MANAGED DEVICE/.test(agentLog)) {
    console.error('--- agent log ---\n' + agentLog + '\n--- end agent log ---');
    throw new Error('agent did not print the managed-device notice');
  }
  if (!/Policy accepted on the organization's behalf by it-admin/.test(agentLog)) throw new Error('agent did not record who attested the policy');
  if (/Approve monitoring policy\?/i.test(agentLog)) throw new Error('agent prompted in background mode');
  console.log('   visible notice in agent output, no prompt');

  const events = await fetch(`${BASE}/api/events?limit=30`, { headers: { Cookie: cookie } }).then((r) => r.json());
  if (!events.events.some((e) => e.type === 'workforce.autoenroll' || e.type === 'workforce.consent.attested')) {
    throw new Error('attestation missing from the audit trail');
  }
  console.log('   audit trail: workforce.autoenroll / workforce.consent.attested');

  console.log('5. enrollment link is single-use');
  const reuse = await fetch(link.url);
  if (reuse.ok) throw new Error('enrollment link still downloads after registration');
  console.log(`   reuse rejected with HTTP ${reuse.status}`);

  console.log('6. cleanup');
  await fetch(`${BASE}/api/workforce/employees/${employee.id}`, { method: 'DELETE', headers: { Cookie: cookie } });
  await fetch(`${BASE}/api/devices/${employee.deviceId}`, { method: 'DELETE', headers: { Cookie: cookie } });
  cleanup();
  await sleep(400);
  fs.rmSync(dir, { recursive: true, force: true });
  console.log('[test] cleaned up');
  console.log('\nMANAGED DEPLOYMENT TEST PASSED');
}

main().catch((e) => { console.error('FAILED:', e.message); process.exit(1); });
