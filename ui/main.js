// Huss 2.0 main window: the functional shell with every 1.2.7 feature (the look comes in the UI/UX rework).
//
// Modules (ui/app/): core (shared ctx, undo, names), settings (1.2.7 settings.js on the settings store), ui (controls),
// viewport (frame, render loop, orbit, joints, focus), timeline, poses, panels (tools and modes), skin (open / load),
// exporter (PNG). Wave-2 add-ons plug into ctx (see core.js) and the mount points in panels.js setMode:
//   W1 ui/scene.js        mountScenePanel(left, right, ctx)
//   W2 ui/video.js        mountVideo(ctx, { motion, shotLeft, shotRight, exportBar }) (or renderVideo / sendToAfterEffects)
//   W4 ui/thumb/index.js  openThumbnailEditor(host, ctx, { left, right }) → { leave(), exportPng() }
//   live                  the "Deadlock live" button calls invoke('live_open')
import init, { Engine } from './pkg/huss_engine.js';
import { ctx, $, listen } from './app/core.js';
import { initSettings, settings, getKey } from './app/settings.js';
import * as ui from './app/ui.js';
import { startLoop, layout } from './app/viewport.js';
import './app/timeline.js';
import { buildPanel, buildModeSwitch, showTool, setMode, TOOLS } from './app/panels.js';
import { openSkin, loadRecent, pickSkin } from './app/skin.js';
import './app/exporter.js';
import { setupWhatsNew } from './app/whatsnew.js';

const S = ctx.state;
ctx.Engine = Engine;

async function boot() {
  const theme = await getKey('theme').catch(() => null);
  if (theme === 'light' || theme === 'dark') document.documentElement.dataset.theme = theme;
  try {
    await init();
    const canvas = $('view');
    canvas.width = 640; canvas.height = 360;
    ctx.engine = await Engine.create(canvas);
    const i = ctx.engine.info();
    $('st-gpu').textContent = `GPU: ${i.adapter || '(name hidden)'}${i.float32Blendable ? '' : ' · half-float'}${i.bc ? '' : ' · no BC'}`;
  } catch (e) {
    $('st-gpu').textContent = 'Renderer failed';
    $('empty').replaceChildren(ui.el('h1', { text: '3D graphics are unavailable' }), ui.el('p', { text: `Huss needs WebGPU. Update your graphics driver, then start it again. (${e.message || e})` }));
    return;
  }
  await initSettings(JSON.parse(Engine.settingsTables()), ctx.invoke);
  ctx.engine.setSettings(JSON.stringify(settings));
  buildPanel();
  buildModeSwitch();
  document.body.dataset.mode = 'picture';
  showTool('pose');
  layout();
  startLoop();
  ctx.updateReadout();
  ctx.recordHistory();
  ctx.syncTimeline();

  if (!ctx.tauri) { ctx.toast('Not running inside Huss (no Tauri bridge).', 'error'); return; }
  const version = await ctx.invoke('version').catch(() => '');
  $('st-version').textContent = 'Huss ' + version;
  setupWhatsNew(version).catch((e) => console.warn('whats new', e));
  const last = await loadRecent();
  readStatus();
  watchUpdates();
  listen('huss://dropped', ({ payload }) => {
    const f = payload?.[0];
    if (!f) return;
    if (!f.game) { ctx.toast('Huss can\'t open this kind of file.', 'error'); return; }
    openSkin(f.path);
  });
  listen('tauri://drag-enter', () => { $('drop').hidden = false; });
  listen('tauri://drag-leave', () => { $('drop').hidden = true; });
  listen('tauri://drag-drop', () => { $('drop').hidden = true; });
  listen('huss://warn', ({ payload }) => ctx.toast(String(payload)));

  const q = new URLSearchParams(location.search);
  const recovered = q.get('recovered');
  const auto = await ctx.invoke('startup_open').catch(() => null);
  if (recovered) {
    window.history.replaceState(null, '', location.pathname);
    const b = $('recovered');
    b.hidden = false; b.classList.add('error');
    b.textContent = `Huss stopped unexpectedly (${recovered}) and was restarted. Export the video again: it carries on where it stopped.`;
    b.append(ui.el('button', { type: 'button', text: 'Close', onclick: () => { b.hidden = true; } }));
    if (!auto && last) openSkin(last);
  }
  if (auto) openSkin(auto);
}

/* ------------------------------------------------------------ status bar: After Effects, template, ffmpeg */

async function readStatus() {
  const s = await ctx.invoke('status').catch(() => null);
  if (!s) return;
  S.access = s;
  const parts = [
    `After Effects: ${s.ae?.found ? (s.ae.name || 'found') : 'not found'}`,
    `Template: ${s.template?.found ? 'found' : 'not found'}`,
    `ffmpeg: ${s.ffmpeg ? 'ready' : 'not found'}`,
  ];
  $('st-ae').textContent = parts.join('  ·  ');
  $('st-ae').title = s.template?.path || '';
  if (!s.video && S.mode === 'video') setMode('picture');
  ui.refreshAll();
}
ctx.readStatus = readStatus;

/* ------------------------------------------------------------ updates */

function watchUpdates() {
  let shown = null;
  const show = (u) => {
    if (u?.state !== 'ready' || shown === u.version) return;
    shown = u.version;
    ctx.toast(`Huss ${u.version || ''} is ready to install.`, '', { label: 'Restart now', run: () => ctx.invoke('update_install') }, 0);
  };
  ctx.invoke('update_get').then(show).catch(() => {});
  listen('huss://update', ({ payload }) => show(payload));
}

/* ------------------------------------------------------------ keys (app.js) */

window.addEventListener('keydown', (e) => {
  const t = e.target;
  const typing = (t instanceof HTMLInputElement && t.type !== 'range' && t.type !== 'checkbox') || t instanceof HTMLSelectElement || t instanceof HTMLTextAreaElement;
  const ctrl = e.ctrlKey || e.metaKey;
  if (ctrl && e.code === 'KeyO') { e.preventDefault(); pickSkin('file'); return; }
  if (ctrl && e.code === 'KeyE') { e.preventDefault(); ctx.exportPicture(); return; }
  if (S.mode === 'thumbnail' && ctrl && (e.code === 'KeyS' || e.code === 'KeyF')) { e.preventDefault(); return; }
  if (ctrl && e.code === 'KeyF') { e.preventDefault(); showTool('pose'); $('pose-search')?.focus(); return; }
  if (typing) return;
  const redo = ctrl && (e.code === 'KeyY' || (e.code === 'KeyZ' && e.shiftKey)), undo = ctrl && e.code === 'KeyZ' && !e.shiftKey;
  if (S.mode === 'thumbnail' && (undo || redo)) { e.preventDefault(); ctx.thumb?.undo?.(redo ? 1 : -1); return; }
  if (redo) { e.preventDefault(); ctx.restoreHistory(1); return; }
  if (undo) { e.preventDefault(); ctx.restoreHistory(-1); return; }
  if (ctrl || e.altKey) return;
  if (S.mode === 'thumbnail') {
    const tool = TOOLS.thumbnail.find((x) => 'Key' + x.key === e.code);
    if (tool) showTool(tool.value);
    return;
  }
  if (e.code === 'Space') { e.preventDefault(); ctx.togglePlay(); }
  else if (e.code === 'ArrowLeft') { e.preventDefault(); ctx.stepFrame(-1); }
  else if (e.code === 'ArrowRight') { e.preventDefault(); ctx.stepFrame(1); }
  else if (e.code === 'Escape') { if (S.pickFocus) ctx.setPickFocus(false); else if (S.poseMode) ctx.setPoseMode(false); }
  else if (e.code === 'KeyB') ctx.jumpToBest();
  else if (e.code === 'KeyG') { settings.view.guides = settings.view.guides === 'none' ? 'thirds' : 'none'; ctx.changed(); }
  else if (e.code === 'KeyD') ctx.setPickFocus(!S.pickFocus);
  else {
    const tool = TOOLS[S.mode].find((x) => 'Key' + x.key === e.code);
    if (tool) showTool(tool.value);
  }
});

// the drop card shows while a file is dragged over the window (the path itself arrives as huss://dropped)
window.addEventListener('dragover', (e) => { e.preventDefault(); $('drop').hidden = false; });
window.addEventListener('dragleave', (e) => { if (!e.relatedTarget) $('drop').hidden = true; });
window.addEventListener('drop', (e) => { e.preventDefault(); $('drop').hidden = true; });

boot();
