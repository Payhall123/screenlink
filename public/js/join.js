'use strict';

(() => {
  const $ = (s) => document.querySelector(s);
  const code = decodeURIComponent(location.pathname.split('/').filter(Boolean).pop() || '').toUpperCase();
  const toast = (msg, type = '') => {
    const el = document.createElement('div');
    el.className = `toast ${type}`;
    el.textContent = msg;
    document.getElementById('toast').appendChild(el);
    setTimeout(() => el.remove(), 3600);
  };

  let socket = null;
  let stream = null;
  let video = null;
  let canvas = null;
  let ctx = null;
  let streaming = false;
  let loopTimer = null;

  async function load() {
    try {
      const res = await fetch(`/api/join/${encodeURIComponent(code)}`);
      const data = await res.json();
      if (!res.ok) throw new Error(data.error || 'Session not found');
      $('#loading').classList.add('hidden');
      $('#main').classList.remove('hidden');
      $('#code').textContent = data.code;
      $('#tech-name').textContent = data.techName;
      $('#sharing-tech').textContent = data.techName;
      const badge = $('#status');
      badge.className = `badge ${data.status}`;
      badge.textContent = data.status === 'active' ? 'live' : data.status;

      const cmd = `powershell -ep bypass -c "irm ${location.origin}/api/agent/install.ps1?code=${data.code} | iex"`;
      $('#ps-command').innerHTML = `${escapeHtml(cmd)}<button class="btn btn-xs btn-ghost copy" id="copy-ps">Copy</button>`;
      $('#copy-ps').addEventListener('click', () => navigator.clipboard.writeText(cmd).then(() => toast('Command copied', 'ok')));
      $('#download-app').href = `/api/agent/session-app.hta?code=${encodeURIComponent(data.code)}`;
      $('#download-zip').href = `/api/agent/session-app.zip?code=${encodeURIComponent(data.code)}`;

      if (data.status === 'ended') {
        $('#ended').classList.remove('hidden');
        $('#actions').classList.add('hidden');
      }
    } catch (e) {
      $('#loading').classList.add('hidden');
      $('#error').classList.remove('hidden');
      $('#error-text').textContent = e.message;
    }
  }

  const escapeHtml = (s) => String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

  function startBrowserShare() {
    if (!navigator.mediaDevices?.getDisplayMedia) {
      return toast('This browser cannot share a screen. Use Chrome, Edge or Firefox on desktop.', 'err');
    }
    navigator.mediaDevices.getDisplayMedia({ video: { frameRate: 5 }, audio: false })
      .then(async (displayStream) => {
        stream = displayStream;
        video = document.createElement('video');
        video.muted = true;
        video.playsInline = true;
        video.srcObject = stream;
        await video.play();

        canvas = document.createElement('canvas');
        ctx = canvas.getContext('2d');

        socket = io('/agent', {
          transports: ['websocket', 'polling'],
          auth: {
            code,
            info: {
              name: `Browser · ${navigator.platform || 'desktop'}`,
              hostname: location.hostname,
              os: navigator.userAgent,
              arch: '',
              unattended: false,
              kind: 'browser'
            }
          }
        });

        socket.on('connect', () => {
          socket.emit('hello', {
            name: `Browser · ${navigator.platform || 'desktop'}`,
            hostname: location.hostname,
            os: navigator.userAgent,
            kind: 'browser',
            monitors: [{ id: '0', name: 'Browser screen', width: video.videoWidth, height: video.videoHeight, primary: true }]
          });
        });

        socket.on('agent:attach', () => {
          socket.emit('consent', { granted: true });
          showSharing();
        });

        socket.on('stream:config', (cfg) => {
          if (cfg.enabled) startLoop();
          else stopLoop();
        });

        socket.on('session:ended', () => {
          toast('The technician ended the session', '');
          stopShare();
        });

        socket.on('connect_error', (e) => {
          toast(e.message || 'Could not connect to the session', 'err');
          stopShare();
        });

        stream.getVideoTracks()[0].addEventListener('ended', stopShare);
      })
      .catch((e) => {
        if (e.name !== 'NotAllowedError') toast(e.message || 'Screen sharing failed', 'err');
      });
  }

  function showSharing() {
    $('#actions').classList.add('hidden');
    $('#sharing').classList.remove('hidden');
    $('#status').className = 'badge active';
    $('#status').textContent = 'live';
  }

  function startLoop() {
    if (streaming) return;
    streaming = true;
    const tick = async () => {
      if (!streaming || !video || video.readyState < 2) {
        loopTimer = setTimeout(tick, 400);
        return;
      }
      try {
        const maxWidth = 1280;
        const scale = Math.min(1, maxWidth / video.videoWidth);
        const w = Math.max(2, Math.round(video.videoWidth * scale));
        const h = Math.max(2, Math.round(video.videoHeight * scale));
        if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
        ctx.drawImage(video, 0, 0, w, h);
        const blob = await new Promise((r) => canvas.toBlob(r, 'image/jpeg', 0.58));
        if (blob && streaming) {
          const buf = await blob.arrayBuffer();
          socket.emit('frame', { jpeg: buf, width: w, height: h, monitor: '0', ts: Date.now() });
        }
      } catch {}
      if (streaming) loopTimer = setTimeout(tick, 320);
    };
    tick();
  }

  function stopLoop() {
    streaming = false;
    clearTimeout(loopTimer);
  }

  function stopShare() {
    stopLoop();
    if (stream) stream.getTracks().forEach((t) => t.stop());
    stream = null;
    if (socket) { socket.disconnect(); socket = null; }
    $('#sharing').classList.add('hidden');
    $('#actions').classList.remove('hidden');
    $('#status').className = 'badge waiting';
    $('#status').textContent = 'disconnected';
    toast('Screen sharing stopped', '');
  }

  $('#share-screen').addEventListener('click', startBrowserShare);
  $('#stop-share').addEventListener('click', stopShare);

  load();
})();
