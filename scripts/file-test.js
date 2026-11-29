'use strict';

const { spawn } = require('node:child_process');
const path = require('node:path');
const fs = require('node:fs');
const os = require('node:os');
const { io } = require('socket.io-client');

const BASE = process.env.BASE || 'http://localhost:3100';
const AGENT = require('./agent-exe');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function main() {
  const login = await fetch(`${BASE}/api/auth/login`, {
    method: 'POST', headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ email: 'admin@screenlink.local', password: 'screenlink123' })
  });
  const cookie = (login.headers.getSetCookie?.()[0] || login.headers.get('set-cookie')).split(';')[0];

  const { session } = await fetch(`${BASE}/api/sessions`, {
    method: 'POST', headers: { 'Content-Type': 'application/json', Cookie: cookie },
    body: JSON.stringify({ note: 'file test' })
  }).then((r) => r.json());

  const agent = spawn(AGENT, [`--server=${BASE}`, `--code=${session.code}`, '--yes', '--name=FileBox', `--config-dir=${fs.mkdtempSync(path.join(os.tmpdir(), 'screenlink-file-'))}`], {
    stdio: ['ignore', 'pipe', 'pipe']
  });
  let log = '';
  agent.stdout.on('data', (d) => { log += d; });
  agent.stderr.on('data', (d) => { log += d; });

  const socket = io(`${BASE}/console`, { transports: ['websocket'], extraHeaders: { Cookie: cookie }, reconnection: false });

  const content = `screenlink file round-trip ${Date.now()}`;
  const name = 'screenlink-smoke.txt';
  let uploaded = false;
  let pulled = null;
  let pullChunks = [];

  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`timeout\n${log}`)), 40_000);
    socket.on('connect', () => {
      socket.emit('session:join', { sessionId: session.id }, (ack) => {
        if (!ack?.ok) return reject(new Error(ack?.error));
      });
    });

    socket.on('consent', ({ granted }) => {
      if (!granted) return reject(new Error('consent denied'));
      setTimeout(() => {
        const data = Buffer.from(content).toString('base64');
        socket.emit('file:upload:start', { id: 'up1', name, size: Buffer.byteLength(content) });
        socket.emit('file:upload:chunk', { id: 'up1', name, data });
        socket.emit('file:upload:end', { id: 'up1', name, size: Buffer.byteLength(content) });
      }, 400);
    });

    socket.on('file:done', (p) => {
      if (p.name === name && !uploaded) {
        uploaded = true;
        const target = path.join(os.homedir(), 'Downloads', 'ScreenLink', name);
        const ok = fs.existsSync(target) && fs.readFileSync(target, 'utf8') === content;
        console.log(`upload -> ${target} : ${ok ? 'OK' : 'MISMATCH'}`);
        socket.emit('file:get', { path: target });
      } else if (p.name === name && uploaded) {
        const got = Buffer.concat(pullChunks.map((c) => Buffer.from(c, 'base64'))).toString();
        pulled = got === content;
        console.log(`pull <- ${p.size} bytes : ${pulled ? 'OK' : 'MISMATCH'}`);
        clearTimeout(timer);
        resolve();
      }
    });

    socket.on('file:start', () => { pullChunks = []; });
    socket.on('file:chunk', ({ data }) => pullChunks.push(data));
    socket.on('connect_error', (e) => reject(new Error(e.message)));
  });

  await fetch(`${BASE}/api/sessions/${session.id}/end`, { method: 'POST', headers: { Cookie: cookie } });
  socket.close();
  agent.kill();
  await sleep(300);

  const ok = uploaded && pulled;
  console.log(ok ? '\nFILE TEST PASSED' : '\nFILE TEST FAILED');
  if (!ok) { console.log(log); process.exit(1); }
}

main().catch((e) => { console.error('FAILED:', e.message); process.exit(1); });
