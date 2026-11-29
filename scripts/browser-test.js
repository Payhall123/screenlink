'use strict';

/**
 * Browser view-only path test.
 * Simulates the browser guest agent (kind=browser), grants consent and sends
 * one synthetic frame, then verifies the technician gets it and the session is
 * reported as view-only.
 */

const { io } = require('socket.io-client');

const BASE = process.env.BASE || 'http://localhost:3100';
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// 1x1 white JPEG
const JPEG = Buffer.from(
  '/9j/4AAQSkZJRgABAQEAYABgAAD/2wBDAP//////////////////////////////////////////////////////////////////////////////////////2wBDAf//////////////////////////////////////////////////////////////////////////////////////wAARCAABAAEDASIAAhEBAxEB/8QAFQABAQAAAAAAAAAAAAAAAAAAAAX/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/9oADAMBAAIQAxAAAAH/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/9oACAEBAAEFAqf/xAAUEQEAAAAAAAAAAAAAAAAAAAAA/9oACAEDAQE/ASP/xAAUEQEAAAAAAAAAAAAAAAAAAAAA/9oACAECAQE/ASP/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/9oACAEBAAY/Aqf/xAAUEAEAAAAAAAAAAAAAAAAAAAAA/9oACAEBAAE/IV//2gAMAwEAAgADAAAAEP/EABQRAQAAAAAAAAAAAAAAAAAAABD/2gAIAQMBAT8QH//EABQRAQAAAAAAAAAAAAAAAAAAABD/2gAIAQIBAT8QH//EABQQAQAAAAAAAAAAAAAAAAAAABD/2gAIAQEAAT8QH//Z',
  'base64'
);

async function main() {
  const login = await fetch(`${BASE}/api/auth/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email: 'admin@screenlink.local', password: 'screenlink123' })
  });
  if (!login.ok) throw new Error('login failed');
  const cookie = (login.headers.getSetCookie?.()[0] || login.headers.get('set-cookie')).split(';')[0];

  const { session } = await fetch(`${BASE}/api/sessions`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Cookie: cookie },
    body: JSON.stringify({ note: 'browser view-only test' })
  }).then((r) => r.json());

  console.log('session', session.code);

  const guest = io(`${BASE}/agent`, {
    transports: ['websocket'],
    reconnection: false,
    auth: {
      code: session.code,
      info: { kind: 'browser', name: 'Browser test', hostname: 'browser', os: 'test' }
    }
  });

  guest.on('agent:attach', () => {
    console.log('guest attached, granting consent');
    guest.emit('consent', { granted: true });
    setTimeout(() => {
      guest.emit('frame', { jpeg: JPEG, width: 1, height: 1, monitor: '0', ts: Date.now() });
      guest.emit('frame', { jpeg: JPEG, width: 1, height: 1, monitor: '0', ts: Date.now() });
    }, 300);
  });

  const tech = io(`${BASE}/console`, {
    transports: ['websocket'],
    extraHeaders: { Cookie: cookie },
    reconnection: false,
    forceNew: true
  });

  let frames = 0;
  let kind = null;

  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('timeout')), 20000);
    tech.on('connect', () => {
      tech.emit('session:join', { sessionId: session.id }, (ack) => {
        if (!ack?.ok) return reject(new Error(ack?.error || 'join failed'));
        kind = ack.kind;
        console.log('join ack kind =', kind, 'agentOnline =', ack.agentOnline);
      });
    });
    tech.on('frame', () => {
      frames++;
      if (frames >= 2) {
        clearTimeout(timer);
        resolve();
      }
    });
    tech.on('connect_error', (e) => reject(new Error(e.message)));
  });

  await fetch(`${BASE}/api/sessions/${session.id}/end`, { method: 'POST', headers: { Cookie: cookie } });
  tech.close();
  guest.close();
  await sleep(300);

  const ok = kind === 'browser' && frames >= 2;
  console.log(`frames=${frames} kind=${kind}`);
  console.log(ok ? '\nBROWSER TEST PASSED' : '\nBROWSER TEST FAILED');
  if (!ok) process.exit(1);
}

main().catch((e) => { console.error('FAILED:', e.message); process.exit(1); });
