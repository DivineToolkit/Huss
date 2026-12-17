import init, { Engine } from './pkg/huss_engine.js';

const tauri = window.__TAURI__;
const invoke = (cmd, args) => tauri.core.invoke(cmd, args);
const $ = (id) => document.getElementById(id);
const log = (line) => { $('log').textContent = `${line}\n${$('log').textContent}`.slice(0, 4000); };
const busy = (text) => { $('busy').hidden = !text; $('busy').textContent = text || ''; };

const canvas = $('view');
function fit() {
  const r = canvas.getBoundingClientRect(), dpr = devicePixelRatio || 1;
  canvas.width = Math.max(1, Math.round(r.width * dpr));
  canvas.height = Math.max(1, Math.round(r.height * dpr));
}
fit();

let engine;
let dirty = true;
const redraw = () => { dirty = true; };
function loop() {
  if (dirty && engine) {
    dirty = false;
    try { engine.render(); } catch (e) { log(`Render: ${e.message || e}`); }
  }
  requestAnimationFrame(loop);
}

try {
  await init();
  engine = await Engine.create(canvas);
  const i = engine.info();
  $('gpu').textContent = `GPU: ${i.adapter || '(name hidden)'} · f32 blend ${i.float32Blendable} · BC ${i.bc}`;
  requestAnimationFrame(loop);
} catch (e) {
  $('gpu').textContent = `Renderer failed: ${e.message || e}`;
}

new ResizeObserver(() => { fit(); if (engine) { engine.resize(canvas.width, canvas.height); redraw(); } }).observe(canvas);

// --- camera: drag to orbit, right/middle drag or shift-drag to pan, wheel to zoom, double-click to reset
let drag = null;
canvas.addEventListener('contextmenu', (e) => e.preventDefault());
canvas.addEventListener('pointerdown', (e) => {
  canvas.setPointerCapture(e.pointerId);
  drag = { x: e.clientX, y: e.clientY, pan: e.button !== 0 || e.shiftKey };
});
canvas.addEventListener('pointermove', (e) => {
  if (!drag || !engine) return;
  const h = canvas.getBoundingClientRect().height || 1;
  const dx = (e.clientX - drag.x) / h, dy = (e.clientY - drag.y) / h;
  drag.x = e.clientX; drag.y = e.clientY;
  if (drag.pan) engine.pan(dx, dy); else engine.orbit(dx, dy);
  redraw();
});
canvas.addEventListener('pointerup', () => { drag = null; });
canvas.addEventListener('wheel', (e) => {
  e.preventDefault();
  if (!engine) return;
  engine.zoom(Math.exp(e.deltaY * 0.0012));
  redraw();
}, { passive: false });
canvas.addEventListener('dblclick', () => { engine?.resetCamera(); redraw(); });

// --- opening skins
let opened = null;

async function openSkin(path) {
  busy('Opening ' + path.split(/[\\/]/).pop());
  try {
    opened = await invoke('open_skin', { path });
    log(`Opened ${opened.name}: ${opened.models.length} model(s)`);
    $('models').replaceChildren(...opened.models.map((m) => {
      const o = document.createElement('option');
      o.value = m.id;
      o.textContent = m.label + (m.duplicates ? ` (+${m.duplicates} same slots)` : '');
      return o;
    }));
    $('skin').hidden = false;
    $('drop').hidden = true;
    await loadModel(opened.models[0].id);
  } catch (e) {
    log(`Could not open: ${e}`);
  } finally {
    busy('');
  }
}

async function loadModel(id) {
  busy('Loading model…');
  try {
    const t0 = performance.now();
    const bytes = await invoke('load_model', { id: Number(id) });
    const t1 = performance.now();
    const info = engine.setModel(new Uint8Array(bytes));
    const t2 = performance.now();
    $('stats').textContent = `${info.vertices.toLocaleString()} vertices · ${info.triangles.toLocaleString()} triangles · ${info.bones} bones\nread ${Math.round(t1 - t0)} ms · upload ${Math.round(t2 - t1)} ms`;
    $('parts').replaceChildren(...info.parts.map((p, i) => {
      const l = document.createElement('label');
      if (p.effect) l.className = 'effect';
      const c = document.createElement('input');
      c.type = 'checkbox';
      c.checked = p.visible;
      c.onchange = () => { engine.setPartVisible(i, c.checked); redraw(); };
      const s = document.createElement('span');
      s.textContent = p.name;
      l.append(c, s);
      return l;
    }));
    $('double-sided').checked = false;
    redraw();
  } catch (e) {
    log(`Could not load the model: ${e.message || e}`);
  } finally {
    busy('');
  }
}

$('models').onchange = (e) => loadModel(e.target.value);
$('double-sided').onchange = (e) => { engine.setDoubleSided(e.target.checked); redraw(); };
$('reset-camera').onclick = () => { engine.resetCamera(); redraw(); };
$('open-file').onclick = async () => { const p = await invoke('pick_skin', { folder: false }); if (p) openSkin(p); };
$('open-folder').onclick = async () => { const p = await invoke('pick_skin', { folder: true }); if (p) openSkin(p); };

if (tauri) {
  $('version').textContent = await invoke('version');
  await tauri.event.listen('huss://dropped', ({ payload }) => {
    const f = payload[0];
    if (f) openSkin(f.path);
  });
  await tauri.event.listen('huss://warn', ({ payload }) => log(payload));
  // a skin passed on the command line (or HUSS_OPEN) opens straight away
  const auto = await invoke('startup_open');
  if (auto && engine) openSkin(auto);
} else {
  log('Not running inside Huss (no Tauri bridge).');
}
