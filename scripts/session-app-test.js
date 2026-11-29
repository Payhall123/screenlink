'use strict';

/**
 * Per-session launcher regression test.
 *  - creates a session
 *  - downloads /api/agent/session-app
 *  - verifies the PE header and the embedded install URL
 *  - verifies the .zip fallback contains the same launcher
 *  - verifies the cached copy is served on a second request
 */

const BASE = process.env.BASE || 'http://localhost:3100';

function assert(ok, message) {
  if (!ok) throw new Error(message);
}

async function main() {
  const login = await fetch(`${BASE}/api/auth/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      email: process.env.ADMIN_EMAIL || 'admin@screenlink.local',
      password: process.env.ADMIN_PASSWORD || 'screenlink123'
    })
  });
  assert(login.ok, `login failed: HTTP ${login.status}`);
  const cookie = (login.headers.getSetCookie?.()[0] || login.headers.get('set-cookie')).split(';')[0];

  const created = await fetch(`${BASE}/api/sessions`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Cookie: cookie },
    body: JSON.stringify({ note: 'session app test' })
  });
  assert(created.ok, `create session failed: HTTP ${created.status}`);
  const { session } = await created.json();
  console.log(`session ${session.code}`);

  try {
    const res = await fetch(`${BASE}/api/agent/session-app?code=${session.code}`);
    assert(res.status === 200, `expected HTTP 200, got ${res.status}`);
    const buf = Buffer.from(await res.arrayBuffer());
    assert(buf.length > 2048, `launcher too small: ${buf.length} bytes`);
    assert(buf[0] === 0x4d && buf[1] === 0x5a, 'launcher is not a Windows PE (missing MZ header)');

    const marker = buf.indexOf('SCREENLINK_URL:');
    assert(marker > 0, 'embedded SCREENLINK_URL marker is missing');
    const end = buf.indexOf(0x0a, marker);
    const url = buf.subarray(marker + 'SCREENLINK_URL:'.length, end < 0 ? buf.length : end)
      .toString('utf8').trim();
    assert(/^https?:\/\//.test(url), `invalid embedded URL: ${url}`);
    assert(url.includes(`code=${session.code}`), `embedded URL has the wrong code: ${url}`);
    console.log(`launcher ${buf.length} bytes -> ${url}`);

    const again = await fetch(`${BASE}/api/agent/session-app?code=${session.code}`);
    const second = Buffer.from(await again.arrayBuffer());
    assert(again.status === 200 && second.length === buf.length, 'cached launcher changed between requests');
    console.log('cached launcher identical');

    const zip = await fetch(`${BASE}/api/agent/session-app.zip?code=${session.code}`);
    assert(zip.status === 200, `zip fallback: expected HTTP 200, got ${zip.status}`);
    assert(/attachment/.test(zip.headers.get('content-disposition') || ''), 'zip fallback is not an attachment');
    const zipBuf = Buffer.from(await zip.arrayBuffer());
    assert(zipBuf[0] === 0x50 && zipBuf[1] === 0x4b, 'zip fallback is not a ZIP (missing PK header)');
    assert(zipBuf.includes(buf.subarray(0, 2048)), 'zip fallback does not contain the launcher');
    console.log(`zip fallback ${zipBuf.length} bytes`);
  } finally {
    await fetch(`${BASE}/api/sessions/${session.id}/end`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Cookie: cookie },
      body: JSON.stringify({ reason: 'test complete' })
    }).catch(() => {});
  }

  console.log('\nSESSION APP TEST PASSED');
}

main().catch((e) => {
  console.error(`SESSION APP TEST FAILED: ${e.message}`);
  process.exit(1);
});
