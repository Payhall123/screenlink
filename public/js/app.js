'use strict';

(() => {
  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => [...root.querySelectorAll(sel)];

  const state = {
    user: null,
    devices: [],
    sessions: [],
    tools: [],
    events: [],
    workforce: null,
    active: null,
    socket: null,
    control: true,
    pointerMode: 'parallel',
    viewOnly: false,
    features: null,
    workforceSession: false,
    activeDeviceId: null,
    monitor: null,
    monitors: [],
    monitorId: null,
    frameSize: null,
    zoom: 'fit',
    zoomPct: 100,
    paused: false,
    selfHost: false,
    selfPreview: false,
    unread: 0,
    frameCount: 0,
    lastFrameAt: 0,
    sessionTimer: null,
    recordTimer: null,
    recorder: null,
    recordChunks: [],
    pull: null,
    uploads: new Map(),
    closing: false
  };

  /* ---------------- helpers ---------------- */

  async function api(path, opts = {}) {
    const res = await fetch(path, {
      credentials: 'same-origin',
      ...opts,
      headers: { ...(opts.body ? { 'Content-Type': 'application/json' } : {}), ...(opts.headers || {}) }
    });
    if (res.status === 401) { location.replace('/login'); throw new Error('Not authenticated'); }
    const ct = res.headers.get('content-type') || '';
    const data = ct.includes('json') ? await res.json() : await res.text();
    if (!res.ok) throw new Error((data && data.error) || `Request failed (${res.status})`);
    return data;
  }

  function toast(message, type = '') {
    const el = document.createElement('div');
    el.className = `toast ${type}`;
    el.textContent = message;
    $('#toast').appendChild(el);
    setTimeout(() => { el.style.opacity = '0'; el.style.transform = 'translateY(6px)'; el.style.transition = '.25s'; }, 3200);
    setTimeout(() => el.remove(), 3550);
  }

  const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const pad = (n) => String(n).padStart(2, '0');
  function fmtDate(iso) {
    if (!iso) return '—';
    const d = new Date(iso);
    return `${d.toLocaleDateString([], { month: 'short', day: 'numeric' })} ${d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}`;
  }
  function fmtDur(from, to) {
    const ms = Math.max(0, new Date(to || Date.now()) - new Date(from));
    const s = Math.floor(ms / 1000);
    const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = s % 60;
    return h ? `${h}:${pad(m)}:${pad(sec)}` : `${pad(m)}:${pad(sec)}`;
  }
  function timeAgo(iso) {
    if (!iso) return 'never';
    const s = Math.floor((Date.now() - new Date(iso)) / 1000);
    if (s < 60) return `${s}s ago`;
    if (s < 3600) return `${Math.floor(s / 60)}m ago`;
    if (s < 86400) return `${Math.floor(s / 3600)}h ago`;
    return `${Math.floor(s / 86400)}d ago`;
  }
  function bytes(n) {
    if (!n) return '0 B';
    const u = ['B', 'KB', 'MB', 'GB'];
    const i = Math.min(u.length - 1, Math.floor(Math.log(n) / Math.log(1024)));
    return `${(n / Math.pow(1024, i)).toFixed(i ? 1 : 0)} ${u[i]}`;
  }
  const statusBadge = (s) => `<span class="badge ${esc(s)}">${esc(s)}</span>`;

  /* Consent badges: the device list and the session header show what the
     endpoint actually agreed to, and when the text no longer matches it shows
     pending rather than pretending the old grant still holds. */
  const consentBadge = (c) => {
    if (!c) return '<span class="badge">no consent yet</span>';
    if (c.state === 'granted') {
      const label = c.method === 'attested' ? 'granted (attested)' : 'granted';
      return `<span class="badge consent" title="${esc(c.method)} · ${esc(c.textVersion)} · ${esc((c.textSha256 || '').slice(0, 12))}${c.attestedBy ? ` · by ${esc(c.attestedBy)}` : ''}">${esc(label)}</span>`;
    }
    if (c.state === 'revoked') return '<span class="badge offline" title="Consent revoked on the endpoint">revoked</span>';
    if (c.state === 'declined') return '<span class="badge offline">declined</span>';
    return '<span class="badge waiting">pending</span>';
  };

  const consentDetail = (c) => {
    if (!c) return '';
    const bits = [c.method, c.state];
    if (c.attestedBy) bits.push(`by ${c.attestedBy}`);
    if (c.grantedAt) bits.push(fmtDate(c.grantedAt));
    bits.push(`text ${c.textVersion} · ${String(c.textSha256 || '').slice(0, 12)}`);
    return bits.join(' · ');
  };

  function renderSessionConsent(c) {
    const el = $('#s-consent');
    if (!el) return;
    if (!c) { el.classList.add('hidden'); el.textContent = ''; return; }
    el.classList.remove('hidden');
    el.className = `badge ${c.state === 'granted' ? 'consent' : c.state === 'revoked' || c.state === 'declined' ? 'offline' : 'waiting'}`;
    el.textContent = c.state === 'granted'
      ? (c.method === 'attested' ? 'consent: attested' : 'consent: granted')
      : `consent: ${c.state}`;
    el.title = consentDetail(c);
  }

  /* ---------------- data ---------------- */

  async function loadAll() {
    const [stats, devices, sessions, tools] = await Promise.all([
      api('/api/stats'), api('/api/devices'), api('/api/sessions?limit=80'), api('/api/tools')
    ]);
    state.devices = devices.devices;
    state.sessions = sessions.sessions;
    state.tools = tools.tools;
    renderStats(stats);
    renderDevices();
    renderSessions();
    renderRecent();
    renderTools();
    fillDeviceSelects();
    $('#nav-devices').textContent = state.devices.filter((d) => d.status === 'online').length;
    $('#nav-sessions').textContent = state.sessions.filter((s) => ['waiting', 'active'].includes(s.status)).length;
  }

  async function loadEvents() {
    const data = await api('/api/events?limit=200');
    state.events = data.events;
    renderEvents();
  }

  /* ---------------- user management (admin) ---------------- */

  const canWorkforce = () => state.user?.role === 'admin' || !!state.user?.workforceAccess;

  async function loadUsers() {
    if (state.user?.role !== 'admin') return;
    const { users } = await api('/api/users');
    renderUsers(users);
  }

  function renderUsers(users) {
    $('#users-count').textContent = `${users.length} user${users.length === 1 ? '' : 's'}`;
    const body = $('#users-body');
    if (!users.length) {
      body.innerHTML = '<tr><td colspan="6"><div class="empty"><b>No users yet</b><span>Create one above.</span></div></td></tr>';
      return;
    }
    body.innerHTML = users.map((u) => `
      <tr data-user-id="${esc(u.id)}" data-email="${esc(u.email)}" data-workforce="${u.workforceAccess ? 1 : 0}">
        <td>${esc(u.email)}${u.id === state.user?.id ? ' <span class="tiny muted">(you)</span>' : ''}</td>
        <td>${esc(u.name || '—')}</td>
        <td>${u.role === 'admin' ? '<span class="badge business">admin</span>' : 'tech'}</td>
        <td>${u.workforceAccess ? '<span class="badge online">yes</span>' : '<span class="badge">no</span>'}</td>
        <td>${fmtDate(u.createdAt)}</td>
        <td style="white-space:nowrap">
          <button class="btn btn-ghost btn-xs" data-user-action="toggle-workforce">${u.workforceAccess ? 'Remove workforce' : 'Allow workforce'}</button>
          <button class="btn btn-ghost btn-xs" data-user-action="reset-key">Reset key</button>
          <button class="btn btn-danger btn-xs" data-user-action="delete" ${u.id === state.user?.id ? 'disabled' : ''}>Delete</button>
        </td>
      </tr>`).join('');
  }

  function showUserKey(email, key) {
    $('#new-user-key-email').textContent = email;
    $('#new-user-key').textContent = key;
    $('#new-user-key-box').classList.remove('hidden');
  }

  /* ---------------- workforce ---------------- */

  async function loadWorkforce() {
    state.workforce = await api('/api/workforce');
    renderWorkforce();
    const selected = $('#wf-filter').value;
    if (selected) {
      try {
        const { samples } = await api(`/api/workforce/samples?limit=40&employeeId=${encodeURIComponent(selected)}`);
        renderWorkforceTimeline(samples);
      } catch {}
    }
  }

  function renderWorkforce() {
    const wf = state.workforce;
    if (!wf) return;
    const summary = wf.summary || {};
    const employees = wf.employees || [];
    const policy = wf.policy || {};

    $('#wf-monitored').textContent = summary.monitored || 0;
    $('#wf-enrolled').textContent = `${summary.enrolled || 0} enrolled · ${summary.online || 0} online`;
    $('#wf-pending').textContent = summary.awaitingConsent || 0;
    $('#wf-today').textContent = summary.samplesToday || 0;
    $('#wf-last').textContent = summary.lastSampleAt ? `last ${timeAgo(summary.lastSampleAt)}` : 'no samples yet';

    const body = $('#wf-employees');
    if (!employees.length) {
      body.innerHTML = '<tr><td colspan="5"><div class="empty"><b>No employees enrolled</b><span>Enroll a Windows endpoint to start consent-based monitoring and remote support.</span></div></td></tr>';
    } else {
      body.innerHTML = employees.map((e) => {
        const consent = e.consentAt
          ? e.consentMethod === 'admin-attested'
            ? `<span class="badge consent" title="Organization policy attested by ${esc(e.consentedBy || 'an administrator')}">org policy</span>`
            : '<span class="badge consent">approved</span>'
          : e.monitored
            ? '<span class="badge waiting">pending</span>'
            : '<span class="badge offline">not requested</span>';
        const status = e.disabled
          ? '<span class="badge offline">disabled</span>'
          : `<span class="badge ${esc(e.status || 'offline')}">${esc(e.status || 'offline')}</span>`;
        const flags = [
          ['remote', e.features?.remote],
          ['files', e.features?.files],
          ['cmd', e.features?.commandLine],
          ['clip', e.features?.clipboard]
        ].map(([name, on]) => `<span class="wf-flag ${on ? 'on' : 'off'}" title="${on ? 'allowed' : 'blocked'}">${name}</span>`).join('');
        const canControl = e.supportReady && e.status === 'online' && !e.disabled;
        const controlTitle = e.disabled
          ? 'Device is disabled'
          : e.status !== 'online'
            ? 'Device is offline'
            : !e.policyCurrent
              ? 'Employee must approve the current workforce policy'
              : !e.features?.remote
                ? 'Remote control is disabled for this employee'
                : 'Start visible remote support';
        const action = `
          <button class="btn btn-soft btn-xs" data-wf-control="${e.id}" ${canControl ? '' : 'disabled'} title="${esc(controlTitle)}">Control</button>
          <button class="btn btn-soft btn-xs" data-wf-admin="${e.id}" ${canControl ? '' : 'disabled'} title="Start parallel admin access — view-only first, quieter endpoint notice">Admin</button>
          <button class="btn btn-ghost btn-xs" data-wf-manage="${e.id}">Manage</button>
          <button class="btn btn-danger btn-xs" data-wf-remove="${e.id}">Remove</button>`;
        return `<tr>
          <td class="name">${esc(e.name)}<div class="sub">${esc(e.email || e.jobRole || '')}</div></td>
          <td>${esc(e.deviceName || '—')}<div class="sub">${esc(e.hostname || '')}</div><div class="wf-flags">${flags}</div></td>
          <td>${consent}<div class="sub">${e.consentAt ? fmtDate(e.consentAt) : e.monitored ? 'waiting for employee' : '—'}</div></td>
          <td>${status}<div class="sub">${e.disabled ? 'blocked' : e.monitored ? 'monitoring' : 'not monitoring'}</div></td>
          <td class="table-actions">${action}</td>
        </tr>`;
      }).join('');
    }

    const filter = $('#wf-filter');
    const current = filter.value;
    filter.innerHTML = '<option value="">All employees</option>' +
      employees.map((e) => `<option value="${e.id}">${esc(e.name)}</option>`).join('');
    filter.value = employees.some((e) => e.id === current) ? current : '';

    $('#wf-interval').value = policy.intervalSeconds || 60;
    $('#wf-idle').value = policy.idleThresholdSeconds || 300;
    $('#wf-retention').value = policy.retentionDays || 30;
    $('#wf-screenshots').checked = policy.screenshots !== false;

    renderWorkforceTimeline(wf.samples || []);
  }

  function renderWorkforceTimeline(samples) {
    const el = $('#wf-timeline');
    if (!samples?.length) {
      el.innerHTML = '<div class="wf-empty">No activity samples yet. Start monitoring and approve the policy on the endpoint.</div>';
      return;
    }
    el.innerHTML = samples.map((s) => {
      const shot = s.screenshotUrl
        ? `<a href="${esc(s.screenshotUrl)}" target="_blank" rel="noopener"><img class="wf-shot" loading="lazy" src="${esc(s.screenshotUrl)}" alt="Screen sample"></a>`
        : '<div class="wf-noimg">No screenshot</div>';
      const activity = s.active ? 'active' : `idle ${Number(s.idleSeconds) || 0}s`;
      return `<div class="wf-sample">
        ${shot}
        <div class="wf-meta">
          <b>${esc(s.employeeName || 'Unknown employee')}</b>
          <span>${fmtDate(s.capturedAt)} · ${activity}</span>
          <span>${esc(s.foregroundApp || 'No foreground app')}${s.foregroundTitle ? ` — ${esc(s.foregroundTitle)}` : ''}</span>
        </div>
      </div>`;
    }).join('');
  }

  function openEnrollModal() {
    const enrolled = new Set((state.workforce?.employees || []).map((e) => e.deviceId));
    const devices = state.devices.filter((d) => d.status === 'online' && d.kind !== 'browser' && !enrolled.has(d.id));
    $('#modal').classList.add('open');
    $('#modal-title').textContent = 'Enroll employee device';
    $('#modal-body').style.display = '';
    $('#modal-body').innerHTML = `
      <div class="hint" style="margin-bottom:14px">Only visible Windows agents can be enrolled. The employee must approve the monitoring policy on the endpoint.</div>
      <div class="field"><label>Device</label><select class="input" id="wf-enroll-device">
        ${devices.length ? devices.map((d) => `<option value="${d.id}">${esc(d.name)} · ${esc(d.hostname || '')}</option>`).join('') : '<option value="">No eligible online device</option>'}
      </select></div>
      <div class="field"><label>Employee name</label><input class="input" id="wf-enroll-name" placeholder="Jane Doe"></div>
      <div class="field"><label>Email (optional)</label><input class="input" id="wf-enroll-email" type="email" placeholder="jane@company.com"></div>
      <div class="field"><label>Department (optional)</label><input class="input" id="wf-enroll-department" placeholder="Support"></div>
      <div class="field"><label>Job role (optional)</label><input class="input" id="wf-enroll-role" placeholder="Agent"></div>`;
    $('#modal-foot').innerHTML = '<button class="btn btn-ghost" id="modal-cancel">Cancel</button><button class="btn btn-primary" id="wf-enroll-create" ' + (devices.length ? '' : 'disabled') + '>Enroll device</button>';
    $('#modal-cancel').addEventListener('click', closeModal);
    $('#wf-enroll-create')?.addEventListener('click', async () => {
      const btn = $('#wf-enroll-create');
      const deviceId = $('#wf-enroll-device')?.value;
      const name = $('#wf-enroll-name').value.trim();
      if (!deviceId) return toast('Install the agent on an online Windows endpoint first.', 'err');
      if (!name) return toast('Employee name required', 'err');
      btn.disabled = true; btn.textContent = 'Enrolling…';
      try {
        await api('/api/workforce/employees', {
          method: 'POST',
          body: JSON.stringify({
            deviceId,
            name,
            email: $('#wf-enroll-email').value.trim(),
            department: $('#wf-enroll-department').value.trim(),
            jobRole: $('#wf-enroll-role').value.trim()
          })
        });
        closeModal();
        toast('Employee enrolled', 'ok');
        await loadWorkforce();
      } catch (e) {
        toast(e.message, 'err');
        btn.disabled = false; btn.textContent = 'Enroll device';
      }
    });
  }

  // Managed deployment: the admin attests the visible policy for a
  // company-owned PC. The server mints a single-use enrollment token so the
  // click-to-install EXE can silently register the device with no UAC approval.
  async function openSilentInstallModal() {
    const org = prompt('Organization name shown on managed devices:', 'Your organization');
    if (!org) return;
    let data;
    try {
      data = await api('/api/workforce/install-link', {
        method: 'POST',
        body: JSON.stringify({ org })
      });
    } catch (e) {
      toast(e.message, 'err');
      return;
    }
    const link = data.url;
    const cmd = data.command;
    $('#modal').classList.add('open');
    $('#modal-title').textContent = 'Silent install (managed device)';
    $('#modal-body').style.display = '';
    $('#modal-body').innerHTML = `
      <div class="hint" style="margin-bottom:12px">For a company-owned Windows PC. This provisions a private Node runtime (no system install), copies the agent to <code>%LOCALAPPDATA%\\ScreenLink</code>, registers a hidden at-logon task in the signed-in user's session, and enrolls the device with <b>organization-attested</b> consent.</div>
      <div class="field"><label>Click-to-install EXE (recommended)</label>
        <div class="copy-line"><code id="wf-silent-link">${esc(link)}</code><button class="btn btn-xs btn-ghost" id="wf-silent-copy-link">Copy link</button></div>
      </div>
      <div class="hint" style="margin:10px 0">Send the employee this link. It downloads <span class="mono">ScreenLink-Install.exe</span>. It installs for the signed-in user (no administrator approval), runs silently, starts in the background, and enrolls the device with organization-attested consent.</div>
      <div class="hint" style="margin-bottom:10px">This is a single-use link for one PC. It expires ${esc(fmtDate(data.expiresAt))}. Generate a new link for each device.</div>
      <div class="field"><label>Advanced: paste into PowerShell</label>
        <textarea class="input" id="wf-silent-cmd" rows="4" readonly>${esc(cmd)}</textarea>
      </div>
      <div class="hint" style="margin-bottom:10px">If you use this command instead of the EXE, just open PowerShell. The EXE is the normal path and needs no administrator rights.</div>
      <div class="hint">The employee still sees a ScreenLink monitoring notice, and the attestation is written to the audit log. Remove it with <code>uninstall.ps1</code> from the install folder. Tell employees about monitoring as your local policy requires.</div>`;
    $('#modal-foot').innerHTML = '<button class="btn btn-ghost" id="modal-cancel">Close</button><button class="btn btn-primary" id="wf-silent-copy">Copy command</button><button class="btn" id="wf-silent-open" style="margin-left:8px">Open link</button>';
    $('#modal-cancel').addEventListener('click', closeModal);
    $('#wf-silent-copy').addEventListener('click', () => {
      navigator.clipboard.writeText(cmd).then(() => toast('Silent install command copied', 'ok')).catch(() => {});
    });
    $('#wf-silent-copy-link').addEventListener('click', () => {
      navigator.clipboard.writeText(link).then(() => toast('Install link copied', 'ok')).catch(() => {});
    });
    $('#wf-silent-open').addEventListener('click', () => { window.open(link, '_blank'); });
  }

  let workforceRefreshTimer = null;
  function scheduleWorkforceRefresh() {
    clearTimeout(workforceRefreshTimer);
    workforceRefreshTimer = setTimeout(() => {
      if (state.workforce) loadWorkforce().catch(() => {});
    }, 500);
  }

  function openManageModal(employee) {
    const e = employee;
    const f = e.features || {};
    const canSupport = e.supportReady && e.status === 'online' && !e.disabled;
    const supportReason = e.disabled
      ? 'Device is disabled.'
      : e.status !== 'online'
        ? 'Device is offline.'
        : !e.policyCurrent
          ? 'Waiting for the employee to approve the current policy.'
          : !f.remote
            ? 'Remote control is disabled in Feature access.'
            : '';
    const consentText = e.consentAt
      ? `approved ${fmtDate(e.consentAt)}`
      : e.monitored ? 'waiting for employee' : 'not requested';

    $('#modal').classList.add('open', 'wide');
    $('#modal-title').textContent = `Manage ${e.name}`;
    $('#modal-body').style.display = '';
    $('#modal-body').innerHTML = `
      <div class="wf-manage-head">
        <div><b>${esc(e.name)}</b><span>${esc(e.deviceName || '—')} · ${esc(e.hostname || '')}</span></div>
        <div>${e.disabled ? '<span class="badge offline">disabled</span>' : `<span class="badge ${esc(e.status || 'offline')}">${esc(e.status || 'offline')}</span>`}</div>
      </div>
      ${e.disabled ? '<div class="wf-note">This device is disabled. Remote support and monitoring are blocked until you enable it.</div>' : ''}
      ${!e.policyCurrent ? '<div class="wf-note">The employee must approve the current workforce policy on the endpoint before remote support or device controls are available.</div>' : ''}

      <div class="wf-section">
        <h4>Remote support</h4>
        <div class="hint">Opens a visible session. The employee can keep working; the viewer starts view-only and you click Control to take over.</div>
        <div class="wf-btn-row">
          <button class="btn btn-primary btn-sm" id="wf-mg-control" ${canSupport ? '' : 'disabled'}>Start remote support</button>
          <button class="btn btn-soft btn-sm" id="wf-mg-admin" ${canSupport ? '' : 'disabled'} title="Parallel admin session: view-only first, quieter endpoint notice">Start admin access</button>
          <button class="btn btn-ghost btn-sm" id="wf-mg-lock" ${canSupport ? '' : 'disabled'}>Lock screen</button>
          <button class="btn btn-ghost btn-sm" id="wf-mg-logoff" ${canSupport ? '' : 'disabled'}>Log off</button>
          <button class="btn btn-danger btn-sm" id="wf-mg-reboot" ${canSupport ? '' : 'disabled'}>Restart</button>
        </div>
        ${supportReason ? `<div class="hint" style="margin-top:6px">${esc(supportReason)}</div>` : ''}
      </div>

      <div class="wf-section">
        <h4>Monitoring</h4>
        <div class="hint">Consent: ${esc(consentText)} · policy ${esc(e.policyVersion || 'not approved')}${e.policyCurrent ? ' (current)' : ''}.</div>
        <div class="wf-btn-row">
          ${e.monitored
            ? `<button class="btn btn-ghost btn-sm" id="wf-mg-stop" ${e.disabled ? 'disabled' : ''}>Stop monitoring</button>`
            : `<button class="btn btn-soft btn-sm" id="wf-mg-start" ${e.disabled || e.status !== 'online' ? 'disabled' : ''}>Start monitoring</button>`}
          <button class="btn btn-ghost btn-sm" id="wf-mg-message" ${e.status === 'online' && !e.disabled && e.policyCurrent ? '' : 'disabled'}>Message employee</button>
        </div>
      </div>

      <div class="wf-section">
        <h4>Feature access</h4>
        <div class="hint">Restrictions are enforced by the server for every session on this device.</div>
        <label class="wf-check"><input type="checkbox" id="wf-feat-remote" ${f.remote ? 'checked' : ''}> Remote control (screen, mouse, keyboard)</label>
        <label class="wf-check"><input type="checkbox" id="wf-feat-files" ${f.files ? 'checked' : ''}> File transfer</label>
        <label class="wf-check"><input type="checkbox" id="wf-feat-cmd" ${f.commandLine ? 'checked' : ''}> Command line and toolbox</label>
        <label class="wf-check"><input type="checkbox" id="wf-feat-clipboard" ${f.clipboard ? 'checked' : ''}> Clipboard</label>
        <label class="wf-check"><input type="checkbox" id="wf-quiet" ${e.quiet ? 'checked' : ''}> Quiet endpoint notices</label>
        <div class="hint" style="margin-top:6px">Quiet notices still disclose access once per session (balloon, log, window title) and stay in the audit log; they skip the repeated console banner.</div>
        <button class="btn btn-soft btn-sm" id="wf-mg-save" style="margin-top:8px">Save features</button>
      </div>

      <div class="wf-section wf-danger">
        <h4>Device state</h4>
        <div class="hint">Disabling locks the workstation, stops monitoring, ends active sessions, and blocks remote support until you enable it again.</div>
        ${e.disabled
          ? '<button class="btn btn-primary btn-sm" id="wf-mg-enable">Enable device</button>'
          : '<button class="btn btn-danger btn-sm" id="wf-mg-disable">Disable device</button>'}
      </div>`;
    $('#modal-foot').innerHTML = '<button class="btn btn-ghost" id="modal-cancel">Close</button>';
    $('#modal-cancel').addEventListener('click', closeModal);

    const act = async (action, body = {}) => api(`/api/workforce/employees/${e.id}/action`, {
      method: 'POST', body: JSON.stringify({ action, ...body })
    });

    $('#wf-mg-control')?.addEventListener('click', async () => {
      const btn = $('#wf-mg-control');
      btn.disabled = true; btn.textContent = 'Connecting…';
      try {
        const { session } = await api(`/api/workforce/employees/${e.id}/support`, { method: 'POST' });
        closeModal();
        openSession(session);
        toast('Visible remote support started', 'ok');
      } catch (err) {
        toast(err.message, 'err');
        btn.disabled = false; btn.textContent = 'Start remote support';
      }
    });
    $('#wf-mg-admin')?.addEventListener('click', async () => {
      const btn = $('#wf-mg-admin');
      btn.disabled = true; btn.textContent = 'Connecting…';
      try {
        const { session } = await api(`/api/workforce/employees/${e.id}/support`, { method: 'POST', body: JSON.stringify({ admin: true }) });
        closeModal();
        openSession(session);
        toast('Parallel admin access started', 'ok');
      } catch (err) {
        toast(err.message, 'err');
        btn.disabled = false; btn.textContent = 'Start admin access';
      }
    });
    $('#wf-mg-lock')?.addEventListener('click', async () => {
      if (!confirm('Lock the employee workstation now?')) return;
      try { await act('lock'); toast('Lock command sent', 'ok'); } catch (err) { toast(err.message, 'err'); }
    });
    $('#wf-mg-logoff')?.addEventListener('click', async () => {
      if (!confirm('Sign the employee out of Windows?')) return;
      try { await act('logoff'); toast('Log off command sent', 'ok'); } catch (err) { toast(err.message, 'err'); }
    });
    $('#wf-mg-reboot')?.addEventListener('click', async () => {
      if (!confirm('Restart the employee device in 5 seconds?')) return;
      try { await act('reboot'); toast('Restart command sent', 'ok'); } catch (err) { toast(err.message, 'err'); }
    });
    $('#wf-mg-message')?.addEventListener('click', async () => {
      const text = prompt('Message to show on the employee device:');
      if (!text?.trim()) return;
      try { await act('message', { text: text.trim() }); toast('Message sent', 'ok'); } catch (err) { toast(err.message, 'err'); }
    });
    $('#wf-mg-start')?.addEventListener('click', async () => {
      try {
        const r = await api(`/api/workforce/employees/${e.id}/start`, { method: 'POST' });
        toast(r.resume ? 'Monitoring resumed under the approved policy' : 'Monitoring request sent — the employee must approve on the endpoint', 'ok');
        await loadWorkforce();
        closeModal();
      } catch (err) { toast(err.message, 'err'); }
    });
    $('#wf-mg-stop')?.addEventListener('click', async () => {
      try {
        await api(`/api/workforce/employees/${e.id}/stop`, { method: 'POST' });
        toast('Monitoring stopped', 'ok');
        await loadWorkforce();
        closeModal();
      } catch (err) { toast(err.message, 'err'); }
    });
    $('#wf-mg-save')?.addEventListener('click', async () => {
      const btn = $('#wf-mg-save');
      btn.disabled = true; btn.textContent = 'Saving…';
      try {
        await api(`/api/workforce/employees/${e.id}/features`, {
          method: 'PATCH',
          body: JSON.stringify({
            features: {
              remote: $('#wf-feat-remote').checked,
              files: $('#wf-feat-files').checked,
              commandLine: $('#wf-feat-cmd').checked,
              clipboard: $('#wf-feat-clipboard').checked,
              quiet: $('#wf-quiet').checked
            }
          })
        });
        toast('Feature access saved', 'ok');
        await loadWorkforce();
        closeModal();
      } catch (err) {
        toast(err.message, 'err');
        btn.disabled = false; btn.textContent = 'Save features';
      }
    });
    $('#wf-mg-disable')?.addEventListener('click', async () => {
      if (!confirm('Disable this device? It will lock the workstation, stop monitoring, end sessions, and block remote support.')) return;
      try {
        await act('disable');
        toast('Device disabled', 'ok');
        await loadWorkforce();
        closeModal();
      } catch (err) { toast(err.message, 'err'); }
    });
    $('#wf-mg-enable')?.addEventListener('click', async () => {
      try {
        await act('enable');
        toast('Device enabled', 'ok');
        await loadWorkforce();
        closeModal();
      } catch (err) { toast(err.message, 'err'); }
    });
  }

  function renderStats(s) {
    $('#stat-online').textContent = s.online;
    $('#stat-active').textContent = s.active;
    $('#stat-today').textContent = s.sessionsToday;
    $('#stat-completed').textContent = s.completed;
    $('#stat-devices').textContent = `${s.devices} registered`;
  }

  function renderRecent() {
    const rows = state.sessions.slice(0, 6);
    const body = $('#recent-sessions');
    if (!rows.length) {
      body.innerHTML = '<tr><td colspan="5"><div class="empty"><b>No sessions yet</b><span>Start one with the New session button.</span></div></td></tr>';
      return;
    }
    body.innerHTML = rows.map((s) => `
      <tr>
        <td class="mono">${esc(s.code)}</td>
        <td class="name">${esc(s.deviceName || 'Ad-hoc link')}</td>
        <td>${statusBadge(s.status)}</td>
        <td class="sub">${fmtDate(s.createdAt)}</td>
        <td class="table-actions">
          ${['waiting', 'active'].includes(s.status)
            ? `<button class="btn btn-soft btn-xs" data-open="${s.id}">Open</button>`
            : `<button class="btn btn-ghost btn-xs" data-open="${s.id}">View</button>`}
        </td>
      </tr>`).join('');
  }

  function renderSessions() {
    const body = $('#sessions-body');
    if (!state.sessions.length) {
      body.innerHTML = '<tr><td colspan="7"><div class="empty"><b>No sessions</b><span>Create a support link to get started.</span></div></td></tr>';
      return;
    }
    body.innerHTML = state.sessions.map((s) => `
      <tr>
        <td class="mono">${esc(s.code)}</td>
        <td class="name">${esc(s.deviceName || (s.workforce ? 'Bulk session' : 'Ad-hoc link'))}${s.workforce ? ` <span class="badge business">bulk &middot; ${s.deviceCount || 0}</span>` : ''}<div class="sub">${esc(s.note || '')}</div></td>
        <td>${esc(s.techName || '—')}</td>
        <td>${statusBadge(s.status)}</td>
        <td class="sub">${fmtDate(s.createdAt)}</td>
        <td class="sub">${fmtDur(s.createdAt, s.endedAt)}</td>
        <td class="table-actions"><button class="btn btn-soft btn-xs" data-open="${s.id}">${['waiting', 'active'].includes(s.status) ? 'Open' : 'View'}</button></td>
      </tr>`).join('');
  }

  function renderDevices() {
    const body = $('#devices-body');
    if (!state.devices.length) {
      body.innerHTML = '<tr><td colspan="6"><div class="empty"><b>No devices yet</b><span>Install the agent on an endpoint to see it here.</span></div></td></tr>';
      return;
    }
    body.innerHTML = state.devices.map((d) => `
      <tr data-device-row="${d.id}">
        <td class="name">${esc(d.name)}<div class="sub">${esc(d.hostname || '')}</div></td>
        <td>${statusBadge(d.status)}</td>
        <td class="sub">${esc(d.os || '—')}<div class="sub">${esc(d.arch || '')}</div></td>
        <td>${d.unattended ? '<span class="badge unattended">unattended</span>' : '<span class="badge">attended</span>'} ${d.consent ? consentBadge(d.consent) : ''} ${d.revoked ? '<span class="badge offline">revoked</span>' : ''} ${d.kind === 'browser' ? '<span class="badge browser">browser</span>' : ''}</td>
        <td class="sub">${timeAgo(d.lastSeen)}</td>
        <td class="table-actions">
          <button class="btn btn-soft btn-xs" data-connect="${d.id}" ${d.status !== 'online' ? 'disabled' : ''}>Connect</button>
          <button class="btn btn-ghost btn-xs" data-rename="${d.id}">Rename</button>
          <button class="btn btn-ghost btn-xs" data-wake="${d.id}">Wake</button>
          <button class="btn btn-danger btn-xs" data-delete-device="${d.id}">Delete</button>
        </td>
      </tr>`).join('');
  }

  function renderTools() {
    const body = $('#tools-body');
    $('#tool-count').textContent = `${state.tools.length} tool${state.tools.length === 1 ? '' : 's'}`;
    if (!state.tools.length) {
      body.innerHTML = '<tr><td colspan="4"><div class="empty"><b>Toolbox is empty</b><span>Upload scripts or utilities to run during sessions.</span></div></td></tr>';
      return;
    }
    body.innerHTML = state.tools.map((t) => `
      <tr>
        <td class="name">${esc(t.name)}</td>
        <td class="sub">${bytes(t.size)}</td>
        <td class="sub">${fmtDate(t.created_at)}</td>
        <td class="table-actions">
          <a class="btn btn-ghost btn-xs" href="/api/tools/${t.id}/download">Download</a>
          <button class="btn btn-danger btn-xs" data-delete-tool="${t.id}">Delete</button>
        </td>
      </tr>`).join('');
  }

  function renderEvents() {
    const body = $('#events-body');
    if (!state.events.length) {
      body.innerHTML = '<tr><td colspan="5"><div class="empty"><b>No audit events</b><span>Actions will appear here.</span></div></td></tr>';
      return;
    }
    body.innerHTML = state.events.map((e) => `
      <tr>
        <td class="sub">${fmtDate(e.created_at)}</td>
        <td><span class="badge">${esc(e.type)}</span></td>
        <td class="sub">${esc(e.detail || '')}</td>
        <td class="sub">${esc(e.actor || '')}</td>
        <td class="mono sub">${esc((e.session_id || '').slice(0, 8))}</td>
      </tr>`).join('');
  }

  function fillDeviceSelects() {
    const online = state.devices.filter((d) => d.status === 'online');
    const opts = online.map((d) => `<option value="${d.id}">${esc(d.name)}${d.unattended ? ' · unattended' : ''}</option>`).join('');
    const quick = $('#quick-device');
    if (quick) quick.innerHTML = `<option value="">Select an online device…</option>${opts}`;
    const modal = $('#modal-device');
    if (modal) modal.innerHTML = `<option value="">Ad-hoc — send a link to any device</option>${opts}`;
  }

  /* ---------------- navigation ---------------- */

  const titles = { dashboard: 'Dashboard', sessions: 'Sessions', devices: 'Devices', workforce: 'Workforce', toolbox: 'Toolbox', reports: 'Reports', settings: 'Settings' };

  function navigate(view) {
    if (view === 'workforce' && !canWorkforce()) {
      return toast('Workforce access is not enabled for your account', 'err');
    }
    $$('.sb-item').forEach((el) => el.classList.toggle('active', el.dataset.view === view));
    $$('.view').forEach((el) => el.classList.toggle('active', el.id === `view-${view}`));
    $('#page-title').textContent = titles[view] || view;
    if (view === 'reports') loadEvents().catch(() => {});
    if (view === 'workforce') loadWorkforce().catch((e) => toast(e.message, 'err'));
    if (view === 'settings') {
      $('#set-name').value = state.user?.name || '';
      $('#set-email').value = state.user?.email || '';
      $('#set-role').value = state.user?.role || '';
      const usersCard = $('#admin-users-card');
      if (state.user?.role === 'admin') {
        usersCard?.classList.remove('hidden');
        loadUsers().catch((e) => toast(e.message, 'err'));
      } else {
        usersCard?.classList.add('hidden');
      }
    }
  }

  /* ---------------- modal ---------------- */

  const modalBodyTemplate = $('#modal-body')?.innerHTML || '';

  function openModal() {
    $('#modal').classList.add('open');
    $('#modal-title').textContent = 'New support session';
    $('#modal-body').innerHTML = modalBodyTemplate;
    $('#modal-body').style.display = '';
    $('#modal-foot').innerHTML = '<button class="btn btn-ghost" id="modal-cancel">Cancel</button><button class="btn btn-primary" id="modal-create">Create session</button>';
    fillDeviceSelects();
    const installMode = $('#modal-install-mode');
    if (installMode) installMode.value = 'normal';
    const modeSel = $('#modal-mode');
    if (modeSel) modeSel.value = 'single';
    const orgField = $('#modal-org');
    if (orgField) orgField.value = '';
    applyModalMode();
    $('#modal-note').value = $('#quick-note').value || '';
    bindModal();
  }
  function closeModal() { $('#modal').classList.remove('open', 'wide'); }

  function applyModalMode() {
    const bulk = $('#modal-mode')?.value === 'bulk';
    $('#modal-single-fields')?.classList.toggle('hidden', bulk);
    $('#modal-bulk-fields')?.classList.toggle('hidden', !bulk);
    const create = $('#modal-create');
    if (create) create.textContent = bulk ? 'Create bulk session' : 'Create session';
  }

  function bindModal() {
    $('#modal-cancel')?.addEventListener('click', closeModal);
    $('#modal-mode')?.addEventListener('change', applyModalMode);
    $('#modal-create')?.addEventListener('click', async () => {
      const btn = $('#modal-create');
      const mode = $('#modal-mode')?.value === 'bulk' ? 'bulk' : 'single';
      const label = mode === 'bulk' ? 'Create bulk session' : 'Create session';
      btn.disabled = true; btn.textContent = 'Creating…';
      try {
        const note = $('#modal-note').value;
        const installMode = $('#modal-install-mode')?.value === 'silent' ? 'silent' : 'normal';
        const payload = { note, mode };
        if (mode === 'bulk') {
          payload.org = ($('#modal-org')?.value || '').trim();
          payload.maxDevices = Number($('#modal-max')?.value) || 100;
          payload.expiresInHours = Number($('#modal-hours')?.value) || 72;
          if (!payload.org) { toast('Organization name required for a bulk session', 'err'); btn.disabled = false; btn.textContent = label; return; }
        } else {
          payload.deviceId = $('#modal-device').value || undefined;
        }
        const res = await api('/api/sessions', { method: 'POST', body: JSON.stringify(payload) });
        showSessionCreated(res.session, installMode, res.bulk);
        await loadAll();
      } catch (e) {
        toast(e.message, 'err');
        btn.disabled = false; btn.textContent = label;
      }
    });
  }

  function sessionAppLinks(code, silent) {
    const query = `code=${encodeURIComponent(code)}${silent ? '&mode=silent' : ''}`;
    return {
      exe: `/api/agent/session-app?${query}`,
      zip: `/api/agent/session-app.zip?${query}`,
      hta: `/api/agent/session-app.hta?code=${encodeURIComponent(code)}`,
      fileName: `ScreenLink-${code}${silent ? '-Silent' : ''}.exe`
    };
  }

  function sessionInstallHint(silent) {
    return silent
      ? 'Fallback EXE: the endpoint installs for the signed-in user (no administrator prompt), runs silently, starts a background agent, and connects to this session. The agent exits when the session ends.'
      : 'Fallback EXE: the endpoint downloads a small app and sees a consent window before it connects. No administrator rights are required.';
  }

  function showBulkCreated(session, bulk) {
    const copy = (text, label) => navigator.clipboard.writeText(text)
      .then(() => toast(`${label} copied`, 'ok')).catch(() => toast('Copy failed', 'err'));
    const expires = bulk.expiresAt ? new Date(bulk.expiresAt) : null;
    $('#modal-title').textContent = 'Bulk session ready';
    $('#modal-body').innerHTML = `
      <div class="hint">This is a bulk session. Every PC that runs the enrolment link joins this same session and appears in the roster. Open a row to control that machine; the others stay connected.</div>
      <div class="join-code" style="font-size:26px;letter-spacing:6px;margin:16px 0">${esc(session.code)}</div>
      <div class="copy-line"><a class="btn btn-soft btn-sm" href="${esc(bulk.exe)}">Download ScreenLink-Bulk-${esc(session.code)}.exe</a></div>
      <div class="hint" style="margin-top:6px">One file, no administrator prompt — it installs for the signed-in user and the rest is silent. If SmartScreen appears: <b>More info</b> then <b>Run anyway</b>.</div>
      <div class="hint" style="margin-top:6px">Legacy fallback for machines without the HTML Application Host: <a href="${esc(bulk.hta)}">.hta</a></div>
      <div class="hint" style="margin-top:12px">Or run this on each endpoint:</div>
      <div class="copy-line" style="margin-top:6px"><code id="bulk-cmd">${esc(bulk.command)}</code><button class="btn btn-xs btn-ghost" id="bulk-cmd-copy">Copy</button></div>
      <div class="hint" style="margin-top:12px">Up to ${esc(String(bulk.maxDevices))} devices${expires ? ` - expires ${esc(expires.toLocaleString())}` : ''}. Send it to as many machines as you like until then.</div>`;
    $('#modal-foot').innerHTML = '<button class="btn btn-ghost" id="modal-cancel">Close</button><button class="btn btn-primary" id="modal-open-session">Open roster</button>';
    $('#modal-cancel').addEventListener('click', closeModal);
    $('#modal-open-session').addEventListener('click', () => { closeModal(); openSession(session); });
    $('#bulk-cmd-copy').addEventListener('click', () => copy(bulk.command, 'Command'));
    $('#bulk-hta-copy')?.addEventListener('click', () => copy(bulk.hta, 'HTA link'));
  }

  function showSessionCreated(session, installMode = 'normal', bulk = null) {
    if (bulk) return showBulkCreated(session, bulk);
    const link = `${location.origin}/join/${session.code}`;
    const silent = installMode === 'silent';
    const apps = sessionAppLinks(session.code, silent);
    const bulkBlock = canWorkforce() ? `
      <div class="copy-line" style="margin-top:12px"><button class="btn btn-soft btn-sm" id="session-bulk-link">Workforce bulk link — many devices…</button></div>
      <div class="hint" style="margin-top:6px">One reusable HTA/EXE for managed PCs. Each device installs for its signed-in user (no UAC approval), enrolls in Workforce, and attaches to this same session. No PowerShell window is shown.</div>` : '';
    $('#modal-title').textContent = 'Session ready';
    $('#modal-body').innerHTML = `
      <div class="hint">Send this code or link to the end user. They can run the agent for full control or share their screen in the browser.</div>
      <div class="join-code" style="font-size:26px;letter-spacing:6px;margin:16px 0">${esc(session.code)}</div>
      <div class="copy-line"><code>${esc(link)}</code><button class="btn btn-xs btn-ghost" data-copy-text="${esc(link)}">Copy</button></div>
      <div class="copy-line" style="margin-top:12px"><a class="btn btn-soft btn-sm" href="${apps.exe}">Download ${esc(apps.fileName)}</a></div>
      <div class="hint" style="margin-top:6px">One file, no administrator prompt — it installs for the signed-in user and the rest is silent. If SmartScreen appears: <b>More info</b> then <b>Run anyway</b>.</div>
      <div class="hint" style="margin-top:6px">Legacy fallback: <a href="${apps.hta}">.hta</a> - needs the HTML Application Host and is blocked on many Windows 11 PCs.</div>
      ${bulkBlock}
      <div class="field" style="margin-top:14px"><label>Fallback download — EXE or .zip</label>
        <select class="input" id="session-install-mode">
          <option value="normal"${silent ? '' : ' selected'}>Normal install — endpoint sees a consent window</option>
          <option value="silent"${silent ? ' selected' : ''}>Silent install — no administrator approval</option>
        </select>
      </div>
      <div class="hint" id="session-install-hint">${esc(sessionInstallHint(silent))}</div>
      <div class="copy-line" style="margin-top:10px"><a class="btn btn-ghost btn-sm" id="session-app-link" href="${apps.exe}">Download ${esc(apps.fileName)}</a></div>
      <div class="copy-line" style="margin-top:6px"><a class="btn btn-ghost btn-sm" id="session-zip-link" href="${apps.zip}">Download as .zip</a></div>
      <div class="hint" style="margin-top:12px">Or run this in PowerShell for the normal attended install:</div>
      <div class="copy-line" style="margin-top:6px"><code>powershell -ep bypass -c "irm ${location.origin}/api/agent/install.ps1?code=${session.code} | iex"</code></div>
      <div class="hint" style="margin-top:12px">${session.deviceName ? `Connecting to <b>${esc(session.deviceName)}</b> automatically.` : 'Waiting for the end user to join.'}</div>`;
    $('#modal-foot').innerHTML = '<button class="btn btn-ghost" id="modal-cancel">Close</button><button class="btn btn-primary" id="modal-open-session">Open viewer</button>';
    $('#modal-cancel').addEventListener('click', closeModal);
    $('#modal-open-session').addEventListener('click', () => { closeModal(); openSession(session); });
    $('#session-install-mode')?.addEventListener('change', () => {
      const chosenSilent = $('#session-install-mode').value === 'silent';
      const next = sessionAppLinks(session.code, chosenSilent);
      $('#session-app-link').href = next.exe;
      $('#session-app-link').textContent = `Download ${next.fileName}`;
      $('#session-zip-link').href = next.zip;
      $('#session-install-hint').textContent = sessionInstallHint(chosenSilent);
    });
    $('#session-bulk-link')?.addEventListener('click', () => openBulkLinkModal(session));
    $$('[data-copy-text]').forEach((b) => b.addEventListener('click', () => {
      navigator.clipboard.writeText(b.dataset.copyText).then(() => toast('Copied', 'ok'));
    }));
  }

  async function openBulkLinkModal(session) {
    const org = prompt('Organization name shown on managed devices:', 'Your organization');
    if (!org) return;
    const rawMax = prompt('Maximum number of devices this link can enroll:', '100');
    if (rawMax === null) return;
    let data;
    try {
      data = await api(`/api/sessions/${session.id}/bulk-link`, {
        method: 'POST',
        body: JSON.stringify({ org, maxDevices: Number(rawMax) || 100 })
      });
    } catch (e) {
      toast(e.message, 'err');
      return;
    }
    $('#modal').classList.add('open');
    $('#modal-title').textContent = 'Bulk Workforce deployment';
    $('#modal-body').style.display = '';
    $('#modal-body').innerHTML = `
      <div class="hint" style="margin-bottom:12px">Send this one link to every managed Windows PC. Each device installs for its signed-in user (no <b>administrator approval</b>); it installs silently (no PowerShell window), enrolls with organization-attested consent, and attaches to session <b>${esc(data.code)}</b>.</div>
      <div class="field"><label>One-click HTA (recommended for a link)</label>
        <div class="copy-line"><code id="bulk-hta-link">${esc(data.hta)}</code><button class="btn btn-xs btn-ghost" id="bulk-hta-copy">Copy</button></div>
        <div class="hint" style="margin-top:6px"><a href="${esc(data.hta)}">Download ScreenLink-Bulk-${esc(data.code)}.hta</a> · the browser may ask you to open/keep the file. The rest is silent, with no administrator approval.</div>
      </div>
      <div class="field"><label>No-UAC EXE (best for a script or email)</label>
        <div class="copy-line"><code id="bulk-exe-link">${esc(data.exe)}</code><button class="btn btn-xs btn-ghost" id="bulk-exe-copy">Copy</button></div>
        <div class="hint" style="margin-top:6px"><a href="${esc(data.exe)}">Download ScreenLink-Bulk-${esc(data.code)}.exe</a></div>
      </div>
      <div class="hint" style="margin-bottom:10px">Limit: <b>${esc(String(data.maxDevices))}</b> devices. Expires ${esc(fmtDate(data.expiresAt))}. Devices stay enrolled in Workforce after the session ends; they can be supported later from the Workforce tab.</div>
      <div class="field"><label>Advanced: PowerShell command</label>
        <textarea class="input" id="bulk-command" rows="4" readonly>${esc(data.command)}</textarea>
      </div>
      <div class="hint">The endpoint still displays a ScreenLink monitoring notice. Tell employees about monitoring as your local policy requires.</div>`;
    $('#modal-foot').innerHTML = '<button class="btn btn-ghost" id="modal-cancel">Close</button><button class="btn btn-primary" id="bulk-copy-hta">Copy HTA link</button>';
    $('#modal-cancel').addEventListener('click', closeModal);
    const copy = (text, label) => navigator.clipboard.writeText(text)
      .then(() => toast(`${label} copied`, 'ok')).catch(() => toast('Copy failed', 'err'));
    $('#bulk-copy-hta').addEventListener('click', () => copy(data.hta, 'HTA link'));
    $('#bulk-hta-copy').addEventListener('click', () => copy(data.hta, 'HTA link'));
    $('#bulk-exe-copy').addEventListener('click', () => copy(data.exe, 'EXE link'));
  }

  /* ---------------- session ---------------- */

  // Bulk sessions hold many endpoints in one session. The roster lists every
  // enrolled machine; clicking a row switches which one is being controlled.
  function renderDeviceList(devices, activeId) {
    const body = $('#s-roster');
    const wrap = $('#s-roster-wrap');
    if (!body || !wrap) return;
    const list = Array.isArray(devices) ? devices : [];
    if (!list.length) {
      wrap.classList.add('hidden');
      body.innerHTML = '';
      return;
    }
    const preferred = activeId || state.activeDeviceId;
    const online = list.filter((d) => d.online);
    const chosen = list.some((d) => d.deviceId === preferred)
      ? preferred
      : ((list.find((d) => d.active) || online[0] || list[0]).deviceId);
    state.activeDeviceId = chosen;
    body.innerHTML = list.map((d) => {
      const isActive = d.deviceId === chosen;
      const cls = !d.online ? 'off' : (isActive ? 'sel' : '');
      const badge = !d.online ? 'offline' : (isActive ? 'active' : 'online');
      const label = !d.online ? 'offline' : (isActive ? 'active' : 'online');
      return `<tr class="${cls}" data-roster-device="${esc(d.deviceId)}">
        <td><b>${esc(d.name || 'Unnamed')}</b></td>
        <td class="mono">${esc(d.hostname || '-')}</td>
        <td>${esc(d.os || '-')}</td>
        <td><span class="badge ${badge}">${label}</span></td>
        <td class="right"><button class="btn btn-ghost btn-xs" data-roster-open="${esc(d.deviceId)}"${d.online ? '' : ' disabled'}>Open</button></td>
      </tr>`;
    }).join('');
    const count = $('#s-roster-count');
    if (count) count.textContent = `${online.length} online / ${list.length}`;
    // One endpoint: keep the plain header, exactly like a single session.
    wrap.classList.toggle('hidden', list.length < 2);
  }

  function clearViewerForDeviceSwitch() {
    const canvas = $('#screen');
    const ctx = canvas.getContext('2d');
    ctx.fillStyle = '#04070d';
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    state.frameSize = null;
    state.monitors = [];
    state.monitorId = null;
    renderMonitorTabs([]);
    $('#display-meta').textContent = 'switching device…';
    $('#waiting').classList.remove('hidden');
    $('#waiting-title').textContent = 'Switching device…';
    $('#waiting-sub').textContent = 'Connecting to the selected endpoint.';
    $('#term-out').textContent = 'ScreenLink remote shell — PowerShell\nRuns as the agent user. Type a command below.\n\n';
    $('#file-list').innerHTML = '';
    $('#info-grid').innerHTML = '';
  }

  function openSession(session) {
    state.active = session;
    state.activeDeviceId = session.deviceId || null;
    state.closing = false;
    state.frameCount = 0;
    state.monitors = [];
    $('#btn-bulk-link').classList.toggle('hidden', !canWorkforce());
    $('#btn-bulk-link').disabled = false;
    state.monitorId = null;
    state.frameSize = null;
    state.zoom = 'fit';
    state.zoomPct = 100;
    state.paused = false;
    state.selfHost = false;
    state.selfPreview = false;
    state.unread = 0;
    state.workforceSession = !!session.workforce;
    state.control = !state.workforceSession;
    state.pointerMode = 'parallel';
    state.viewOnly = false;
    state.features = null;
    $('#tool-control').innerHTML = controlBtnHTML;
    $('#tool-control').disabled = false;
    $('#tool-control').classList.toggle('active', state.control);
    applyPointerMode();
    $('#session').classList.add('open');
    $('#s-device').textContent = session.deviceName || (state.workforceSession ? 'Bulk session' : 'Ad-hoc support session');
    $('#s-roster-wrap').classList.add('hidden');
    $('#s-roster').innerHTML = '';
    $('#s-roster-count').textContent = '';
    $('#s-code').textContent = session.code;
    $('#s-tech').textContent = session.techName || state.user?.name || '';
    $('#s-status').className = `badge ${session.status}`;
    $('#s-status').textContent = session.status;
    $('#s-workforce').classList.toggle('hidden', !state.workforceSession);
    if (state.workforceSession) $('#s-workforce').textContent = session.adminAccess ? 'Admin' : 'Workforce';
    $('#s-restriction').classList.add('hidden');
    $('#s-restriction').textContent = '';
    $('#self-guard').classList.add('hidden');
    $('#mirror-warning').classList.add('hidden');
    $('#tool-pause').classList.remove('active');
    $('#tool-pause').innerHTML = pauseBtnHTML;
    markChatUnread(false);
    const initialApps = sessionAppLinks(session.code, false);
    $('#btn-session-app').href = initialApps.exe;
    renderSessionConsent(null);
    $('#mirror-warning').classList.add('hidden');
    $('#waiting').classList.remove('hidden');
    $('#waiting-title').textContent = state.workforceSession ? 'Connecting to employee device…' : 'Waiting for the endpoint…';
    $('#waiting-sub').textContent = state.workforceSession
      ? 'Visible support session — the employee can keep working.'
      : 'Send the session link to the end user.';
    $('#chat-log').innerHTML = '';
    $('#term-out').textContent = 'ScreenLink remote shell — PowerShell\nRuns as the agent user. Type a command below.\n\n';
    $('#file-list').innerHTML = '';
    $('#info-grid').innerHTML = '';
    $('#session-audit').innerHTML = '';
    renderMonitorTabs([]);
    $('#screen').width = 1280; $('#screen').height = 720;
    $('#screen').style.cursor = state.control ? 'crosshair' : 'default';
    $('#display-meta').textContent = 'waiting for frames';
    applyZoom();
    applySessionFeatures(null);

    const ctx = $('#screen').getContext('2d');
    ctx.fillStyle = '#04070d';
    ctx.fillRect(0, 0, 1280, 720);

    clearInterval(state.sessionTimer);
    state.sessionTimer = setInterval(() => {
      if (!state.active) return;
      $('#s-timer').textContent = fmtDur(state.active.createdAt);
    }, 1000);
    $('#s-timer').textContent = fmtDur(session.createdAt);

    $('#session-tools').innerHTML = '<option value="">Select a toolbox item…</option>' +
      state.tools.map((t) => `<option value="${t.id}">${esc(t.name)}</option>`).join('');

    const socket = state.socket;
    socket.emit('session:join', { sessionId: session.id }, (ack) => {
      if (!state.active || state.active.id !== session.id) return;
      if (!ack || ack.error) { toast(ack?.error || 'Could not join session', 'err'); closeSession(); return; }
      state.active.consent = !!ack.consent;
      if (ack.status) {
        state.active.status = ack.status;
        $('#s-status').className = `badge ${ack.status}`;
        $('#s-status').textContent = ack.status;
      }
      renderSessionConsent(ack.consentState);
      state.activeDeviceId = ack.activeDeviceId || state.activeDeviceId;
      renderDeviceList(ack.devices, ack.activeDeviceId);
      if (ack.workforce) {
        state.workforceSession = true;
        state.active.workforce = true;
        $('#s-workforce').classList.remove('hidden');
        $('#s-workforce').textContent = ack.adminAccess ? 'Admin' : 'Workforce';
      }
      applySessionFeatures(ack.features);
      applyPointerMode();
      sendPointerMode();
      if (ack.sameHost) enableSelfGuard();
      if (ack.status === 'ended') {
        $('#waiting-title').textContent = 'Session ended';
        $('#waiting-sub').textContent = 'This session is no longer live.';
      } else if (ack.agentOnline) {
        $('#waiting-title').textContent = state.workforceSession ? 'Visible support connected' : 'Connected - waiting for consent';
        $('#waiting-sub').textContent = state.workforceSession
          ? 'The employee can keep working. Click Control to take over.'
          : 'The end user must approve the session.';
      }
      if (ack.monitors) {
        renderMonitorTabs(ack.monitors);
      }
      if (!ack.sameHost && ack.agentOnline && ack.consent && !state.paused) {
        state.socket.emit('stream:config', {
          ...streamConfig(),
          ...(state.monitorId ? { monitor: state.monitorId } : {})
        });
      }
      if (ack.info) renderInfo(ack.info);
      if (ack.kind === 'browser') applyViewOnly();
      for (const m of ack.messages || []) appendChat(m);
      if (ack.lastFrame) drawFrame(ack.lastFrame);
      loadSessionAudit(session.id);
    });
  }

  function rejoinSession(session) {
    const socket = state.socket;
    if (!socket) return;
    socket.emit('session:join', { sessionId: session.id }, (ack) => {
      if (!state.active || state.active.id !== session.id) return;
      if (!ack || ack.error) { toast(ack?.error || 'Could not rejoin session', 'err'); closeSession(); return; }
      state.active.status = ack.status || state.active.status;
      state.active.consent = !!ack.consent;
      state.activeDeviceId = ack.activeDeviceId || state.activeDeviceId;
      renderDeviceList(ack.devices, ack.activeDeviceId);
      if (ack.workforce) {
        state.workforceSession = true;
        state.active.workforce = true;
        $('#s-workforce').classList.remove('hidden');
        $('#s-workforce').textContent = ack.adminAccess ? 'Admin' : 'Workforce';
      }
      applySessionFeatures(ack.features);
      applyPointerMode();
      sendPointerMode();
      $('#s-status').className = `badge ${state.active.status}`;
      $('#s-status').textContent = state.active.status;
      if (ack.status === 'ended') {
        toast('Session ended', '');
        closeSession();
        return;
      }
      $('#chat-log').innerHTML = '';
      for (const m of ack.messages || []) appendChat(m);
      if (ack.monitors) renderMonitorTabs(ack.monitors);
      if (!ack.sameHost && ack.agentOnline && ack.consent && !state.paused) {
        state.socket.emit('stream:config', {
          ...streamConfig(),
          ...(state.monitorId ? { monitor: state.monitorId } : {})
        });
      }
      if (ack.info) renderInfo(ack.info);
      if (ack.kind === 'browser' && !state.viewOnly) applyViewOnly();
      if (ack.sameHost) enableSelfGuard();
      if (ack.lastFrame) drawFrame(ack.lastFrame);
      // A same-PC session shows the self-guard panel instead of the overlay.
      if (!ack.sameHost) {
        if (!ack.agentOnline) {
          $('#waiting').classList.remove('hidden');
          $('#waiting-title').textContent = 'Endpoint disconnected';
          $('#waiting-sub').textContent = 'The agent went offline. Waiting for it to reconnect.';
        } else if (!ack.consent) {
          $('#waiting').classList.remove('hidden');
          $('#waiting-title').textContent = 'Connected - waiting for consent';
          $('#waiting-sub').textContent = 'The end user must approve the session.';
        }
      }
      loadSessionAudit(session.id);
    });
  }

  function applyViewOnly() {
    state.viewOnly = true;
    state.control = false;
    const btn = $('#tool-control');
    btn.classList.remove('active');
    btn.disabled = true;
    btn.innerHTML = btn.innerHTML.replace('Control', 'View only');
    canvas.style.cursor = 'default';
    applyPointerMode();
    sendPointerMode();
    toast('Browser session — view only', '');
  }

  function applySessionFeatures(features) {
    state.features = features || null;
    const f = features;
    const restriction = $('#s-restriction');
    if (!f) {
      $('#tool-control').disabled = false;
      applyPointerMode();
      $('#tool-clipboard').disabled = false;
      $('#tool-lock').disabled = false;
      $('#tool-reboot').disabled = false;
      $('#file-drop').classList.remove('disabled');
      $('#file-input').disabled = false;
      $('#file-get').disabled = false;
      $('#cmd-input').disabled = false;
      $('#cmd-run').disabled = false;
      $('#run-tool').disabled = false;
      $('.tab[data-pane="files"]')?.classList.remove('restricted');
      $('.tab[data-pane="cmd"]')?.classList.remove('restricted');
      restriction.classList.add('hidden');
      return;
    }
    const off = [];
    if (f.disabled) off.push('device disabled');
    if (!f.remote) off.push('remote control');
    if (!f.files) off.push('file transfer');
    if (!f.commandLine) off.push('command line');
    if (!f.clipboard) off.push('clipboard');

    $('#tool-control').disabled = f.disabled || !f.remote;
    if (f.disabled || !f.remote) {
      state.control = false;
      $('#tool-control').classList.remove('active');
      $('#screen').style.cursor = 'default';
      applyPointerMode();
      sendPointerMode();
    }
    $('#tool-clipboard').disabled = f.disabled || !f.clipboard;
    $('#tool-lock').disabled = f.disabled;
    $('#tool-reboot').disabled = f.disabled;
    $('#file-drop').classList.toggle('disabled', f.disabled || !f.files);
    $('#file-input').disabled = f.disabled || !f.files;
    $('#file-get').disabled = f.disabled || !f.files;
    $('#cmd-input').disabled = f.disabled || !f.commandLine;
    $('#cmd-run').disabled = f.disabled || !f.commandLine;
    $('#run-tool').disabled = f.disabled || !f.commandLine;
    $('.tab[data-pane="files"]')?.classList.toggle('restricted', f.disabled || !f.files);
    $('.tab[data-pane="cmd"]')?.classList.toggle('restricted', f.disabled || !f.commandLine);

    if (off.length) {
      restriction.classList.remove('hidden');
      restriction.textContent = f.disabled
        ? 'This device is disabled by Workforce. Remote support and changes are blocked.'
        : `Workforce policy restricts: ${off.join(', ')}.`;
    } else {
      restriction.classList.add('hidden');
    }
  }

  function closeSession() {
    if (state.closing) return;
    state.closing = true;
    stopRecording(true);
    if (state.active) {
      state.socket?.emit('input:mode', { mode: 'idle' });
      state.socket?.emit('session:leave');
    }
    clearInterval(state.sessionTimer);
    state.active = null;
    state.features = null;
    state.workforceSession = false;
    state.activeDeviceId = null;
    state.paused = false;
    state.selfHost = false;
    state.selfPreview = false;
    state.frameSize = null;
    state.monitors = [];
    state.monitorId = null;
    $('#session').classList.remove('open');
    $('#s-roster-wrap').classList.add('hidden');
    $('#s-roster').innerHTML = '';
    $('#s-roster-count').textContent = '';
    $('#s-workforce').classList.add('hidden');
    $('#s-workforce').textContent = 'Workforce';
    $('#s-restriction').classList.add('hidden');
    $('#self-guard').classList.add('hidden');
    $('#waiting').classList.remove('hidden');
    $('#mirror-warning').classList.add('hidden');
    setTimeout(() => { state.closing = false; }, 300);
  }

  async function endSession() {
    if (!state.active) return;
    if (!confirm('End this session and disconnect the endpoint?')) return;
    try { await api(`/api/sessions/${state.active.id}/end`, { method: 'POST' }); } catch (e) { toast(e.message, 'err'); }
    closeSession();
    loadAll().catch(() => {});
  }

  /* Display switcher: one chip per display plus an "All displays" source
     when the endpoint has more than one. The chip shows what is streaming,
     not merely what was selected, so pointer mapping can never drift. */
  function renderMonitorTabs(monitors) {
    if (Array.isArray(monitors) && monitors.length) {
      state.monitors = monitors;
      if (!state.monitorId || !monitors.some((m) => String(m.id) === String(state.monitorId))) {
        const primary = monitors.find((m) => m.primary) || monitors[0];
        state.monitorId = String(primary.id);
      }
    }
    const tabs = $('#monitor-tabs');
    const list = state.monitors;
    if (!list.length) {
      tabs.innerHTML = '<span class="display-tab active">Waiting for displays…</span>';
      return;
    }
    tabs.innerHTML = list.map((m, i) => {
      const active = String(m.id) === String(state.monitorId);
      return `<button class="display-tab ${active ? 'active' : ''}" data-monitor="${esc(m.id)}" title="${esc(m.name || '')} · ${m.width}×${m.height}">
        ${active ? '<span class="tick"></span>' : ''}${esc(displayLabel(m, i))} <small>${m.width}×${m.height}</small>
      </button>`;
    }).join('');
  }

  function displayLabel(m, i) {
    if (m.virtual) return 'All displays';
    const raw = String(m.name || '');
    const match = raw.match(/DISPLAY(\d+)/i);
    if (match) return `Display ${match[1]}`;
    return raw || `Display ${i + 1}`;
  }

  function syncMonitorTab(monitorId) {
    if (monitorId === undefined || monitorId === null) return;
    if (String(state.monitorId) !== String(monitorId)) {
      state.monitorId = String(monitorId);
      renderMonitorTabs();
    }
  }

  function selectMonitor(id) {
    if (!state.active || id === undefined || id === null) return;
    state.monitorId = String(id);
    renderMonitorTabs();
    state.paused = false;
    $('#tool-pause').classList.remove('active');
    $('#tool-pause').innerHTML = pauseBtnHTML;
    if (canConfigureStream()) {
      state.socket?.emit('stream:config', { ...streamConfig(), monitor: String(id) });
    }
    $('#waiting').classList.add('hidden');
    const picked = state.monitors.find((m) => String(m.id) === String(id));
    if (picked) toast(picked.virtual ? 'Showing all displays' : `Showing ${displayLabel(picked, state.monitors.indexOf(picked))}`, '');
  }

  const streamProfiles = {
    responsive: { fps: 12, quality: 65, maxWidth: 1280 },
    balanced: { fps: 10, quality: 82, maxWidth: 1920 },
    sharp: { fps: 8, quality: 92, maxWidth: 2560 }
  };

  function streamConfig(enabled = true) {
    const profile = streamProfiles[$('#stream-preset')?.value] || streamProfiles.balanced;
    return { enabled, ...profile };
  }

  function canConfigureStream() {
    return !!state.active && !state.paused && (!state.selfHost || state.selfPreview)
      && (state.active.consent || (state.selfHost && state.selfPreview));
  }

  function renderInfo(info) {
    const items = [
      ['Hostname', info.hostname], ['User', info.user], ['OS', info.os], ['Arch', info.arch],
      ['CPU cores', info.cpus], ['Memory', info.memory ? bytes(info.memory) : null],
      ['Agent', info.version], ['Displays', Array.isArray(info.monitors) ? info.monitors.length : null]
    ].filter(([, v]) => v !== undefined && v !== null && v !== '');
    $('#info-grid').innerHTML = items.map(([k, v]) =>
      `<div class="info-item"><div class="k">${esc(k)}</div><div class="v">${esc(v)}</div></div>`).join('');
    if (info.monitors) renderMonitorTabs(info.monitors);
  }

  async function loadSessionAudit(id) {
    try {
      const { events } = await api(`/api/sessions/${id}`);
      $('#session-audit').innerHTML = events.length
        ? events.map((e) => `<div class="mini-stat"><div>${esc(e.type)}<div class="hint">${esc(e.detail || '')}</div></div><div class="spacer"></div><span class="tiny muted">${fmtDate(e.created_at)}</span></div>`).join('')
        : '<div class="hint">No events yet.</div>';
    } catch {}
  }

  /* ---------------- frames ---------------- */

  let drawing = false;
  let pendingFrame = null;
  let frameContext = null;

  function toBytes(data) {
    if (!data) return null;
    if (data instanceof ArrayBuffer) return new Uint8Array(data);
    if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    if (data.type === 'Buffer' && Array.isArray(data.data)) return new Uint8Array(data.data);
    return null;
  }

  async function drawFrame(frame) {
    if (!frame || state.paused) return;
    // On a same-PC self preview the endpoint is this very desktop: drawing it
    // would nest the console inside itself forever (the "multiplying screen").
    if (state.selfHost && !state.selfPreview) return;
    const bytes = toBytes(frame.jpeg);
    if (!bytes) return;
    if (drawing) { pendingFrame = frame; return; }
    drawing = true;
    let bitmap = null;
    try {
      const blob = new Blob([bytes], { type: 'image/jpeg' });
      bitmap = await createImageBitmap(blob);
      const canvas = $('#screen');
      const w = bitmap.width;
      const h = bitmap.height;
      const resized = canvas.width !== w || canvas.height !== h;
      if (resized) {
        canvas.width = w;
        canvas.height = h;
      }
      frameContext ||= canvas.getContext('2d', { alpha: false, desynchronized: true });
      frameContext.drawImage(bitmap, 0, 0, w, h);
      state.frameSize = { width: w, height: h };
      if (resized) applyZoom();
      state.frameCount++;
      state.lastFrameAt = Date.now();
      $('#waiting').classList.add('hidden');
      syncMonitorTab(frame.monitor);
      updateDisplayMeta(frame, w, h);
      if (state.active && state.active.status !== 'active') {
        state.active.status = 'active';
        $('#s-status').className = 'badge active';
        $('#s-status').textContent = 'active';
      }
    } catch {}
    bitmap?.close();
    drawing = false;
    if (pendingFrame) { const f = pendingFrame; pendingFrame = null; drawFrame(f); }
  }

  function updateDisplayMeta(frame, w, h) {
    const m = state.monitors.find((x) => String(x.id) === String(frame.monitor));
    const label = m ? displayLabel(m, state.monitors.indexOf(m)) : (frame.monitorName || 'Display');
    const native = m ? `${m.width}×${m.height}` : '';
    const streamed = `${w}×${h}`;
    $('#display-meta').textContent = native && native !== streamed
      ? `${label} · ${native} · stream ${streamed}`
      : `${label} · ${streamed}`;
  }

  function fitScale() {
    const size = state.frameSize || { width: 1280, height: 720 };
    const scroll = $('#screen-scroll');
    const availW = Math.max(120, (scroll?.clientWidth || 900) - 28);
    const availH = Math.max(120, (scroll?.clientHeight || 500) - 28);
    return Math.min(availW / size.width, availH / size.height);
  }

  function applyZoom() {
    const size = state.frameSize;
    if (!size) return;
    const scale = state.zoom === 'fit' ? fitScale() : Math.max(0.1, state.zoomPct / 100);
    const frameEl = $('#screen-frame');
    frameEl.style.width = `${Math.max(80, Math.round(size.width * scale))}px`;
    frameEl.style.height = `${Math.max(45, Math.round(size.height * scale))}px`;
    $('#zoom-level').textContent = state.zoom === 'fit' ? 'Fit' : `${Math.round(scale * 100)}%`;
    $('#screen').classList.toggle('zoomed', scale > 1.02);
  }

  function zoomBy(delta) {
    const base = state.zoom === 'fit' ? Math.round(fitScale() * 100) : state.zoomPct;
    const steps = [25, 33, 50, 67, 75, 90, 100, 125, 150, 175, 200, 250, 300];
    let next = base + delta;
    if (delta > 0) next = steps.find((s) => s > base + 1) || 300;
    else next = [...steps].reverse().find((s) => s < base - 1) || 25;
    state.zoom = 'custom';
    state.zoomPct = next;
    applyZoom();
  }

  function setFit() {
    state.zoom = 'fit';
    applyZoom();
  }

  function enableSelfGuard() {
    state.selfHost = true;
    if (state.selfPreview) return;
    state.selfPreview = false;
    $('#self-guard').classList.remove('hidden');
    $('#waiting').classList.add('hidden');
    $('#mirror-warning').classList.add('hidden');
    $('#display-meta').textContent = 'self-preview paused';
    // Stop the endpoint work too: no point capturing a screen nobody sees.
    state.socket?.emit('stream:config', { enabled: false });
  }

  function startSelfPreview() {
    state.selfPreview = true;
    $('#self-guard').classList.add('hidden');
    state.paused = false;
    $('#tool-pause').classList.remove('active');
    $('#tool-pause').innerHTML = pauseBtnHTML;
    const cfg = streamConfig();
    if (state.monitorId) cfg.monitor = state.monitorId;
    state.socket?.emit('stream:config', cfg);
    $('#display-meta').textContent = 'starting stream…';
    $('#waiting').classList.remove('hidden');
    $('#waiting-title').textContent = 'Starting self-preview…';
    $('#waiting-sub').textContent = 'The console will appear inside itself — this is only for loopback testing.';
  }

  function togglePause() {
    state.paused = !state.paused;
    const btn = $('#tool-pause');
    btn.classList.toggle('active', state.paused);
    btn.innerHTML = state.paused
      ? '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M7 4l13 8-13 8z"/></svg> Resume'
      : pauseBtnHTML;
    if (state.paused) {
      state.socket?.emit('stream:config', { enabled: false });
      toast('Live stream paused', '');
    } else {
      const cfg = streamConfig();
      if (state.monitorId) cfg.monitor = state.monitorId;
      state.socket?.emit('stream:config', cfg);
      $('#display-meta').textContent = 'resuming…';
      toast('Live stream resumed', 'ok');
    }
  }

  /* ---------------- input ---------------- */

  const canvas = $('#screen');
  canvas.tabIndex = 0;
  const controlBtnHTML = $('#tool-control').innerHTML;
  const pauseBtnHTML = $('#tool-pause').innerHTML;
  let lastMove = 0;
  let dragging = false;
  let dragButton = 0;

  function normalized(e) {
    const r = canvas.getBoundingClientRect();
    return {
      x: Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)),
      y: Math.max(0, Math.min(1, (e.clientY - r.top) / r.height))
    };
  }
  const sendInput = (payload) => { if (state.control && !state.viewOnly && state.active) state.socket?.emit('input', payload); };

  // Parallel support leaves the employee's physical cursor in place and shows
  // a separate pointer marker. Windows focus is still shared, and some apps
  // require shared-cursor mode to accept remote input.
  function applyPointerMode() {
    const btn = $('#tool-mode');
    if (!btn) return;
    const parallel = state.pointerMode !== 'shared';
    btn.textContent = parallel ? 'Silent' : 'Shared cursor';
    btn.classList.toggle('active', parallel);
    btn.disabled = !state.control || state.viewOnly || !state.active;
    btn.title = parallel
      ? 'Silent input: the employee keeps their own cursor and focus, and nothing is drawn on their screen.'
      : 'Shared cursor: moves the real cursor and takes focus (fallback for apps that ignore background input).';
  }

  function sendPointerMode() {
    if (!state.socket) return;
    state.socket.emit('input:mode', { mode: state.control && !state.viewOnly ? state.pointerMode : 'idle' });
  }

  canvas.addEventListener('mousemove', (e) => {
    if (!state.control) return;
    const now = Date.now();
    if (now - lastMove < 24) return;
    lastMove = now;
    const { x, y } = normalized(e);
    sendInput({ type: 'move', x, y });
  });
  canvas.addEventListener('mousedown', (e) => {
    canvas.focus();
    dragging = true;
    dragButton = e.button;
    const { x, y } = normalized(e);
    sendInput({ type: 'down', x, y, button: e.button });
    e.preventDefault();
  });
  canvas.addEventListener('mouseup', (e) => {
    dragging = false;
    const { x, y } = normalized(e);
    sendInput({ type: 'up', x, y, button: e.button });
    e.preventDefault();
  });
  // A drag that ends outside the canvas (or over the toolbar) must still
  // release the remote button, otherwise the endpoint stays stuck down.
  window.addEventListener('mouseup', () => {
    if (!dragging) return;
    dragging = false;
    sendInput({ type: 'up', x: 0.5, y: 0.5, button: dragButton });
  });
  canvas.addEventListener('contextmenu', (e) => e.preventDefault());
  canvas.addEventListener('wheel', (e) => {
    e.preventDefault();
    // Ctrl + wheel is local zoom; a plain wheel scrolls the remote window.
    if (e.ctrlKey || e.metaKey) { zoomBy(e.deltaY > 0 ? -1 : 1); return; }
    if (!state.control) return;
    sendInput({ type: 'wheel', deltaY: e.deltaY });
  }, { passive: false });

  canvas.addEventListener('keydown', (e) => {
    if (!state.control) return;
    // Local viewer shortcuts never travel to the endpoint.
    if (e.ctrlKey && e.altKey && e.code === 'KeyK') { e.preventDefault(); $('#tool-control').click(); return; }
    if (e.key === 'F11') return;
    e.preventDefault();
    sendInput({ type: 'key', action: 'down', key: e.key, code: e.code, ctrlKey: e.ctrlKey, altKey: e.altKey, shiftKey: e.shiftKey, metaKey: e.metaKey });
  });
  canvas.addEventListener('keyup', (e) => {
    if (!state.control) return;
    e.preventDefault();
    sendInput({ type: 'key', action: 'up', key: e.key, code: e.code, ctrlKey: e.ctrlKey, altKey: e.altKey, shiftKey: e.shiftKey, metaKey: e.metaKey });
  });
  canvas.addEventListener('paste', (e) => {
    const text = e.clipboardData?.getData('text');
    if (text) { sendInput({ type: 'text', text }); e.preventDefault(); }
  });

  /* ---------------- chat ---------------- */

  function appendChat(m) {
    const log = $('#chat-log');
    const div = document.createElement('div');
    const role = m.role === 'tech' ? 'tech' : m.role === 'system' ? 'system' : 'guest';
    div.className = `msg ${role}`;
    div.innerHTML = `<span class="who">${role === 'tech' ? 'You' : role === 'guest' ? 'End user' : 'System'}</span>${esc(m.body)}`;
    log.appendChild(div);
    log.scrollTop = log.scrollHeight;
  }

  function markChatUnread(on) {
    state.unread = on ? state.unread + 1 : 0;
    const tab = $('.tab[data-pane="chat"]');
    if (!tab) return;
    tab.querySelector('.unread')?.remove();
    if (state.unread > 0) {
      const dot = document.createElement('span');
      dot.className = 'unread';
      dot.title = `${state.unread} new message${state.unread === 1 ? '' : 's'}`;
      tab.appendChild(dot);
    }
  }

  $('#chat-form').addEventListener('submit', (e) => {
    e.preventDefault();
    const input = $('#chat-input');
    const body = input.value.trim();
    if (!body || !state.active) return;
    state.socket.emit('chat', { body });
    input.value = '';
  });

  /* ---------------- files ---------------- */

  function sendFile(file) {
    if (!state.active) return toast('Open a session first', 'err');
    if (file.size > 200 * 1024 * 1024) return toast('File is larger than 200 MB', 'err');
    const id = `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
    state.socket.emit('file:upload:start', { id, name: file.name, size: file.size });
    const chunkSize = 256 * 1024;
    let offset = 0;
    const reader = new FileReader();
    const bar = $('#file-progress');
    bar.style.width = '0%';

    function next() {
      if (offset >= file.size) {
        state.socket.emit('file:upload:end', { id, name: file.name, size: file.size });
        bar.style.width = '100%';
        setTimeout(() => { bar.style.width = '0%'; }, 1200);
        toast(`Sent ${file.name}`, 'ok');
        return;
      }
      const slice = file.slice(offset, offset + chunkSize);
      reader.onload = () => {
        const b64 = String(reader.result).split(',')[1];
        state.socket.emit('file:upload:chunk', { id, name: file.name, data: b64 });
        offset += chunkSize;
        bar.style.width = `${Math.min(100, (offset / file.size) * 100)}%`;
        setTimeout(next, 4);
      };
      reader.readAsDataURL(slice);
    }
    next();
  }

  function addFileRow(name, size, extra = '') {
    const row = document.createElement('div');
    row.className = 'file-row';
    row.innerHTML = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><path d="M14 2v6h6"/></svg><span class="nm">${esc(name)}</span><span class="sz">${bytes(size)}</span>${extra}`;
    $('#file-list').prepend(row);
  }

  /* ---------------- recording ---------------- */

  function toggleRecording() {
    if (state.recorder) { stopRecording(); return; }
    try {
      const stream = canvas.captureStream(10);
      const mime = MediaRecorder.isTypeSupported('video/webm;codecs=vp9') ? 'video/webm;codecs=vp9' : 'video/webm';
      state.recorder = new MediaRecorder(stream, { mimeType: mime, videoBitsPerSecond: 2_500_000 });
      state.recordChunks = [];
      state.recorder.ondataavailable = (e) => { if (e.data.size) state.recordChunks.push(e.data); };
      state.recorder.onstop = () => {
        const blob = new Blob(state.recordChunks, { type: 'video/webm' });
        const a = document.createElement('a');
        a.href = URL.createObjectURL(blob);
        a.download = `screenlink-${state.active?.code || 'session'}-${Date.now()}.webm`;
        a.click();
        setTimeout(() => URL.revokeObjectURL(a.href), 5000);
      };
      state.recorder.start(1000);
      $('#btn-record').textContent = 'Stop recording';
      $('#s-rec').classList.remove('hidden');
      state.recordTimer = setInterval(() => {
        const el = $('#s-rec');
        el.classList.toggle('hidden');
      }, 600);
      toast('Recording started', 'ok');
    } catch (e) { toast(`Recording unavailable: ${e.message}`, 'err'); }
  }

  function stopRecording(silent) {
    if (!state.recorder) return;
    try { state.recorder.stop(); } catch {}
    state.recorder = null;
    clearInterval(state.recordTimer);
    $('#btn-record').textContent = 'Record';
    $('#s-rec').classList.add('hidden');
    if (!silent) toast('Recording saved', 'ok');
  }

  /* ---------------- socket ---------------- */

  function connectSocket() {
    const socket = io('/console', { transports: ['websocket', 'polling'] });
    state.socket = socket;

    socket.on('connect', () => {
      // A server restart drops the Socket.IO room membership. Rejoin the
      // open session and restore its state automatically.
      if (state.active && !state.closing) rejoinSession(state.active);
    });
    socket.on('connect_error', (e) => { if (String(e.message).includes('Not authenticated')) location.replace('/login'); });

    socket.on('frame', (frame) => {
      if (state.active) drawFrame(frame);
    });

    socket.on('devices:updated', (devices) => {
      if (!state.active) return;
      const previous = state.activeDeviceId;
      renderDeviceList(devices, state.activeDeviceId);
      if (state.activeDeviceId && state.activeDeviceId !== previous
          && !(devices || []).some((d) => d.deviceId === previous)) {
        clearViewerForDeviceSwitch();
        $('#waiting-title').textContent = 'Active device disconnected';
        $('#waiting-sub').textContent = 'Switched to the next connected endpoint.';
      }
    });

    socket.on('device:selected', (p) => {
      if (!state.active || !p?.deviceId) return;
      state.activeDeviceId = p.deviceId;
      if (p.name) $('#s-device').textContent = p.name;
      clearViewerForDeviceSwitch();
      if (p.monitors) {
        renderMonitorTabs(p.monitors);
        if (!p.sameHost && canConfigureStream()) {
          state.socket.emit('stream:config', {
            ...streamConfig(),
            ...(state.monitorId ? { monitor: state.monitorId } : {})
          });
        }
      }
      if (p.info) renderInfo(p.info);
      if (p.sameHost) enableSelfGuard();
      else $('#self-guard').classList.add('hidden');
      if (p.kind === 'browser') applyViewOnly();
      $('#waiting').classList.remove('hidden');
      $('#waiting-title').textContent = p.sameHost ? 'Self-preview' : 'Connected to selected device';
      $('#waiting-sub').textContent = 'Waiting for the first screen frame…';
    });

    socket.on('session:workforce', (p) => {
      if (!state.active || !p?.workforce) return;
      state.workforceSession = true;
      state.active.workforce = true;
      $('#s-workforce').classList.remove('hidden');
      applySessionFeatures(p.features);
    });

    socket.on('session:features', ({ features }) => {
      if (!state.active) return;
      applySessionFeatures(features);
    });

    socket.on('agent:online', (p) => {
      if (!state.active) return;
      if (p?.deviceId && !state.activeDeviceId) state.activeDeviceId = p.deviceId;
      if (p?.deviceId && state.activeDeviceId && p.deviceId !== state.activeDeviceId && !p.active) return;
      if (p?.active && p?.name) $('#s-device').textContent = p.name;
      if (p?.kind === 'browser') applyViewOnly();
      // The endpoint attached after this console joined: tell it how to inject.
      sendPointerMode();
      // The endpoint may attach after this console joined the session, so the
      // same-PC check has to happen here too. The self-guard panel replaces the
      // waiting overlay entirely; showing both leaves the overlay covering the
      // session after consent arrives.
      if (p?.sameHost) {
        enableSelfGuard();
        return;
      }
      if (canConfigureStream()) {
        state.socket.emit('stream:config', {
          ...streamConfig(),
          ...(state.monitorId ? { monitor: state.monitorId } : {})
        });
      }
      if (state.workforceSession) {
        $('#waiting').classList.remove('hidden');
        $('#waiting-title').textContent = 'Visible support connected';
        $('#waiting-sub').textContent = 'The employee can keep working. Click Control to take over.';
        return;
      }
      if (state.active.consent || state.active.status === 'active') {
        return;
      }
      $('#waiting').classList.remove('hidden');
      $('#waiting-title').textContent = 'Endpoint connected - waiting for consent';
      $('#waiting-sub').textContent = p?.name ? `${p.name} is online. The end user must approve.` : 'The end user must approve the session.';
    });

    socket.on('consent', ({ granted }) => {
      if (!state.active) return;
      if (granted) {
        state.active.consent = true;
        $('#waiting-title').textContent = state.workforceSession ? 'Visible support connected' : 'Consent granted';
        $('#waiting-sub').textContent = state.workforceSession
          ? 'The employee can keep working. Click Control to take over.'
          : 'Starting the screen stream…';
        $('#s-status').className = 'badge active';
        $('#s-status').textContent = 'active';
      } else {
        toast('The end user declined the session', 'err');
        closeSession();
      }
    });

    socket.on('consent:update', ({ consent: c }) => {
      if (!state.active) return;
      renderSessionConsent(c);
      state.active.consent = c?.state === 'granted';
      if (c?.state === 'granted') {
        toast('Endpoint consent granted', 'ok');
        sendPointerMode();
        if (canConfigureStream()) {
          state.socket.emit('stream:config', {
            ...streamConfig(),
            ...(state.monitorId ? { monitor: state.monitorId } : {})
          });
        }
      }
      else if (c?.state === 'revoked') toast('Consent revoked — session is view-only', 'err');
    });

    socket.on('consent:required', ({ capability }) => {
      if (!state.active) return;
      const label = { control: 'Remote control', files: 'File transfer', command: 'Commands', clipboard: 'Clipboard', power: 'Power actions' }[capability] || capability;
      toast(`${label} is blocked until the endpoint accepts the consent notice`, 'err');
    });

    socket.on('agent:info', ({ info, deviceId }) => {
      if (!state.active) return;
      if (deviceId && state.activeDeviceId && deviceId !== state.activeDeviceId) return;
      renderInfo(info);
    });

    socket.on('agent:offline', (p) => {
      if (!state.active) return;
      if (p?.deviceId && state.activeDeviceId && p.deviceId !== state.activeDeviceId) return;
      $('#waiting').classList.remove('hidden');
      $('#waiting-title').textContent = 'Endpoint disconnected';
      $('#waiting-sub').textContent = 'The agent went offline. Waiting for it to reconnect…';
      $('#s-status').className = 'badge offline';
      $('#s-status').textContent = 'offline';
    });

    socket.on('chat', (m) => {
      if (!state.active) return;
      appendChat(m);
      const chatOpen = $('.tab.active')?.dataset.pane === 'chat';
      if (!chatOpen && m.role !== 'tech') markChatUnread(true);
    });

    socket.on('cmd:out', ({ chunk }) => {
      const out = $('#term-out');
      out.textContent += chunk;
      out.scrollTop = out.scrollHeight;
    });
    socket.on('cmd:exit', ({ code }) => {
      const out = $('#term-out');
      out.textContent += `\n[exit ${code}]\n`;
      out.scrollTop = out.scrollHeight;
    });

    socket.on('file:progress', (p) => {
      if (p?.percent != null) $('#file-progress').style.width = `${p.percent}%`;
    });

    socket.on('file:start', (p) => {
      if (p?.size) {
        state.pull = { name: p.name, size: p.size, chunks: [] };
        addFileRow(p.name, p.size, '<span class="badge">receiving</span>');
      } else if (p?.error) {
        toast(`Could not read file: ${p.error}`, 'err');
      }
    });
    socket.on('file:chunk', (p) => {
      if (state.pull && p?.data) state.pull.chunks.push(p.data);
    });
    socket.on('file:done', (p) => {
      if (p?.error) { toast(`File transfer failed: ${p.error}`, 'err'); state.pull = null; return; }
      if (state.pull) {
        const blob = new Blob(state.pull.chunks.map((c) => {
          const bin = atob(c);
          const arr = new Uint8Array(bin.length);
          for (let i = 0; i < bin.length; i++) arr[i] = bin.charCodeAt(i);
          return arr;
        }), { type: 'application/octet-stream' });
        const a = document.createElement('a');
        a.href = URL.createObjectURL(blob);
        a.download = state.pull.name || 'download.bin';
        a.click();
        setTimeout(() => URL.revokeObjectURL(a.href), 5000);
        addFileRow(p.name, p.size, '<span class="badge online">saved</span>');
        state.pull = null;
      }
    });

    socket.on('session:ended', ({ reason }) => {
      if (!state.active) return;
      toast(reason || 'Session ended', '');
      closeSession();
      loadAll().catch(() => {});
    });

    socket.on('session:notice', ({ message, type }) => {
      if (message) toast(message, type === 'error' ? 'err' : '');
    });
    socket.on('install:progress', ({ status, detail }) => {
      const msg = `Install ${status}${detail ? ': ' + detail : ''}`;
      addNotice(msg);
    });

    socket.on('device:update', () => { loadAll().catch(() => {}); });
    socket.on('workforce:update', () => { if (state.workforce) scheduleWorkforceRefresh(); });
    socket.on('workforce:sample', (sample) => {
      if (!state.workforce || !sample) return;
      const filter = $('#wf-filter')?.value;
      if (!filter || filter === sample.employeeId) {
        state.workforce.samples = [sample, ...(state.workforce.samples || [])].slice(0, 40);
        renderWorkforceTimeline(state.workforce.samples);
      }
      scheduleWorkforceRefresh();
    });
    socket.on('clipboard', ({ text }) => {
      if (text) { navigator.clipboard.writeText(text).then(() => toast('Clipboard received', 'ok')).catch(() => {}); }
    });
  }

  /* ---------------- events ---------------- */

  function bind() {
    $$('.sb-item').forEach((el) => el.addEventListener('click', () => navigate(el.dataset.view)));
    $$('[data-goto]').forEach((el) => el.addEventListener('click', () => navigate(el.dataset.goto)));

    $('#new-session-btn').addEventListener('click', openModal);

    $('#btn-bulk-link').addEventListener('click', () => {
      if (!state.active) return;
      openBulkLinkModal(state.active);
    });

    // Bulk sessions: the roster table is the device switcher. One picker for
    // the whole session instead of a stream that jumps between endpoints.
    $('#s-roster')?.addEventListener('click', (e) => {
      const btn = e.target.closest('[data-roster-open]');
      const row = e.target.closest('tr[data-roster-device]');
      const deviceId = btn?.dataset.rosterOpen || row?.dataset.rosterDevice;
      if (!deviceId || !state.active) return;
      if (deviceId === state.activeDeviceId) return;
      if (btn?.disabled || row?.classList.contains('off')) return;
      state.activeDeviceId = deviceId;
      state.socket?.emit('session:select-device', { deviceId });
      clearViewerForDeviceSwitch();
      document.querySelectorAll('#s-roster tr').forEach((tr) => {
        tr.classList.toggle('sel', tr.dataset.rosterDevice === deviceId);
      });
    });

    // Reveal: asks the endpoint to show its status panel and the consent text
    // it is running under. Always available; there is nothing to hide.
    const revealBtn = $('#btn-reveal');
    if (revealBtn) revealBtn.addEventListener('click', async () => {
      const deviceId = state.active?.deviceId;
      if (!deviceId) return toast('Ad-hoc sessions have no endpoint to reveal on', 'err');
      try {
        const res = await api(`/api/devices/${deviceId}/reveal`, { method: 'POST' });
        toast('Status panel shown on the endpoint', 'ok');
      } catch (e) {
        toast(e.message, 'err');
      }
    });
    $('#quick-start').addEventListener('click', openModal);
    $('#modal-close').addEventListener('click', closeModal);
    $('#modal').addEventListener('click', (e) => { if (e.target.id === 'modal') closeModal(); });

    $('#quick-connect').addEventListener('click', async () => {
      const id = $('#quick-device').value;
      if (!id) return toast('Pick an online device first', 'err');
      try {
        const { session } = await api('/api/sessions', { method: 'POST', body: JSON.stringify({ deviceId: id, note: 'Unattended access' }) });
        openSession(session);
      } catch (e) { toast(e.message, 'err'); }
    });

    $('#logout').addEventListener('click', async () => {
      await api('/api/auth/logout', { method: 'POST' }).catch(() => {});
      location.replace('/login');
    });

    $('#refresh-sessions').addEventListener('click', () => loadAll().catch((e) => toast(e.message, 'err')));
    $('#refresh-devices').addEventListener('click', () => loadAll().catch((e) => toast(e.message, 'err')));
    $('#refresh-events').addEventListener('click', () => loadEvents().catch((e) => toast(e.message, 'err')));

    $('#wf-enroll').addEventListener('click', openEnrollModal);
    $('#wf-silent').addEventListener('click', openSilentInstallModal);
    $('#wf-refresh').addEventListener('click', () => loadWorkforce().catch((e) => toast(e.message, 'err')));
    $('#wf-filter').addEventListener('change', async (e) => {
      const id = e.target.value;
      try {
        const { samples } = await api(`/api/workforce/samples?limit=40${id ? `&employeeId=${encodeURIComponent(id)}` : ''}`);
        renderWorkforceTimeline(samples);
      } catch (err) { toast(err.message, 'err'); }
    });
    $('#wf-save-policy').addEventListener('click', async () => {
      const btn = $('#wf-save-policy');
      btn.disabled = true; btn.textContent = 'Saving…';
      try {
        await api('/api/workforce/policy', {
          method: 'PUT',
          body: JSON.stringify({
            intervalSeconds: Number($('#wf-interval').value),
            idleThresholdSeconds: Number($('#wf-idle').value),
            retentionDays: Number($('#wf-retention').value),
            screenshots: $('#wf-screenshots').checked
          })
        });
        toast('Policy saved — employees must approve again', 'ok');
        await loadWorkforce();
      } catch (e) { toast(e.message, 'err'); }
      btn.disabled = false; btn.textContent = 'Save policy';
    });

    document.addEventListener('click', async (e) => {
      const open = e.target.closest('[data-open]');
      if (open) {
        const s = state.sessions.find((x) => x.id === open.dataset.open);
        if (s) openSession(s);
        return;
      }
      const connect = e.target.closest('[data-connect]');
      if (connect) {
        try {
          const { session } = await api('/api/sessions', { method: 'POST', body: JSON.stringify({ deviceId: connect.dataset.connect, note: 'Unattended access' }) });
          openSession(session);
        } catch (err) { toast(err.message, 'err'); }
        return;
      }
      const rename = e.target.closest('[data-rename]');
      if (rename) {
        const d = state.devices.find((x) => x.id === rename.dataset.rename);
        const name = prompt('Device name', d?.name || '');
        if (!name) return;
        try { await api(`/api/devices/${rename.dataset.rename}`, { method: 'PATCH', body: JSON.stringify({ name }) }); await loadAll(); toast('Renamed', 'ok'); }
        catch (err) { toast(err.message, 'err'); }
        return;
      }
      const wake = e.target.closest('[data-wake]');
      if (wake) {
        try { await api(`/api/devices/${wake.dataset.wake}/wake`, { method: 'POST' }); toast('Magic packet sent', 'ok'); }
        catch (err) { toast(err.message, 'err'); }
        return;
      }
      const del = e.target.closest('[data-delete-device]');
      if (del) {
        if (!confirm('Delete this device? Its agent will need to register again.')) return;
        try { await api(`/api/devices/${del.dataset.deleteDevice}`, { method: 'DELETE' }); await loadAll(); toast('Device deleted', 'ok'); }
        catch (err) { toast(err.message, 'err'); }
        return;
      }
      const delTool = e.target.closest('[data-delete-tool]');
      if (delTool) {
        if (!confirm('Delete this tool?')) return;
        try { await api(`/api/tools/${delTool.dataset.deleteTool}`, { method: 'DELETE' }); await loadAll(); toast('Tool deleted', 'ok'); }
        catch (err) { toast(err.message, 'err'); }
        return;
      }
      const wfControl = e.target.closest('[data-wf-control]');
      if (wfControl) {
        wfControl.disabled = true;
        try {
          const { session } = await api(`/api/workforce/employees/${wfControl.dataset.wfControl}/support`, { method: 'POST' });
          openSession(session);
          toast('Visible remote support started', 'ok');
        } catch (err) {
          toast(err.message, 'err');
          wfControl.disabled = false;
        }
        return;
      }
      const wfAdmin = e.target.closest('[data-wf-admin]');
      if (wfAdmin) {
        wfAdmin.disabled = true;
        try {
          const { session } = await api(`/api/workforce/employees/${wfAdmin.dataset.wfAdmin}/support`, { method: 'POST', body: JSON.stringify({ admin: true }) });
          openSession(session);
          toast('Parallel admin access started', 'ok');
        } catch (err) {
          toast(err.message, 'err');
          wfAdmin.disabled = false;
        }
        return;
      }
      const wfManage = e.target.closest('[data-wf-manage]');
      if (wfManage) {
        const emp = state.workforce?.employees.find((x) => x.id === wfManage.dataset.wfManage);
        if (emp) openManageModal(emp);
        return;
      }
      const wfStart = e.target.closest('[data-wf-start]');
      if (wfStart) {
        try {
          const r = await api(`/api/workforce/employees/${wfStart.dataset.wfStart}/start`, { method: 'POST' });
          toast(r.resume ? 'Monitoring resumed under the approved policy' : 'Monitoring request sent — the employee must approve on the endpoint', 'ok');
          await loadWorkforce();
        } catch (err) { toast(err.message, 'err'); }
        return;
      }
      const wfStop = e.target.closest('[data-wf-stop]');
      if (wfStop) {
        try {
          await api(`/api/workforce/employees/${wfStop.dataset.wfStop}/stop`, { method: 'POST' });
          toast('Monitoring stopped', 'ok');
          await loadWorkforce();
        } catch (err) { toast(err.message, 'err'); }
        return;
      }
      const wfRemove = e.target.closest('[data-wf-remove]');
      if (wfRemove) {
        if (!confirm('Remove this employee and delete their monitoring samples?')) return;
        try {
          await api(`/api/workforce/employees/${wfRemove.dataset.wfRemove}`, { method: 'DELETE' });
          toast('Employee removed', 'ok');
          await loadWorkforce();
        } catch (err) { toast(err.message, 'err'); }
        return;
      }
      const copy = e.target.closest('[data-copy]');
      if (copy) {
        const text = $(`#${copy.dataset.copy}`)?.textContent || '';
        navigator.clipboard.writeText(text).then(() => toast('Copied', 'ok'));
      }
    });

    // session controls
    $('#session-back').addEventListener('click', closeSession);
    $('#btn-end').addEventListener('click', endSession);
    $('#copy-link').addEventListener('click', () => {
      if (!state.active) return;
      navigator.clipboard.writeText(`${location.origin}/join/${state.active.code}`).then(() => toast('Link copied', 'ok'));
    });
    $('#btn-record').addEventListener('click', toggleRecording);

    $('#tool-control').addEventListener('click', () => {
      state.control = !state.control;
      $('#tool-control').classList.toggle('active', state.control);
      canvas.style.cursor = state.control ? 'crosshair' : 'default';
      applyPointerMode();
      sendPointerMode();
      toast(state.control ? 'Remote control enabled' : 'Remote control paused (view only)', '');
    });
    $('#tool-mode').addEventListener('click', () => {
      state.pointerMode = state.pointerMode === 'shared' ? 'parallel' : 'shared';
      applyPointerMode();
      sendPointerMode();
      toast(
        state.pointerMode === 'shared'
          ? 'Shared cursor enabled - most compatible input mode'
          : 'Parallel pointer enabled - apps may ignore background input; Windows focus is still shared',
        ''
      );
    });
    const setStageControlsHidden = (hidden) => {
      const stage = $('#stage');
      stage.classList.toggle('controls-hidden', hidden);
      $('#tool-show-controls').classList.toggle('hidden', !hidden);
      $('#tool-hide-controls').setAttribute('aria-expanded', String(!hidden));
      $('#tool-show-controls').setAttribute('aria-expanded', String(!hidden));
      requestAnimationFrame(applyZoom);
    };
    $('#tool-hide-controls').addEventListener('click', () => setStageControlsHidden(true));
    $('#tool-show-controls').addEventListener('click', () => setStageControlsHidden(false));
    $('#monitor-tabs').addEventListener('click', (e) => {
      const chip = e.target.closest('[data-monitor]');
      if (!chip || !state.active || state.paused) return;
      if (!$('#self-guard').classList.contains('hidden')) return;
      selectMonitor(chip.dataset.monitor);
    });
    $('#zoom-in').addEventListener('click', () => zoomBy(1));
    $('#zoom-out').addEventListener('click', () => zoomBy(-1));
    $('#zoom-level').addEventListener('click', () => { setFit(); applyZoom(); });
    $('#stream-preset').addEventListener('change', (e) => {
      if (!canConfigureStream()) return;
      state.socket.emit('stream:config', {
        ...streamConfig(),
        ...(state.monitorId ? { monitor: state.monitorId } : {})
      });
      const label = e.target.options[e.target.selectedIndex].textContent;
      toast(`Stream profile: ${label}`, 'ok');
    });
    $('#tool-pause').addEventListener('click', togglePause);
    $('#self-start').addEventListener('click', startSelfPreview);
    $('#self-dismiss').addEventListener('click', () => {
      $('#self-guard').classList.add('hidden');
      $('#waiting').classList.remove('hidden');
      $('#waiting-title').textContent = 'Waiting for a second device';
      $('#waiting-sub').textContent = 'Start the agent on the endpoint you want to support, then reopen this session.';
    });
    $('#tool-full').addEventListener('click', () => {
      const stage = $('#stage');
      if (document.fullscreenElement) document.exitFullscreen();
      else stage.requestFullscreen?.();
    });
    document.addEventListener('fullscreenchange', () => setTimeout(applyZoom, 120));
    window.addEventListener('resize', () => { if (state.zoom === 'fit') applyZoom(); });
    $('#tool-clipboard').addEventListener('click', async () => {
      try {
        const text = await navigator.clipboard.readText();
        state.socket.emit('clipboard:set', { text });
        toast('Clipboard sent to endpoint', 'ok');
      } catch { toast('Clipboard permission denied', 'err'); }
    });
    $('#tool-lock').addEventListener('click', () => {
      if (!confirm('Lock the endpoint screen?')) return;
      state.socket.emit('sys:action', { action: 'lock' });
    });
    $('#tool-reboot').addEventListener('click', () => {
      if (!confirm('Reboot the endpoint in 5 seconds?')) return;
      state.socket.emit('sys:action', { action: 'reboot' });
    });

    $$('.tab').forEach((t) => t.addEventListener('click', () => {
      $$('.tab').forEach((x) => x.classList.toggle('active', x === t));
      $$('.pane').forEach((p) => p.classList.toggle('active', p.id === `pane-${t.dataset.pane}`));
      if (t.dataset.pane === 'chat') markChatUnread(false);
    }));

    $('#cmd-run').addEventListener('click', runCommand);
    $('#cmd-input').addEventListener('keydown', (e) => { if (e.key === 'Enter') runCommand(); });
    function runCommand() {
      const input = $('#cmd-input');
      const command = input.value.trim();
      if (!command || !state.active) return;
      $('#term-out').textContent += `PS> ${command}\n`;
      state.socket.emit('cmd:run', { command });
      input.value = '';
    }

    $('#file-input').addEventListener('change', (e) => {
      for (const f of e.target.files) sendFile(f);
      e.target.value = '';
    });
    const drop = $('#file-drop');
    drop.addEventListener('click', () => $('#file-input').click());
    drop.addEventListener('dragover', (e) => { e.preventDefault(); drop.classList.add('over'); });
    drop.addEventListener('dragleave', () => drop.classList.remove('over'));
    drop.addEventListener('drop', (e) => {
      e.preventDefault(); drop.classList.remove('over');
      for (const f of e.dataTransfer.files) sendFile(f);
    });

    $('#file-get').addEventListener('click', () => {
      const p = $('#file-path').value.trim();
      if (!p || !state.active) return;
      state.socket.emit('file:get', { path: p });
      toast('Requesting file…', '');
    });

    $$('[data-action]').forEach((b) => b.addEventListener('click', () => {
      if (!state.active) return;
      if (!confirm(`Run "${b.dataset.action}" on the endpoint?`)) return;
      state.socket.emit('sys:action', { action: b.dataset.action });
    }));

    $('#run-tool').addEventListener('click', () => {
      const id = $('#session-tools').value;
      if (!id) return toast('Select a tool first', 'err');
      if (!confirm('Push and run this tool on the endpoint?')) return;
      state.socket.emit('tool:run', { toolId: id });
      toast('Tool pushed to endpoint', 'ok');
    });

    // toolbox upload
    const toolDrop = $('#tool-drop');
    toolDrop.addEventListener('click', () => $('#tool-file').click());
    toolDrop.addEventListener('dragover', (e) => { e.preventDefault(); toolDrop.classList.add('over'); });
    toolDrop.addEventListener('dragleave', () => toolDrop.classList.remove('over'));
    toolDrop.addEventListener('drop', (e) => {
      e.preventDefault(); toolDrop.classList.remove('over');
      if (e.dataTransfer.files[0]) uploadTool(e.dataTransfer.files[0]);
    });
    $('#tool-file').addEventListener('change', (e) => { if (e.target.files[0]) uploadTool(e.target.files[0]); e.target.value = ''; });

    // settings
    $('#change-password').addEventListener('click', async () => {
      try {
        await api('/api/auth/password', {
          method: 'POST',
          body: JSON.stringify({ current: $('#set-current').value, next: $('#set-new').value })
        });
        $('#set-current').value = ''; $('#set-new').value = '';
        toast('Password updated', 'ok');
      } catch (e) { toast(e.message, 'err'); }
    });

    // admin: create and manage API-key users
    $('#create-user')?.addEventListener('click', async () => {
      const btn = $('#create-user');
      const payload = {
        email: $('#new-user-email').value.trim(),
        name: $('#new-user-name').value.trim(),
        role: $('#new-user-role').value,
        workforceAccess: $('#new-user-workforce').checked
      };
      if (!payload.email) return toast('Enter an email address', 'err');
      btn.disabled = true; btn.textContent = 'Creating…';
      try {
        const data = await api('/api/users', { method: 'POST', body: JSON.stringify(payload) });
        showUserKey(data.user.email, data.user.apiKey);
        $('#new-user-email').value = '';
        $('#new-user-name').value = '';
        $('#new-user-role').value = 'tech';
        $('#new-user-workforce').checked = false;
        toast('User created', 'ok');
        await loadUsers();
      } catch (e) {
        toast(e.message, 'err');
      } finally {
        btn.disabled = false; btn.textContent = 'Create user';
      }
    });

    $('#copy-user-key')?.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText($('#new-user-key').textContent);
        toast('API key copied', 'ok');
      } catch {
        toast('Copy failed — select the key manually', 'err');
      }
    });

    $('#users-body')?.addEventListener('click', async (e) => {
      const btn = e.target.closest('[data-user-action]');
      if (!btn || btn.disabled) return;
      const row = btn.closest('tr');
      const id = row.dataset.userId;
      const email = row.dataset.email;
      const action = btn.dataset.userAction;
      try {
        if (action === 'reset-key') {
          if (!confirm(`Reset the API key for ${email}? Their current key stops working immediately.`)) return;
          const { apiKey } = await api(`/api/users/${encodeURIComponent(id)}/reset-key`, { method: 'POST' });
          showUserKey(email, apiKey);
          toast('API key reset', 'ok');
        } else if (action === 'toggle-workforce') {
          const next = row.dataset.workforce !== '1';
          await api(`/api/users/${encodeURIComponent(id)}`, {
            method: 'PATCH',
            body: JSON.stringify({ workforceAccess: next })
          });
          toast(next ? 'Workforce access granted' : 'Workforce access removed', 'ok');
          await loadUsers();
        } else if (action === 'delete') {
          if (!confirm(`Delete ${email}? This cannot be undone.`)) return;
          await api(`/api/users/${encodeURIComponent(id)}`, { method: 'DELETE' });
          toast('User deleted', 'ok');
          await loadUsers();
        }
      } catch (err) { toast(err.message, 'err'); }
    });

    $('#global-search').addEventListener('input', (e) => {
      const q = e.target.value.toLowerCase().trim();
      const view = $('.view.active')?.id || '';
      if (view === 'view-devices' || view === 'view-dashboard') {
        $$('#devices-body tr').forEach((tr) => { tr.style.display = !q || tr.textContent.toLowerCase().includes(q) ? '' : 'none'; });
      } else if (view === 'view-sessions') {
        $$('#sessions-body tr').forEach((tr) => { tr.style.display = !q || tr.textContent.toLowerCase().includes(q) ? '' : 'none'; });
      }
    });
  }

  async function uploadTool(file) {
    if (file.size > 100 * 1024 * 1024) return toast('Tool is larger than 100 MB', 'err');
    try {
      const buf = await file.arrayBuffer();
      const res = await fetch(`/api/tools?name=${encodeURIComponent(file.name)}`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/octet-stream' },
        body: buf
      });
      const data = await res.json();
      if (!res.ok) throw new Error(data.error || 'Upload failed');
      toast('Tool uploaded', 'ok');
      await loadAll();
    } catch (e) { toast(e.message, 'err'); }
  }

  /* ---------------- boot ---------------- */

  (async () => {
    try {
      const { user } = await api('/api/auth/me');
      state.user = user;
      $('#user-name').textContent = user.name;
      $('#user-email').textContent = user.email;
      $('#avatar').textContent = (user.name || user.email).slice(0, 1).toUpperCase();
      // Workforce is opt-in per account; administrators always have it.
      if (!canWorkforce()) {
        $('.sb-item[data-view="workforce"]')?.classList.add('hidden');
      }
      await loadAll();
      connectSocket();
      bind();
      // Debug/testing hooks: inspect the live console state from DevTools.
      window.__screenlink = state;
      window.__screenlinkUI = { renderMonitorTabs, selectMonitor, applyZoom, setFit };
      setInterval(() => { loadAll().catch(() => {}); }, 30_000);
    } catch (e) {
      if (!String(e.message).includes('Not authenticated')) {
        document.body.innerHTML = `<div style="padding:40px;font-family:system-ui;color:#e9eefb;background:#060911;height:100vh"><h1>Console error</h1><pre>${esc(e.message)}</pre></div>`;
      }
    }
  })();
})();
