'use strict';

// Captures the same-PC "Self-preview paused" guard for the docs.
const { chromium } = require('playwright-core');
const { spawn } = require('node:child_process');
const path = require('node:path');
const fs = require('node:fs');
const os = require('node:os');
const AGENT = require('./agent-exe');

const BASE = process.env.BASE || 'http://localhost:3100';
const EDGE = 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe';
const OUT = path.join(__dirname, '..', 'docs', 'screenshots', 'session-self-guard.png');

(async () => {
  const browser = await chromium.launch({ executablePath: EDGE, headless: true });
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(`${BASE}/login`, { waitUntil: 'networkidle' });
  await page.fill('#email', 'admin@screenlink.local');
  await page.fill('#password', 'screenlink123');
  await page.click('#submit');
  await page.waitForURL('**/app', { timeout: 15000 });

  const code = await page.evaluate(async () => {
    const res = await fetch('/api/sessions', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ note: 'Same-PC self-preview guard' })
    });
    return (await res.json()).session.code;
  });

  const agent = spawn(AGENT, [`--server=${BASE}`, `--code=${code}`, '--yes', '--name=GUARD-SHOT', `--config-dir=${fs.mkdtempSync(path.join(os.tmpdir(), 'screenlink-guard-'))}`], {
    stdio: 'ignore'
  });

  await page.waitForTimeout(2500);
  await page.click('.sb-item[data-view="sessions"]');
  await page.waitForTimeout(600);
  await page.click('#sessions-body button[data-open]');
  await page.waitForSelector('#self-start', { state: 'visible', timeout: 25000 });
  await page.waitForTimeout(600);
  await page.screenshot({ path: OUT });
  console.log('guard screenshot saved:', OUT);

  await page.click('#self-start');
  await page.waitForTimeout(1800);
  console.log('self-preview started, display meta:', (await page.textContent('#display-meta')).trim());
  await page.screenshot({ path: path.join(__dirname, '..', 'docs', 'screenshots', 'session-self-preview.png') });

  await browser.close();
  agent.kill();
})().catch((e) => { console.error('guard shot failed:', e.message); process.exit(1); });
