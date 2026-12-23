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
import { icon } from './app/icons.js';
import { startLoop, layout } from './app/viewport.js';
import './app/timeline.js';
import './app/persist.js';
import './app/face.js';
import './app/hands.js';
import './app/backdrop.js';
import { initWidgets } from './app/widgets.js';
import { buildPanel, buildModeSwitch, showTool, setMode, TOOLS } from './app/panels.js';
import { openSkin, loadRecent, pickSkin } from './app/skin.js';
import './app/exporter.js';
import './app/turntable.js';
import { setupWhatsNew } from './app/whatsnew.js';
import { prepareEnv } from './app/envcache.js';

const S = ctx.state;
ctx.Engine = Engine;

/** The window shows once it is complete (body.boot hides it): no half-built panels, no prompt that cannot open yet. */
const ready = () => document.body.classList.remove('boot');

async function boot() {
  initWidgets();
  $('export-bar-video').inert = true; // like the other panels, until a skin is open (skin.js loadModel)
  try {
    await init();
    const canvas = $('view');
    canvas.width = 640; canvas.height = 360;
    ctx.engine = await Engine.create(canvas);
    prepareEnv(ctx.engine); // in the background: the first Deadlock hero then opens without building them
    prewarmPipelines(ctx.engine);
    const i = ctx.engine.info();
    $('st-gpu').textContent = `GPU: ${i.adapter || '(name hidden)'}${i.float32Blendable ? '' : ' · half-float'}${i.bc ? '' : ' · no BC'}`;
  } catch (e) {
    $('st-gpu').textContent = 'Renderer failed';
    document.body.classList.add('failed');
    $('btn-skin').disabled = true;
    $('empty').replaceChildren(ui.el('h1', { text: '3D graphics are unavailable' }), ui.el('p', { text: `Huss needs WebGPU. Update your graphics driver, then start it again.` }), ui.el('p', { class: 'why', text: String(e.message || e) }));
    ready();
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

  if (!ctx.tauri) { ready(); ctx.toast('Not running inside Huss (no Tauri bridge).', 'error'); return; }
  const version = await ctx.invoke('version').catch(() => '');
  $('st-version').textContent = 'Huss ' + version;
  $('tb-ver').textContent = version;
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
    b.hidden = false;
    b.replaceChildren(icon('alert', 16), ui.el('span', { text: 'Huss stopped unexpectedly and was restarted. If a video was being exported, export it again: it carries on where it stopped.' }),
      ui.el('button', { type: 'button', class: 'icon', 'data-icon': 'x', 'aria-label': 'Close', onclick: () => { b.hidden = true; } }));
    if (!auto && last) openSkin(last);
  }
  if (auto) openSkin(auto);
  ready();
}

/** The usual render pipelines, built one at a time while the window is idle after start-up: their shaders compile
 *  then instead of during the first skin's first frames (about half a second). */
function prewarmPipelines(engine) {
  let step = 0;
  const next = () => {
    let more = false;
    try { more = engine.prewarm(step++); } catch (e) { console.warn('prewarm', e); }
    if (more) setTimeout(() => requestIdleCallback(next, { timeout: 500 }), 16);
    // the ZZZ replay helper starts once the GPU is free of start-up work (started alongside it, it took 15 s)
    else ctx.invoke('zzz_warm').catch(() => {});
  };
  requestIdleCallback(next, { timeout: 1000 });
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

/* ------------------------------------------------------------ title bar */

(function wireTitlebar() {
  const win = window.__TAURI__?.window?.getCurrentWindow?.();
  if (!win) { $('titlebar').hidden = true; return; }
  const maxIcon = $('tb-max').innerHTML;
  // two offset squares while maximised, like Windows' restore button
  const restoreIcon = '<svg width="10" height="10" viewBox="0 0 10 10"><path d="M2.5 2.5V.5h7v7h-2" fill="none" stroke="currentColor"/><rect x=".5" y="2.5" width="7" height="7" fill="none" stroke="currentColor"/></svg>';
  const sync = async () => {
    const big = await win.isMaximized().catch(() => false);
    $('tb-max').innerHTML = big ? restoreIcon : maxIcon;
    $('tb-max').setAttribute('aria-label', big ? 'Restore' : 'Maximise');
  };
  $('tb-min').onclick = () => win.minimize();
  $('tb-max').onclick = () => win.toggleMaximize();
  $('tb-close').onclick = () => win.close();
  win.onResized(sync);
  sync();
})();

/* ------------------------------------------------------------ updates */

function watchUpdates() {
  let shown = null;
  const show = (u) => {
    if (u?.state !== 'ready' || shown === u.version) return;
    shown = u.version;
    ctx.toast(`Huss ${u.version || ''} downloaded`, 'update', { label: 'Restart', run: () => ctx.invoke('update_install') }, 0);
  };
  ctx.invoke('update_get').then(show).catch(() => {});
  listen('huss://update', ({ payload }) => show(payload));
}

/* ------------------------------------------------------------ keys (app.js) */

window.addEventListener('keydown', (e) => {
  const t = e.target;
  const typing = (t instanceof HTMLInputElement && t.type !== 'range' && t.type !== 'checkbox') || t instanceof HTMLSelectElement || t instanceof HTMLTextAreaElement;
  const ctrl = e.ctrlKey || e.metaKey;
  if (document.querySelector('.wn-veil:not([hidden])')) return; // a dialog is open: it has the keyboard
  if (ctrl && e.code === 'KeyO') { e.preventDefault(); pickSkin('file'); return; }
  if (ctrl && e.code === 'KeyE') { e.preventDefault(); if (e.shiftKey || S.mode !== 'picture') ctx.exportPicture(); else ctx.openExport(); return; }
  if (ctrl && e.shiftKey && e.code === 'KeyC' && !typing) { e.preventDefault(); ctx.copyPicture?.(); return; }
  if (S.mode === 'thumbnail' && ctrl && (e.code === 'KeyS' || e.code === 'KeyF')) { e.preventDefault(); return; }
  if (ctrl && e.code === 'KeyF') { e.preventDefault(); showTool('pose'); $('pose-search')?.focus(); return; }
  if (typing) return;
  // a slider keeps the keys that move it; everything else (Space on a focused button too) is the app's shortcut
  if (t.type === 'range' && /^(Arrow|Home$|End$|Page)/.test(e.code)) return;
  const redo = ctrl && (e.code === 'KeyY' || (e.code === 'KeyZ' && e.shiftKey)), undo = ctrl && e.code === 'KeyZ' && !e.shiftKey;
  if (undo || redo) { e.preventDefault(); ctx.undo(redo ? 1 : -1); return; }
  if (ctrl || e.altKey) return;
  if (S.mode === 'thumbnail') {
    const tool = TOOLS.thumbnail.find((x) => 'Key' + x.key === e.code);
    if (tool) showTool(tool.value);
    return;
  }
  if (ctx.timelineKey(e)) { /* Space, frame steps, Home / End, B, I / O / X, S, Shift L: see timeline.js */ }
  else if (e.code === 'Escape') { if (S.pickFocus) ctx.setPickFocus(false); else if (S.poseMode) ctx.setPoseMode(false); }
  else if (e.code === 'KeyG') ctx.toggleGuides();
  else if (e.code === 'KeyD') ctx.setPickFocus(!S.pickFocus);
  else {
    const tool = TOOLS[S.mode].find((x) => 'Key' + x.key === e.code);
    if (tool) showTool(tool.value);
  }
});

// the drop card shows while a file is dragged over the window (the path itself arrives as huss://dropped)
window.addEventListener('dragover', (e) => { e.preventDefault(); if (e.dataTransfer?.types.includes('Files')) $('drop').hidden = false; });
window.addEventListener('dragleave', (e) => { if (!e.relatedTarget) $('drop').hidden = true; });
window.addEventListener('drop', (e) => { e.preventDefault(); $('drop').hidden = true; });

boot().catch((e) => { console.error(e); ready(); ctx.toast('Huss could not start properly: ' + (e.message || e), 'error', null, 0); });
