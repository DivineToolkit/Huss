// Deadlock live panel (port of 1.2.7's public/src/live.js with plain controls). The backend is src-tauri/src/live.rs.
const tauri = window.__TAURI__;
const invoke = (cmd, args) => tauri.core.invoke(cmd, args);
const live = {
  call: (name, ...args) => invoke('live_call', { name, args }),
  copyLaunch: () => invoke('live_copy_launch'),
  onTop: (on) => invoke('live_on_top', { on }),
  fit: (height) => invoke('live_fit', { height }),
  onState: (fn) => tauri.event.listen('live-state', (e) => fn(e.payload)),
  onToast: (fn) => tauri.event.listen('live-toast', (e) => fn(e.payload)),
};
const $ = (id) => document.getElementById(id);
let st = { connected: false, busy: false, camera: {}, game: {} };
const refreshers = [];

function toast(message, kind = '') {
  const t = document.createElement('div');
  t.className = 'toast ' + kind;
  t.textContent = message;
  $('toasts').append(t);
  setTimeout(() => t.remove(), 4000);
}

async function call(name, ...args) {
  let r;
  try { r = await live.call(name, ...args); } catch (e) { r = { ok: false, message: String(e) }; }
  if (r?.message && (!r.ok || r.loud)) toast(r.message.split('\n')[0], r.ok ? '' : 'error');
  if (name === 'connect') {
    $('missing').hidden = !r?.missing;
    if (r?.missing) $('missing').textContent = 'The running game is missing ' + r.missing.join(' ') + '.';
    if (r?.ok) toast('Connected. Restore brings back your camera and HUD as they are now.');
  }
  if (!$('log').hidden) refreshLog();
  return r;
}
async function refreshLog() { const r = await live.call('log'); $('log').textContent = r.log || 'Nothing sent yet.'; $('log').scrollTop = 1e9; }

/* ---------- segmented switches showing the game's state ---------- */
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
  () => (st.game.mouse == null ? '' : st.game.mouse), (v) => call('mode', Number(v)));

/* ---------- number fields: apply on Enter or leaving the field ---------- */
function numField(host, key, letter, tip, { min, max, step = 1, aim = false }) {
  const label = document.createElement('label');
  label.title = tip;
  const input = document.createElement('input');
  input.type = 'number'; input.min = min; input.max = max; input.step = step;
  label.append(letter, input);
  $(host).append(label);
  const clamp = (v) => Math.min(max, Math.max(min, Math.round(v / step) * step));
  const show = () => { if (document.activeElement !== input && st.camera[key] != null) input.value = st.camera[key]; };
  const apply = (v) => {
    if (!Number.isFinite(v)) { show(); return; }
    v = clamp(v);
    if (v === st.camera[key]) { show(); return; }
    st.camera[key] = v; show();
    if (aim) call('applyAim', { [key]: v });
    else call('applyCamera', { [key]: v }, st.game.mouse === 1);
  };
  input.addEventListener('blur', () => { if (input.value.trim() === '') show(); else apply(Number(input.value)); });
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') input.blur();
    else if (e.key === 'Escape') { input.value = st.camera[key]; input.blur(); }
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
  st = { ...st, ...next, camera: { ...next.camera }, game: { ...(next.game || {}) } };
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
  setTimeout(() => {
    const h = document.querySelector('header').offsetHeight + [...document.querySelector('main').children].reduce((s, c) => s + (c.offsetParent ? c.offsetHeight : 0), 0);
    if (Math.abs(h - fitted) > 1) { fitted = h; live.fit(h); }
  });
}

live.onState(render);
live.onToast((r) => r?.message && toast(r.message.split('\n')[0], r.ok ? '' : 'error'));
live.call('state').then(render);
$('connect').onclick = () => call('connect');
$('disconnect').onclick = () => call('disconnect');
$('copy').onclick = async () => { await live.copyLaunch(); toast('Launch options copied.'); };
$('bots').onclick = () => call('removeBots').then((r) => r?.ok && toast('Practice dummies removed.'));
$('restore').onclick = () => call('restore').then((r) => r?.ok && toast('Camera and HUD restored.'));
$('log-btn').onclick = () => { const l = $('log'); l.hidden = !l.hidden; if (!l.hidden) refreshLog(); fit(); };
let pinned = true;
$('pin').onclick = () => {
  pinned = !pinned;
  live.onTop(pinned);
  $('pin').textContent = pinned ? 'Pinned' : 'Pin';
  $('pin').title = pinned ? 'Keep this panel above the game' : 'Not kept above other windows';
};
