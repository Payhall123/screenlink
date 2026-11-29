'use strict';

const { chromium } = require('playwright-core');
const { spawn } = require('node:child_process');
const path = require('node:path');
const fs = require('node:fs');
const os = require('node:os');
const AGENT = require('./agent-exe');

const BASE = process.env.BASE || 'http://localhost:3100';
const EDGE = 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe';
const OUT = path.join(__dirname, '..', 'docs', 'screenshots');
fs.mkdirSync(OUT, { recursive: true });

(async () => {
  const browser = await chromium.launch({ executablePath: EDGE, headless: true });
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 1 });
  const errors = [];
  page.on('pageerror', (e) => errors.push(`pageerror: ${e.message}`));
  page.on('console', (m) => { if (m.type() === 'error') errors.push(`console: ${m.text()}`); });

  console.log('landing');
  await page.goto(BASE, { waitUntil: 'networkidle' });
  await page.screenshot({ path: path.join(OUT, 'landing.png'), fullPage: false });

  console.log('login page');
  await page.goto(`${BASE}/login`, { waitUntil: 'networkidle' });
  await page.screenshot({ path: path.join(OUT, 'login.png') });

  console.log('sign in');
  await page.fill('#email', 'admin@screenlink.local');
  await page.fill('#password', 'screenlink123');
  await page.click('#submit');
  await page.waitForURL('**/app', { timeout: 15000 });
  await page.waitForTimeout(1200);
  await page.screenshot({ path: path.join(OUT, 'dashboard.png') });

  console.log('create session');
  await page.click('#new-session-btn');
  await page.fill('#modal-note', 'Demo: POS terminal is slow');
  await page.click('#modal-create');
  await page.waitForSelector('#modal-open-session', { timeout: 10000 });
  const code = (await page.textContent('.join-code')).trim();
  console.log('   code', code);
  await page.screenshot({ path: path.join(OUT, 'session-created.png') });

  console.log('join page');
  const joinPage = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await joinPage.goto(`${BASE}/join/${code}`, { waitUntil: 'networkidle' });
  await joinPage.waitForTimeout(700);
  await joinPage.screenshot({ path: path.join(OUT, 'join.png') });
  console.log('   join status:', (await joinPage.textContent('#status')).trim());
  await joinPage.close();

  console.log('modal re-open');
  await page.click('#modal-cancel');
  await page.click('#new-session-btn');
  await page.waitForSelector('#modal-device', { timeout: 5000 });
  await page.click('#modal-cancel');
  console.log('   modal template restored OK');

  console.log('start agent');
  const agent = spawn(AGENT, [`--server=${BASE}`, `--code=${code}`, '--yes', '--name=FRONTDESK-02', `--config-dir=${fs.mkdtempSync(path.join(os.tmpdir(), 'screenlink-ui-'))}`], {
    stdio: ['ignore', 'pipe', 'pipe']
  });
  let agentLog = '';
  agent.stdout.on('data', (d) => { agentLog += d; });
  agent.stderr.on('data', (d) => { agentLog += d; });

  console.log('open viewer');
  await page.click('.sb-item[data-view="sessions"]');
  await page.waitForTimeout(500);
  await page.click(`#sessions-body button[data-open]`);
  await page.waitForFunction(() => {
    const guard = document.querySelector('#self-guard');
    const waiting = document.querySelector('#waiting');
    return waiting?.classList.contains('hidden') || (guard && !guard.classList.contains('hidden'));
  }, null, { timeout: 30000 });
  if (await page.isVisible('#self-start')) {
    console.log('   same-PC guard shown (no recursive mirror) — starting local preview');
    await page.click('#self-start');
  }
  await page.waitForFunction(() => document.querySelector('#waiting')?.classList.contains('hidden'), null, { timeout: 30000 });
  await page.waitForTimeout(1500);
  console.log('   displays:', (await page.textContent('#monitor-tabs')).replace(/\s+/g, ' ').trim());
  console.log('   display meta:', (await page.textContent('#display-meta')).trim());
  await page.click('#zoom-in');
  console.log('   zoom after +:', (await page.textContent('#zoom-level')).trim());
  await page.click('#zoom-level');
  console.log('   zoom after reset:', (await page.textContent('#zoom-level')).trim());

  console.log('multi-display switcher');
  await page.evaluate(() => {
    window.__screenlink.realMonitors = window.__screenlink.monitors;
    const monitors = [
      { id: '0', name: '\\\\.\\DISPLAY1', width: 1280, height: 720, primary: true },
      { id: '1', name: '\\\\.\\DISPLAY2', width: 1920, height: 1080, primary: false },
      { id: 'all', name: 'All displays', width: 3200, height: 1080, virtual: true }
    ];
    window.__screenlink.monitors = monitors;
    window.__screenlinkUI.renderMonitorTabs(monitors);
  });
  const chips = await page.$$eval('#monitor-tabs .display-tab', (els) => els.map((e) => e.textContent.replace(/\s+/g, ' ').trim()));
  console.log('   chips:', chips.join(' | '));
  await page.click('#monitor-tabs [data-monitor="all"]');
  console.log('   selected:', await page.evaluate(() => window.__screenlink.monitorId));
  await page.screenshot({ path: path.join(OUT, 'session-displays.png') });

  // Restore the real endpoint displays so later screenshots (and the stream)
  // reflect the machine under test rather than the simulated list.
  await page.evaluate(() => {
    const real = window.__screenlink.realMonitors || [];
    window.__screenlinkUI.renderMonitorTabs(real);
    if (real[0]) window.__screenlinkUI.selectMonitor(window.__screenlink.monitors[0].id);
  });
  await page.waitForTimeout(1200);
  console.log('   restored:', (await page.textContent('#monitor-tabs')).replace(/\s+/g, ' ').trim());

  console.log('send chat + command');
  await page.fill('#chat-input', 'Hi! I can see your screen. Checking the POS service now.');
  await page.click('#chat-form button');
  await page.click('.tab[data-pane="cmd"]');
  await page.fill('#cmd-input', 'Get-Process | Sort-Object CPU -Descending | Select-Object -First 3 Name,CPU');
  await page.click('#cmd-run');
  await page.waitForTimeout(1500);
  await page.screenshot({ path: path.join(OUT, 'session-cmd.png') });

  await page.click('.tab[data-pane="chat"]');
  await page.waitForTimeout(400);
  await page.screenshot({ path: path.join(OUT, 'session-viewer.png') });

  await page.click('.tab[data-pane="info"]');
  await page.waitForTimeout(300);
  await page.screenshot({ path: path.join(OUT, 'session-info.png') });

  console.log('devices + reports');
  await page.click('#session-back');
  await page.waitForTimeout(500);
  await page.click('.sb-item[data-view="devices"]');
  await page.waitForTimeout(600);
  await page.screenshot({ path: path.join(OUT, 'devices.png') });
  await page.click('.sb-item[data-view="reports"]');
  await page.waitForTimeout(900);
  await page.screenshot({ path: path.join(OUT, 'reports.png') });

  await page.click('.sb-item[data-view="toolbox"]');
  await page.waitForTimeout(400);
  await page.screenshot({ path: path.join(OUT, 'toolbox.png') });

  await browser.close();
  agent.kill();

  if (errors.length) {
    console.log('\nBROWSER ERRORS:');
    for (const e of errors) console.log(' -', e);
    process.exitCode = 1;
  } else {
    console.log('\nUI TEST PASSED — no page errors');
  }
  console.log('screenshots:', OUT);
})().catch((e) => { console.error('UI TEST FAILED:', e.message); process.exit(1); });
