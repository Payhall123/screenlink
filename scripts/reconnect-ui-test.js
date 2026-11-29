'use strict';

const { chromium } = require('playwright-core');
const { spawn } = require('node:child_process');
const path = require('node:path');
const fs = require('node:fs');
const os = require('node:os');
const AGENT = require('./agent-exe');

const BASE = process.env.BASE || 'http://localhost:3100';
const EDGE = 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe';

(async () => {
  const browser = await chromium.launch({ executablePath: EDGE, headless: true });
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  const errors = [];
  page.on('pageerror', (e) => errors.push(`pageerror: ${e.message}`));
  page.on('console', (m) => { if (m.type() === 'error') errors.push(`console: ${m.text()}`); });

  await page.goto(`${BASE}/login`, { waitUntil: 'networkidle' });
  await page.fill('#email', 'admin@screenlink.local');
  await page.fill('#password', 'screenlink123');
  await page.click('#submit');
  await page.waitForURL('**/app', { timeout: 15000 });
  await page.waitForTimeout(800);

  await page.click('#new-session-btn');
  await page.fill('#modal-note', 'Reconnect test');
  await page.click('#modal-create');
  await page.waitForSelector('#modal-open-session', { timeout: 10000 });
  const code = (await page.textContent('.join-code')).trim();
  await page.click('#modal-open-session');

  const agent = spawn(AGENT, [`--server=${BASE}`, `--code=${code}`, '--yes', '--name=RECONNECT-TEST', `--config-dir=${fs.mkdtempSync(path.join(os.tmpdir(), 'screenlink-reconnect-'))}`], {
    stdio: ['ignore', 'pipe', 'pipe']
  });
  agent.stdout.on('data', () => {});
  agent.stderr.on('data', () => {});

  await page.waitForFunction(() => document.querySelector('#waiting')?.classList.contains('hidden'), null, { timeout: 30000 });
  console.log('viewer connected');

  const sessionId = await page.evaluate(async (sessionCode) => {
    const { sessions } = await fetch('/api/sessions').then((r) => r.json());
    return sessions.find((s) => s.code === sessionCode)?.id;
  }, code);
  if (!sessionId) throw new Error('session id not found');

  const joins = async () => page.evaluate(async (id) => {
    const { events } = await fetch('/api/events?limit=100').then((r) => r.json());
    return events.filter((e) => e.session_id === id && e.type === 'tech.join').length;
  }, sessionId);

  const before = await joins();
  console.log('tech.join events before:', before);

  // Force the underlying engine connection closed. Socket.IO reconnects
  // automatically, which exercises the console's session rejoin handler.
  await page.evaluate(() => window.__screenlink?.socket?.io?.engine?.close());
  await page.waitForTimeout(6000);

  const after = await joins();
  const open = await page.evaluate(() => document.querySelector('#session')?.classList.contains('open'));
  const status = await page.evaluate(() => document.querySelector('#s-status')?.textContent);
  console.log('tech.join events after:', after, 'viewer open:', open, 'status:', status);

  await page.evaluate(async (id) => { await fetch(`/api/sessions/${id}/end`, { method: 'POST' }); }, sessionId);
  agent.kill();
  await browser.close();

  const ok = after > before && open && status === 'active' && errors.length === 0;
  if (errors.length) console.log('errors:', errors);
  console.log(ok ? 'RECONNECT TEST PASSED' : 'RECONNECT TEST FAILED');
  process.exit(ok ? 0 : 1);
})().catch((e) => { console.error('RECONNECT TEST FAILED:', e.message); process.exit(1); });
