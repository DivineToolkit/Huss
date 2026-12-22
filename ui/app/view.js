// The View controls of Picture mode.
//   buildCameraView(host)  Camera tab: camera presets (with the number-pad keys), saved views, backdrop, guides
//   buildLightView(host)   Lighting tab: the Look switch (ZZZ), key light directions
//   lightDial(host)        the ruler that sets the key light's side (settings.light.keyAz)
// The number-pad keys themselves belong to app/keys.js; the buttons here only show them.
import { ctx, $ } from './core.js';
import { settings, DEFAULTS, saveSettings, viewsHook } from './settings.js';
import * as ui from './ui.js';
import { icon } from './icons.js';

const S = ctx.state;
const on = { onChange: () => ctx.changed() };
const DEG = Math.PI / 180;

/* ------------------------------------------------------------ camera */

/** Turns the camera round the target to `turn` / `height` degrees, at the distance it has now (the engine's own setAngle maths). */
function orbitTo(turn, height) {
  const e = ctx.engine;
  if (!e || !S.loaded) return;
  const c = e.camera();
  const [tx, ty, tz] = c.target, [ex, ey, ez] = c.eye;
  const d = Math.hypot(ex - tx, ey - ty, ez - tz) || 1;
  const t = turn * DEG, h = height * DEG;
  e.setCamera(tx + d * Math.sin(t) * Math.cos(h), ty + d * Math.sin(h), tz + d * Math.cos(t) * Math.cos(h), tx, ty, tz);
  afterCamera(null);
}
function afterCamera(angle) {
  S.angle = angle;
  ctx.recordHistory?.();
  ctx.overlayDirty = true;
  ctx.touchPreviews?.();
  ctx.generateStripSoon?.();
  ui.refreshAll();
}

// [label, key hint, what it does]. Front and Side are the same angles the Angle tiles use.
export const CAMERA_PRESETS = [
  { id: 'front', label: 'Front', key: 'Num 1', run: () => ctx.setAngle('Front') },
  { id: 'back', label: 'Back', key: 'Ctrl Num 1', run: () => orbitTo(180, 4) },
  { id: 'side', label: 'Side', key: 'Num 3', run: () => ctx.setAngle('Side') },
  { id: 'other', label: 'Other side', key: 'Ctrl Num 3', run: () => orbitTo(-85, 4) },
  { id: 'top', label: 'Top', key: 'Num 7', run: () => orbitTo(0, 80) },
  { id: 'face', label: 'Face', key: 'Num .', run: () => ctx.frameShot('Close-up', true) },
  { id: 'default', label: 'Default', key: 'Num 0', run: () => ctx.frameShot('Thumbnail', true) },
];
ctx.cameraPresets = Object.fromEntries(CAMERA_PRESETS.map((p) => [p.id, () => { if (S.loaded) p.run(); }]));

/* saved views: stored with the skin (settings.js viewsHook) */
const views = () => viewsHook.list;
function saveView() {
  const e = ctx.engine;
  if (!e || !S.loaded) return;
  const c = e.camera();
  let n = views().length + 1;
  while (views().some((v) => v.name === 'View ' + n)) n++;
  views().push({ name: 'View ' + n, eye: c.eye, target: c.target, focal: settings.camera.focal, framing: S.framing, angle: S.angle });
  saveSettings(settings);
  ui.refreshAll();
  ctx.toast?.(`Saved as View ${n}`);
}
function restoreView(v) {
  const e = ctx.engine;
  if (!e || !S.loaded) return;
  if (v.focal && v.focal !== settings.camera.focal) { settings.camera.focal = v.focal; ctx.changed(); } // the lens first: it moves the camera
  e.setCamera(...v.eye, ...v.target);
  if (v.framing) S.framing = v.framing;
  afterCamera(v.angle ?? null);
}
function deleteView(v) {
  const i = views().indexOf(v);
  if (i < 0) return;
  views().splice(i, 1);
  saveSettings(settings);
  ui.refreshAll();
}

const SHORT = { gradient: 'Gradient', checker: 'Clear' };
export function buildCameraView(host) {
  /* camera presets */
  let g = ui.group(host, 'View');
  const grid = ui.el('div', { class: 'view-grid' });
  for (const p of CAMERA_PRESETS) {
    grid.append(ui.el('button', { type: 'button', class: 'view-btn', 'data-id': p.id, title: `${p.label} (${p.key})`, onclick: p.run }, [ui.el('span', { text: p.label }), ui.el('kbd', { text: p.key })]));
  }
  grid.append(ui.el('button', { type: 'button', class: 'view-btn save', title: 'Keeps this camera so you can come back to it', onclick: saveView }, [icon('bookmark', 16), ui.el('span', { text: 'Save view' })]));
  g.append(grid);
  ui.onRefresh(() => { for (const b of grid.children) b.disabled = !S.loaded; });

  /* saved views */
  const saved = ui.group(host, 'Saved views');
  const list = ui.el('div', { class: 'view-saved' });
  saved.append(list);
  let sig = null;
  ui.onRefresh(() => {
    const now = JSON.stringify(views().map((v) => v.name));
    saved.hidden = !views().length;
    if (now === sig) return;
    sig = now;
    list.replaceChildren(...views().map((v) => {
      const del = ui.el('button', { type: 'button', class: 'lay-btn', title: 'Delete this view', 'aria-label': 'Delete ' + v.name, onclick: (e) => { e.stopPropagation(); deleteView(v); } }, [icon('trash', 16)]);
      return ui.el('div', { class: 'ctl box view-saved-row', role: 'button', tabindex: '0', title: 'Go to this view', onclick: () => restoreView(v), onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); restoreView(v); } } },
        [icon('camera', 16), ui.el('span', { class: 'lbl', text: v.name }), del]);
    }));
  });

  /* backdrop */
  g = ui.group(host, 'Backdrop');
  const sw = ui.el('div', { class: 'swatches view-back' });
  const bd = ctx.backdrop;
  for (const c of bd.list()) {
    const dot = ui.el('i', { style: `background:${c.id === 'checker' ? 'repeating-conic-gradient(#3a3a40 0 25%, #1c1c20 0 50%) 0 0 / 6px 6px' : c.swatch}` });
    const b = ui.el('button', { type: 'button', 'data-id': c.id, title: c.label, onclick: () => bd.set(c.id) }, [dot, ui.el('span', { text: SHORT[c.id] || c.label })]);
    sw.append(b);
  }
  g.append(sw);
  // the scenes come from the map picker's list, which loads on first use; the row appears when they are there
  const holder = ui.el('div', { class: 'view-scene', hidden: true });
  g.append(holder);
  const sceneBox = { get v() { return bd.get().startsWith('scene:') ? bd.get() : ''; }, set v(id) { pickScene(id); } };
  async function pickScene(id) {
    if (!id) { await bd.set('dark'); return; }
    ctx.busy?.('Loading the scene');
    try { await bd.set(id); } finally { ctx.busy?.(null); ui.refreshAll(); }
  }
  let scenesFor = null, scenesLoading = false;
  async function loadScenes() {
    scenesLoading = true;
    try {
      const list = await bd.ensureScenes();
      scenesFor = S.game;
      holder.replaceChildren();
      if (list.length && S.game !== 'zzz') { ui.select(holder, 'Scene', sceneBox, 'v', [['', 'None'], ...list.map((x) => [x.id, x.label])], { title: 'Puts a map or studio behind the character' }); }
      holder.hidden = !holder.childElementCount;
    } catch (e) { console.info('scenes:', e); scenesFor = S.game; }
    finally { scenesLoading = false; }
  }
  ui.onRefresh(() => {
    for (const b of sw.children) b.classList.toggle('on', bd.get() === b.dataset.id);
    if (S.loaded && S.mode === 'picture' && S.tool === 'camera' && scenesFor !== S.game && !scenesLoading) loadScenes();
  });
  ctx.on('backdrop', () => { ui.refreshAll(); });
  ui.showWhen(g, () => S.mode === 'picture');

  /* guides */
  g = ui.group(host, 'Show');
  const guides = { get on() { return settings.view.guides !== 'none'; }, set on(v) { settings.view.guides = v ? 'thirds' : 'none'; } };
  ui.toggle(g, 'Thirds guide', guides, 'on', { ...on, title: 'A grid over the picture to help place the character (G)' });
}

/* ------------------------------------------------------------ light */

const LIGHT_DIRS = [
  { label: 'Default', az: -35, el: 35 },
  { label: 'Front', az: 0, el: 20 },
  { label: 'Left', az: -80, el: 20 },
  { label: 'Right', az: 80, el: 20 },
  { label: 'Top', az: 0, el: 80 },
  { label: 'Back', az: 150, el: 25 },
];
const near = (a, b) => Math.abs(a - b) < 0.5;

export function buildLightView(host) {
  const s = settings;
  let g = ui.group(host, 'Look');
  // ZZZ only: skowt.cc's game shading, or the older simpler shading (settings.highlights.gameSkowt 1 / 0)
  const look = { v: 1 };
  ui.buttons(g, [
    { label: 'Game-accurate', onClick: () => { s.highlights.gameSkowt = 1; ctx.changed(); }, isOn: () => s.highlights.gameSkowt > 0.5, title: 'Shades the model the way the game does (a bit heavier on the graphics card)' },
    { label: 'Simple', onClick: () => { s.highlights.gameSkowt = 0; ctx.changed(); }, isOn: () => !(s.highlights.gameSkowt > 0.5), title: 'The older, lighter shading' },
  ], { seg: true });
  void look;
  ui.showWhen(g, () => S.game === 'zzz');

  g = ui.group(host, 'Light direction');
  ui.buttons(g, LIGHT_DIRS.map((d) => ({
    label: d.label, title: `${d.label}: side ${d.az}°, height ${d.el}°`,
    onClick: () => { s.light.keyAz = d.az; s.light.keyEl = d.el; ctx.changed(); },
    isOn: () => near(s.light.keyAz, d.az) && near(s.light.keyEl, d.el),
  })));
}

/** The ruler for the key light's side: drag it to turn the light, click to nudge, double-click to reset,
 *  arrows for 1°, with Shift for 15°. Ticks every 5°, longer every 45°, numbers at 0 / 90 / 180. */
export function lightDial(host, label = 'Side') {
  const obj = settings.light, key = 'keyAz', def = () => DEFAULTS.light.keyAz;
  const PX = 2; // pixels per degree
  const canvas = ui.el('canvas', { class: 'dial-cv' });
  const val = ui.el('span', { class: 'val' });
  const row = ui.el('div', { class: 'ctl box dial', tabindex: '0', role: 'slider', 'aria-label': label, 'aria-valuemin': '-180', 'aria-valuemax': '180', title: 'Drag to turn the light round the character. Double-click to reset.' },
    [canvas, ui.el('span', { class: 'lbl', text: label }), val]);
  host.append(row);
  const clamp = (v) => Math.max(-180, Math.min(180, v));
  const set = (v) => { v = clamp(Math.round(v)); if (v === obj[key]) return; obj[key] = v; ctx.changed(); draw(); };
  const snap = (v, fine) => {
    if (fine) return v;
    const m = Math.round(v / 90) * 90;
    if (Math.abs(v - m) <= 4) return m; // a pull toward 0, 90, 180
    return Math.round(v / 5) * 5;
  };

  function draw() {
    const w = canvas.clientWidth, h = canvas.clientHeight;
    if (!w || !h) return;
    const dpr = devicePixelRatio || 1;
    if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) { canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr); }
    const g = canvas.getContext('2d');
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, w, h);
    const v = obj[key], cx = w / 2;
    val.textContent = String(Math.round(v)).replace('-', '\u2212') + '°';
    row.setAttribute('aria-valuenow', String(Math.round(v)));
    const base = h - 6;
    g.lineCap = 'round';
    g.font = '500 10px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif';
    g.textAlign = 'center';
    const half = Math.ceil(cx / PX) + 2;
    for (let d = Math.ceil(v - half); d <= v + half; d++) {
      if (d % 5 || d < -180 || d > 180) continue;
      const x = cx + (d - v) * PX;
      const big = d % 45 === 0;
      g.strokeStyle = big ? '#9f9fa9' : '#52525b';
      g.lineWidth = 1;
      g.beginPath(); g.moveTo(Math.round(x) + .5, base); g.lineTo(Math.round(x) + .5, base - (big ? 11 : 6)); g.stroke();
      if (d % 90 === 0) { g.fillStyle = '#9f9fa9'; g.fillText(String(d).replace('-', '\u2212'), x, base - 16); }
    }
    // the marker at the middle
    g.strokeStyle = '#fcfcfc'; g.lineWidth = 2;
    g.beginPath(); g.moveTo(cx, base + 2); g.lineTo(cx, base - 14); g.stroke();
  }

  let drag = null;
  row.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    row.setPointerCapture(e.pointerId);
    drag = { x: e.clientX, v: obj[key], moved: false };
    row.classList.add('drag');
  });
  row.addEventListener('pointermove', (e) => {
    if (!drag) return;
    const dx = e.clientX - drag.x;
    if (Math.abs(dx) > 3) drag.moved = true;
    if (drag.moved) set(snap(drag.v - dx / PX, e.altKey));
  });
  const end = (e) => {
    if (!drag) return;
    if (!drag.moved) { const r = row.getBoundingClientRect(); set(snap(obj[key] + (e.clientX - r.left - r.width / 2) / PX, e.altKey)); } // a click: nudge toward it
    drag = null;
    row.classList.remove('drag');
  };
  row.addEventListener('pointerup', end);
  row.addEventListener('pointercancel', () => { drag = null; row.classList.remove('drag'); });
  row.addEventListener('dblclick', () => { drag = null; set(def()); });
  row.addEventListener('keydown', (e) => {
    const step = e.shiftKey ? 15 : 1;
    if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') set(obj[key] - step);
    else if (e.key === 'ArrowRight' || e.key === 'ArrowUp') set(obj[key] + step);
    else if (e.key === 'PageDown') set(obj[key] - 15);
    else if (e.key === 'PageUp') set(obj[key] + 15);
    else if (e.key === 'Home' || e.key === 'Enter') set(def());
    else return;
    e.preventDefault();
  });
  new ResizeObserver(draw).observe(canvas);
  ui.onRefresh(draw);
  return row;
}
