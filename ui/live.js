// Deadlock live panel (port of 1.2.7's public/src/live.js). Every switch shows what the game is set to now
// (live.rs reads it on connect and keeps it after each change); numbers apply on Enter, on leaving the field, or
// when you let go of the name you dragged. The controls and messages are the app's own (app/ui.js, app/widgets.js).
import * as ui from './app/ui.js';
import { icon } from './app/icons.js';
import { initWidgets } from './app/widgets.js';

const tauri = window.__TAURI__;
const q = new URLSearchParams(location.search);
// live.html?demo (also in a plain browser): a stand-in game, to look at and click through the panel without Deadlock
const demo = q.has('demo');
const live = tauri && !demo ? {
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

const $ = (id) => document.getElementById(id);
initWidgets();

let st = { connected: false, busy: false, camera: {}, game: {} };
const screen = { hud: true, bars: true, testing: true }; // what the switches show
function syncSwitches() { for (const k of Object.keys(screen)) screen[k] = st.game[k] ?? false; ui.refreshAll(); }
const toast = (message, kind = '') => ui.toast(message, kind);

async function call(name, ...args) {
  let r;
  try { r = await live.call(name, ...args); } catch (e) { r = { ok: false, message: String(e?.message || e) }; }
  if (r?.message && (!r.ok || r.loud)) toast(r.message.split('\n')[0], r.ok ? '' : 'error');
  if (!r?.ok) syncSwitches(); // a switch the game refused goes back
  if (name === 'connect') {
    $('missing').hidden = !r?.missing;
    if (r?.missing) $('missing').textContent = 'The running game is missing ' + r.missing.join(' ') + '.';
    if (r?.ok) toast('Connected. Restore brings back your camera and HUD as they are now.', 'done');
    fit();
  }
  if (!$('log').hidden) refreshLog();
  return r;
}
async function refreshLog() { const r = await live.call('log'); $('log').textContent = r?.log || 'Nothing sent yet.'; $('log').scrollTop = 1e9; }

/* ---------- switches and choices: what the game shows now ---------- */
function onOff(label, key, show, hide, title) {
  const cb = ui.toggle($('screen'), label, screen, key, { title, onChange: (v) => call(v ? show : hide) }).querySelector('input');
  ui.onRefresh(() => { cb.indeterminate = !!st.connected && st.game[key] == null; });
}
onOff('HUD', 'hud', 'showHud', 'hideHud', 'Ctrl Alt H in the game shows everything again');
onOff('Health bars', 'bars', 'showBars', 'hideBars');
onOff('Testing tools', 'testing', 'showTesting', 'hideTesting');
ui.buttons($('screen'), [{ label: 'Remove all dummies', onClick: () => call('removeBots').then((r) => r?.ok && toast('Practice dummies removed.', 'done')) }]);
ui.seg($('view'), [{ value: 'game', label: 'Game' }, { value: 'far', label: 'Far' }, { value: 'showcase', label: 'Showcase' }],
  { get: () => st.game.view || '', set: (v) => (v === 'game' ? call('resetCamera') : call('preset', v)) });
ui.seg($('mouse'), [{ value: 0, label: 'Gameplay' }, { value: 1, label: 'Orbit' }, { value: 2, label: 'Hold' }],
  { get: () => (st.game.mouse == null ? '' : Number(st.game.mouse)), set: (v) => call('mode', v) });

/* ---------- number boxes: type, or drag the name ---------- */
function numField(host, key, label, { min, max, step = 1, aim = false, unit = '', title }) {
  const input = ui.el('input', { type: 'text', inputmode: 'numeric', spellcheck: 'false', 'aria-label': label });
  const name = ui.el('span', { class: 'lbl', text: label });
  const box = ui.el('div', { class: 'ctl box num', title: title || null }, [name, input]);
  $(host).append(box);
  const clamp = (v) => Math.min(max, Math.max(min, Math.round(v / step) * step));
  const write = (v) => { input.value = (v + unit).replace(/^-/, '\u2212'); }; // a real minus sign
  const read = () => (input.value.trim() === '' ? NaN : Number(input.value.trim().replace(unit || ' ', '').replace('\u2212', '-')));
  const show = () => { if (document.activeElement !== input && st.camera[key] != null) write(st.camera[key]); };
  const apply = (v) => {
    if (!Number.isFinite(v)) { show(); return; }
    v = clamp(v);
    if (v === st.camera[key]) { show(); return; }
    st.camera[key] = v; show();
    if (aim) call('applyAim', { [key]: v });
    else call('applyCamera', { [key]: v }, Number(st.game.mouse) === 1);
  };
  box.addEventListener('click', (e) => { if (e.target === box) input.focus(); });
  input.addEventListener('focus', () => { input.value = st.camera[key] ?? ''; input.select(); });
  input.addEventListener('blur', () => apply(read()));
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') input.blur();
    else if (e.key === 'Escape') { input.value = st.camera[key] ?? ''; input.blur(); }
    else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') { e.preventDefault(); input.value = clamp((read() || 0) + (e.key === 'ArrowUp' ? 1 : -1) * step * (e.shiftKey ? 10 : 1)); }
  });
  // drag the name left or right: the value follows the pointer, the game gets it on release; a plain click types
  name.addEventListener('pointerdown', (e) => {
    if (e.button) return;
    e.preventDefault();
    input.blur();
    name.setPointerCapture(e.pointerId);
    const x0 = e.clientX, v0 = Number(st.camera[key]) || 0;
    let moved = false;
    const move = (m) => { if (!moved && Math.abs(m.clientX - x0) < 3) return; moved = true; write(clamp(v0 + Math.round((m.clientX - x0) / 2) * step)); };
    const up = () => { for (const t of ['pointermove', 'pointerup', 'pointercancel']) name.removeEventListener(t, t === 'pointermove' ? move : up); if (moved) apply(read()); else input.focus(); };
    name.addEventListener('pointermove', move);
    name.addEventListener('pointerup', up);
    name.addEventListener('pointercancel', up);
  });
  ui.onRefresh(show);
}
numField('pos', 'distance', 'Distance', { min: 60, max: 400, step: 5, title: 'How far behind the hero' });
numField('pos', 'fov', 'Field of view', { min: 50, max: 150, step: 5, unit: '°' });
numField('pos', 'height', 'Height', { min: 0, max: 200 });
numField('pos', 'shoulder', 'Side offset', { min: -150, max: 150, title: '0 is centred' });
numField('aim', 'aimDistance', 'Distance', { min: 30, max: 400, step: 5, aim: true });
numField('aim', 'aimFov', 'Field of view', { min: 20, max: 120, step: 5, aim: true, unit: '°' });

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
  for (const el of document.querySelectorAll('.needs')) el.inert = !st.connected || !!st.busy;
  syncSwitches();
  fit();
}
// the window takes the content's height: nothing to scroll
let fitted = 0;
function fit() {
  setTimeout(() => { // a timer, not a frame: a panel behind the game is not painted, and would never fit
    const p = $('panel'), h = document.querySelector('.bar').offsetHeight + [...p.children].reduce((y, c) => (c.offsetParent ? Math.max(y, c.offsetTop + c.offsetHeight) : y), 0) - p.offsetTop + 12;
    if (Math.abs(h - fitted) > 1) { fitted = h; live?.fit?.(h); }
  });
}

if (!live) {
  for (const el of document.querySelectorAll('.bar button, .bar .state')) el.hidden = true;
  $('panel').replaceChildren(ui.el('div', { class: 'note', text: 'Open this panel from Huss: the screen button beside undo, with a Deadlock skin open.', style: 'margin-top: 20px' }));
} else {
  live.onState(render);
  live.onToast((r) => r?.message && toast(r.message.split('\n')[0], r.ok ? '' : 'error'));
  live.call('state').then(render);
  $('connect').onclick = () => call('connect');
  $('disconnect').onclick = () => call('disconnect');
  $('copy').onclick = async () => { await live.copyLaunch(); toast('Launch options copied.', 'done'); };
  $('restore').onclick = () => call('restore').then((r) => r?.ok && toast('Camera and HUD restored.', 'done'));
  $('log-btn').onclick = () => { const l = $('log'); l.hidden = !l.hidden; $('log-btn').classList.toggle('on', !l.hidden); $('log-btn').setAttribute('aria-expanded', String(!l.hidden)); if (!l.hidden) refreshLog(); fit(); };
  let pinned = true;
  const showPin = () => {
    const b = $('pin');
    b.classList.toggle('on', pinned);
    b.setAttribute('aria-pressed', String(pinned));
    b.replaceChildren(icon(pinned ? 'pin' : 'pin-off', 16));
    b.dataset.tip = pinned ? 'Stays above the game' : 'Does not stay above the game';
  };
  showPin();
  $('pin').onclick = () => { pinned = !pinned; live.onTop(pinned); showPin(); };
}
