import init, { Engine } from './pkg/huss_engine.js';

const tauri = window.__TAURI__;
const $ = (id) => document.getElementById(id);
const log = (line) => { $('log').textContent = `${line}\n${$('log').textContent}`; };

const canvas = $('view');
function fit() {
  const r = canvas.getBoundingClientRect(), dpr = devicePixelRatio || 1;
  canvas.width = Math.max(1, Math.round(r.width * dpr));
  canvas.height = Math.max(1, Math.round(r.height * dpr));
}
fit();

let engine;
try {
  await init();
  engine = await Engine.create(canvas);
  const i = engine.info();
  $('gpu').textContent = `GPU: ${i.adapter || '(name hidden)'}\nfloat32 blend: ${i.float32Blendable}\nfloat32 filter: ${i.float32Filterable}\nBC textures: ${i.bc}`;
  engine.render();
} catch (e) {
  $('gpu').textContent = `Renderer failed: ${e.message || e}`;
}

new ResizeObserver(() => { fit(); if (engine) { engine.resize(canvas.width, canvas.height); engine.render(); } }).observe(canvas);

if (tauri) {
  $('version').textContent = await tauri.core.invoke('version');
  await tauri.event.listen('huss://dropped', ({ payload }) => {
    for (const f of payload) log(`${f.game_name ?? 'Unknown'}: ${f.path}`);
  });
} else {
  log('Not running inside Huss (no Tauri bridge).');
}
