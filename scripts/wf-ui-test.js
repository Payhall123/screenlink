'use strict';

const { chromium } = require('playwright-core');
const path = require('node:path');
const fs = require('node:fs');

const BASE = 'http://localhost:3100';
const EDGE = 'C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe';
const OUT = path.join(__dirname, '..', 'docs', 'screenshots');

(async () => {
  const browser = await chromium.launch({ executablePath: EDGE, headless: true });
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const errors = [];
  page.on('pageerror', (e) => errors.push(`pageerror: ${e.message}`));
  page.on('console', (m) => { if (m.type() === 'error') errors.push(`console: ${m.text()}`); });
  page.on('dialog', (d) => d.accept());

  await page.goto(`${BASE}/login`, { waitUntil: 'networkidle' });
  await page.fill('#email', 'admin@screenlink.local');
  await page.fill('#password', 'screenlink123');
  await page.click('#submit');
  await page.waitForURL('**/app', { timeout: 15000 });
  await page.waitForTimeout(800);

  console.log('open workforce');
  await page.click('.sb-item[data-view="workforce"]');
  await page.waitForSelector('#view-workforce.active', { timeout: 5000 });
  await page.waitForTimeout(800);
  console.log('   title:', (await page.textContent('#page-title')).trim());
  console.log('   timeline:', (await page.textContent('#wf-timeline')).trim().slice(0, 80));
  await page.screenshot({ path: path.join(OUT, 'workforce.png') });

  console.log('open enroll modal');
  await page.click('#wf-enroll');
  await page.waitForSelector('#wf-enroll-create', { timeout: 5000 });
  console.log('   modal:', (await page.textContent('#modal-title')).trim());
  const deviceOptions = await page.$$eval('#wf-enroll-device option', (els) => els.map((e) => e.textContent.trim()));
  console.log('   devices:', deviceOptions.join(' | '));
  if (!deviceOptions.length || deviceOptions[0].startsWith('No eligible')) {
    console.log('   no online device, skipping enroll');
    await page.click('#modal-cancel');
  } else {
    await page.fill('#wf-enroll-name', 'UI Test Employee');
    await page.fill('#wf-enroll-email', 'uitest@example.com');
    await page.click('#wf-enroll-create');
    await page.waitForSelector('#wf-employees tr td.name', { timeout: 10000 });
    const row = (await page.textContent('#wf-employees')).trim();
    console.log('   enrolled row:', row.replace(/\s+/g, ' ').slice(0, 120));
    await page.screenshot({ path: path.join(OUT, 'workforce-enrolled.png') });

    console.log('open manage panel');
    await page.click('[data-wf-manage]');
    await page.waitForSelector('#wf-mg-control', { timeout: 5000 });
    const sections = await page.$$eval('.wf-section h4', (els) => els.map((e) => e.textContent.trim()));
    const flags = await page.$$eval('.wf-flags .wf-flag', (els) => els.map((e) => `${e.textContent.trim()}:${e.classList.contains('on') ? 'on' : 'off'}`));
    console.log('   manage sections:', sections.join(' | '));
    console.log('   row flags:', flags.join(' '));
    console.log('   control button:', await page.isDisabled('#wf-mg-control') ? 'disabled' : 'enabled');
    await page.screenshot({ path: path.join(OUT, 'workforce-manage.png') });
    await page.click('#modal-cancel');

    console.log('remove employee');
    await page.click('[data-wf-remove]');
    await page.waitForTimeout(800);
    const after = (await page.textContent('#wf-employees')).trim();
    console.log('   after remove:', after.replace(/\s+/g, ' ').slice(0, 100));
  }

  await browser.close();
  if (errors.length) {
    console.log('\nBROWSER ERRORS:');
    for (const e of errors) console.log(' -', e);
    process.exitCode = 1;
  } else {
    console.log('\nWORKFORCE UI TEST PASSED — no page errors');
  }
})().catch((e) => { console.error('WORKFORCE UI TEST FAILED:', e); process.exit(1); });
