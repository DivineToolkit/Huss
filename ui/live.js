// Deadlock live panel (port of 1.2.7's public/src/live.js). Every switch shows what the game is set to now
// (live.rs reads it on connect and keeps it after each change); numbers apply on Enter, on leaving the field, or
// when you let go of the letter you dragged.
const tauri = window.__TAURI__;
const q = new URLSearchParams(location.search);
// live.html?demo in a browser: a stand-in game, to look at and click through the panel without Deadlock
const demo = !tauri && q.has('demo');
const live = tauri ? {
  call: (name, ...args) => tauri.core.invoke('live_call', { name, args }),
  copyLaunch: () => tauri.core.invoke('live_copy_launch'),
  onTop: (on) => tauri.core.invoke('live_on_top', { on }),
  fit: (height) => tauri.core.invoke('live_fit', { height }),
  onState: (fn) => tauri.event.listen('live-state', (e) => fn(e.payload)),
  onToast: (fn) => tauri.event.listen('live-toast', (e) => fn(e.payload)),
} : demo ? demoLive() : null;

function demoLive() {
  const s = { connected: q.get('demo') === 'on', busy: false, canRestore: true, launch: '-dev -insecure -console -condebug -netconport 29090',
    camera: { distance: 170, fov: 90, shoulder: -34, height: 86, aimDistance: 170, aimFov: 75 }, game: { hud: true, bars: true, testing: true, view: 'game', mouse: 0 } };
  let onState = () => {};
  const done = (message) => { setTimeout(() => onState(structuredClone(s)), 120); return { ok: true, message }; };
  const acts = {
    state: () => ({ ok: true, ...structuredClone(s) }), log: () => ({ ok: true, log: '> citadel_hud_visible\n  citadel_hud_visible = true' }),
    connect: () => { s.connected = true; return done('Connected.'); }, disconnect: () => { s.connected = false; return done('Disconnected.'); },
    hideHud: () => { Object.assign(s.game, { hud: false, bars: false, testing: false }); return done(); }, showHud: () => { Object.assign(s.game, { hud: true, bars: true, testing: true }); return done(); },
    hideBars: () => { s.game.bars = false; return done(); }, showBars: () => { s.game.bars = true; return done(); },
    hideTesting: () => { s.game.testing = false; return done(); }, showTesting: () => { s.game.testing = true; return done(); },
    preset: (n) => { Object.assign(s.camera, n === 'far' ? { distance: 170, fov: 90, shoulder: -34, height: 86 } : { distance: 230, fov: 60, shoulder: 0, height: 45 }); Object.assign(s.game, { view: n, mouse: n === 'showcase' ? 1 : 0 }); return done(); },
    resetCamera: () => { Object.assign(s.game, { view: 'game', mouse: 0 }); return done(); }, mode: (m) => { s.game.mouse = m; return done(); },
    applyCamera: (v) => { Object.assign(s.camera, v); s.game.view = 'custom'; return done(); }, applyAim: (v) => { Object.assign(s.camera, v); return done(); },
    removeBots: () => done(), restore: () => done(),
  };
  return { call: async (n, ...a) => acts[n]?.(...a), onState: (f) => { onState = f; }, onToast: () => {}, copyLaunch: async () => {}, onTop: async () => {}, fit: async () => {} };
}

/* ---------- Lucide icons ---------- */
const ICONS = {
  pin: '<path d="M12 17v5"/><path d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/>',
  'pin-off': '<path d="M12 17v5"/><path d="M15 9.34V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H7.89"/><path d="m2 2 20 20"/><path d="M9 9v1.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h11"/>',
  copy: '<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>',
  log: '<path d="M15 12h-5"/><path d="M15 8h-5"/><path d="M19 17V5a2 2 0 0 0-2-2H4"/><path d="M8 21h12a2 2 0 0 0 2-2v-1a1 1 0 0 0-1-1H11a1 1 0 0 0-1 1v1a2 2 0 1 1-4 0V5a2 2 0 1 0-4 0v2a1 1 0 0 0 1 1h3"/>',
  reset: '<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/>',
};
const icon = (n) => `<svg class="hi" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">${ICONS[n]}</svg>`;
const $ = (id) => document.getElementById(id);
$('pin').innerHTML = icon('pin');
$('copy').innerHTML = icon('copy');
$('log-btn').innerHTML = icon('log');
$('restore').insertAdjacentHTML('afterbegin', icon('reset'));

let st = { connected: false, busy: false, camera: {}, game: {} };
const refreshers = [];

function toast(message, kind = '') {
  const t = document.createElement('div');
  t.className = 'toast ' + kind;
  t.textContent = message;
  $('toasts').append(t);
  setTimeout(() => t.remove(), 4500);
}

async function call(name, ...args) {
  let r;
  try { r = await live.call(name, ...args); } catch (e) { r = { ok: false, message: String(e?.message || e) }; }
  if (r?.message && (!r.ok || r.loud)) toast(r.message.split('\n')[0], r.ok ? '' : 'error');
  if (name === 'connect') {
    $('missing').hidden = !r?.missing;
    if (r?.missing) $('missing').textContent = 'The running game is missing ' + r.missing.join(' ') + '.';
    if (r?.ok) toast('Connected. Restore brings back your camera and HUD as they are now.');
    fit();
  }
  if (!$('log').hidden) refreshLog();
  return r;
}
async function refreshLog() { const r = await live.call('log'); $('log').textContent = r?.log || 'Nothing sent yet.'; $('log').scrollTop = 1e9; }

/* ---------- segmented switches: what the game shows now ---------- */
function seg(host, options, get, set) {
  const buttons = options.map(({ value, label }) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.textContent = label;
    b.onclick = () => set(value);
    $(host).append(b);
    return [value, b];
  });
  refreshers.push(() => { const v = get(); for (const [value, b] of buttons) b.classList.toggle('on', String(v) === String(value)); });
}
function onOff(host, key, show, hide) {
  seg(host, [{ value: 'on', label: 'Shown' }, { value: 'off', label: 'Hidden' }],
    () => (st.game[key] == null ? '' : st.game[key] ? 'on' : 'off'), (v) => call(v === 'on' ? show : hide));
}
onOff('hud', 'hud', 'showHud', 'hideHud');
onOff('bars', 'bars', 'showBars', 'hideBars');
onOff('testing', 'testing', 'showTesting', 'hideTesting');
seg('view', [{ value: 'game', label: 'Game' }, { value: 'far', label: 'Far' }, { value: 'showcase', label: 'Showcase' }],
  () => st.game.view || '', (v) => (v === 'game' ? call('resetCamera') : call('preset', v)));
seg('mouse', [{ value: 0, label: 'Gameplay' }, { value: 1, label: 'Orbit' }, { value: 2, label: 'Hold' }],
  () => (st.game.mouse == null ? '' : Number(st.game.mouse)), (v) => call('mode', Number(v)));

/* ---------- number fields: type, or drag the letter ---------- */
function numField(host, key, letter, tip, { min, max, step = 1, aim = false }) {
  const box = document.createElement('label');
  box.className = 'num';
  box.title = tip;
  const grab = document.createElement('span');
  grab.className = 'grab';
  grab.textContent = letter;
  grab.title = tip + ' · drag to change';
  const input = document.createElement('input');
  input.type = 'text';
  input.inputMode = 'numeric';
  input.spellcheck = false;
  box.append(grab, input);
  $(host).append(box);
  const clamp = (v) => Math.min(max, Math.max(min, Math.round(v / step) * step));
  const show = () => { if (document.activeElement !== input && st.camera[key] != null) input.value = st.camera[key]; };
  const apply = (v) => {
    if (!Number.isFinite(v)) { show(); return; }
    v = clamp(v);
    if (v === st.camera[key]) { show(); return; }
    st.camera[key] = v; show();
    if (aim) call('applyAim', { [key]: v });
    else call('applyCamera', { [key]: v }, Number(st.game.mouse) === 1);
  };
  input.addEventListener('focus', () => box.classList.add('focus'));
  input.addEventListener('blur', () => { box.classList.remove('focus'); if (input.value.trim() === '') show(); else apply(Number(input.value)); });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') input.blur();
    else if (e.key === 'Escape') { input.value = st.camera[key]; input.blur(); }
    else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') { e.preventDefault(); input.value = clamp(Number(input.value) + (e.key === 'ArrowUp' ? 1 : -1) * step * (e.shiftKey ? 10 : 1)); }
  });
  // drag the letter left or right: the value follows the pointer, the game gets it on release
  grab.addEventListener('pointerdown', (e) => {
    e.preventDefault();
    grab.setPointerCapture(e.pointerId);
    const x0 = e.clientX, v0 = Number(st.camera[key]) || 0;
    const move = (m) => { input.value = clamp(v0 + Math.round((m.clientX - x0) / 2) * step); };
    const up = () => { grab.removeEventListener('pointermove', move); grab.removeEventListener('pointerup', up); apply(Number(input.value)); };
    grab.addEventListener('pointermove', move);
    grab.addEventListener('pointerup', up);
  });
  refreshers.push(show);
}
numField('pos', 'distance', 'D', 'Distance behind the hero', { min: 60, max: 400, step: 5 });
numField('pos', 'fov', 'F', 'Field of view (degrees)', { min: 50, max: 150, step: 5 });
numField('pos2', 'height', 'H', 'Height', { min: 0, max: 200 });
numField('pos2', 'shoulder', 'S', 'Side offset (0 is centred)', { min: -150, max: 150 });
numField('aim', 'aimDistance', 'D', 'Distance while aiming (right-click)', { min: 30, max: 400, step: 5, aim: true });
numField('aim', 'aimFov', 'F', 'Field of view while aiming (degrees)', { min: 20, max: 120, step: 5, aim: true });

/* ---------- state ---------- */
function render(next) {
  if (!next) return;
  st = { ...st, ...next, camera: { ...(next.camera || {}) }, game: { ...(next.game || {}) } };
  document.body.classList.toggle('on', !!st.connected);
  document.body.classList.toggle('busy', !!st.busy);
  $('status').textContent = st.busy ? 'Working…' : st.connected ? 'Connected' : 'Not connected';
  $('connect').hidden = !!st.connected;
  $('disconnect').hidden = !st.connected;
  $('restore').disabled = !st.canRestore;
  if (st.launch) $('launch').textContent = st.launch;
  for (const f of refreshers) f();
  fit();
}
// the window takes the content's height: nothing to scroll
let fitted = 0;
function fit() {
  setTimeout(() => { // a timer, not a frame: a panel behind the game is not painted, and would never fit
    const h = document.querySelector('.bar').offsetHeight + [...document.querySelector('main').children].reduce((s, c) => s + (c.offsetParent ? c.offsetHeight : 0), 0);
    if (Math.abs(h - fitted) > 1) { fitted = h; live?.fit?.(h); }
  });
}

if (!live) {
  const p = document.createElement('p');
  p.className = 'hint';
  p.style.padding = '14px';
  p.textContent = 'Open this panel from Huss.';
  document.querySelector('main').replaceChildren(p);
} else {
  live.onState(render);
  live.onToast((r) => r?.message && toast(r.message.split('\n')[0], r.ok ? '' : 'error'));
  live.call('state').then(render);
  $('connect').onclick = () => call('connect');
  $('disconnect').onclick = () => call('disconnect');
  $('copy').onclick = async () => { await live.copyLaunch(); toast('Launch options copied.'); };
  $('bots').onclick = () => call('removeBots').then((r) => r?.ok && toast('Practice dummies removed.'));
  $('restore').onclick = () => call('restore').then((r) => r?.ok && toast('Camera and HUD restored.'));
  $('log-btn').onclick = () => { const l = $('log'); l.hidden = !l.hidden; $('log-btn').classList.toggle('on', !l.hidden); if (!l.hidden) refreshLog(); fit(); };
  let pinned = true;
  $('pin').onclick = () => {
    pinned = !pinned;
    live.onTop(pinned);
    $('pin').classList.toggle('on', pinned);
    $('pin').innerHTML = icon(pinned ? 'pin' : 'pin-off');
    $('pin').title = pinned ? 'Keep this panel above the game' : 'Not kept above other windows';
  };
}
