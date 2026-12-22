// Picture export (app.js renderPng / writePng / doExport): the finished render at the export size as PNG, JPEG or WebP
// on a transparent, stage or colour background, optionally trimmed, or a contact sheet of the clip, saved through the backend (save_png asks where; write_png writes into the folder picked
// with pick_export_folder). Name: <model label>_<animation>_<WxH>.png, cleaned to [a-z0-9-].
import { ctx, $, nextFrame } from './core.js';
import { settings, getKey, setKey, saveSettings } from './settings.js';
import * as ui from './ui.js';
import { busyStop } from './widgets.js';

const S = ctx.state;
const clean = (t) => String(t || '').split('/').pop().replace(/[^a-z0-9]+/gi, '-').replace(/^-|-$/g, '').toLowerCase();

/** An export is running (or done): the state everything checks, and the export buttons. */
function exporting(on) { S.exporting = on; ctx.emit('exporting', on); }

/* ------------------------------------------------------------ what the picture will be
   The choices live in one object (`ex`, kept under the settings key "export-picture"); the size also goes into
   settings.export.size so the frame in the view has the picture's shape. Quality (light) and Trim stay in settings. */

const KEY = 'export-picture';
export const ex = { type: 'frame', fmt: 'png', quality: 92, bg: 'transparent', color: '#1b1b1e', shape: '16:9', res: 'hd', custom: false, cw: 1920, ch: 1080, layout: 'grid', frames: 12 };
const SHAPES = { '16:9': [16, 9], '1:1': [1, 1], '9:16': [9, 16], '4:5': [4, 5] };
const SHORT = { hd: 1080, '2k': 1440, '4k': 2160 };
const MIME = { png: 'image/png', jpg: 'image/jpeg', webp: 'image/webp' };
const FMT_NAME = { png: 'PNG', jpg: 'JPEG', webp: 'WebP' };
const MAX_SIDE = 8192;

/** The picture's size from the shape and the size choice (or the typed one). */
export function pictureSize() {
  if (ex.custom) return [clamp(ex.cw), clamp(ex.ch)];
  const [a, b] = SHAPES[ex.shape] || SHAPES['16:9'], short = SHORT[ex.res] || 1080;
  return a >= b ? [Math.round(short * a / b), short] : [short, Math.round(short * b / a)];
}
const clamp = (n) => Math.max(64, Math.min(MAX_SIDE, Math.round(Number(n) || 64)));

/** Writes the size choice where the rest of the app reads it (the frame in the view, the readout, the turntable). */
function applySize() {
  const [w, h] = pictureSize();
  ex.cw = w; ex.ch = h;
  settings.export.size = `${w}x${h}`;
  ctx.layout?.(); ctx.updateReadout?.(); ctx.touchPreviews?.();
  saveSettings(settings);
  ctx.engine?.setSettings(JSON.stringify(settings));
}

let loaded = null;
/** Loads the saved choices once; a size set some other way (an older settings file) becomes the custom size. */
export function loadExport() {
  return loaded ||= (async () => {
    Object.assign(ex, (await getKey(KEY).catch(() => null)) || {});
    const m = /^(\d+)x(\d+)$/.exec(settings.export?.size || '');
    if (m) {
      const w = Number(m[1]), h = Number(m[2]);
      if (!ex.custom) { const [pw, ph] = pictureSize(); if (pw !== w || ph !== h) Object.assign(ex, { custom: true, cw: w, ch: h }); }
      else Object.assign(ex, { cw: w, ch: h });
    }
    ctx.emit('export-options');
  })();
}
const save = () => { setKey(KEY, { ...ex }); ctx.emit('export-options'); ctx.updateReadout?.(); };

/** "3840 × 2160 · PNG · transparent" (a sheet: "… · sheet of 12"). */
export function summary() {
  const [w, h] = ex.type === 'sheet' ? sheetSize(1) : pictureSize();
  const bg = ex.fmt === 'jpg' && ex.bg === 'transparent' ? 'stage' : ex.bg === 'color' ? ex.color.toUpperCase() : ex.bg;
  return `${w} × ${h} · ${FMT_NAME[ex.fmt]} · ${bg}` + (ex.type === 'sheet' ? ` · ${ex.frames} frames` : '');
}
/** The background colour as CSS, or null for see-through. JPEG has no alpha: it gets the stage. */
function backColour() {
  const bg = ex.fmt === 'jpg' && ex.bg === 'transparent' ? 'stage' : ex.bg;
  if (bg === 'color') return ex.color;
  if (bg === 'stage') return getComputedStyle(document.documentElement).getPropertyValue('--bg').trim() || '#0d0d0f';
  return null;
}
const lum = (css) => { const m = /#([0-9a-f]{6})/i.exec(css) || /#([0-9a-f]{3})/i.exec(css); if (!m) return 0; let h = m[1]; if (h.length === 3) h = [...h].map((c) => c + c).join(''); const v = [0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16) / 255); return 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]; };

const toCanvas = (pic) => {
  const c = document.createElement('canvas');
  c.width = pic.width; c.height = pic.height;
  c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(pic.pixels.buffer, pic.pixels.byteOffset, pic.pixels.byteLength), pic.width, pic.height), 0, 0);
  return c;
};
const blobBytes = async (canvas, fmt, q) => {
  const blob = await new Promise((res) => canvas.toBlob(res, MIME[fmt], fmt === 'png' ? undefined : q / 100));
  if (!blob) throw new Error('The browser could not encode that picture.');
  return new Uint8Array(await blob.arrayBuffer());
};
/** The picture on its background, as a canvas (or, with no background, the see-through picture as it is). */
function onBack(canvas, w, h) {
  const col = backColour();
  if (!col) return canvas;
  const out = document.createElement('canvas');
  out.width = w; out.height = h;
  const g = out.getContext('2d');
  g.fillStyle = col; g.fillRect(0, 0, w, h);
  g.drawImage(canvas, 0, 0);
  return out;
}
async function encode(pic, canvas) {
  if (ex.fmt === 'png' && !backColour()) return ctx.Engine.encodePng(pic.pixels, pic.width, pic.height);
  return blobBytes(onBack(canvas, pic.width, pic.height), ex.fmt, ex.quality);
}
const fileName = (w, h, tag) => {
  const anim = S.clipIndex >= 0 ? S.clips[S.clipIndex].name : '';
  return [clean(S.modelLabel) || 'skin', clean(anim) || 'pose', tag, `${w}x${h}`].filter(Boolean).join('_') + '.' + ex.fmt;
};

/* ------------------------------------------------------------ the picture */

/** Renders the current shot: `{ png, name, width, height }` (png = the file's bytes, whatever the format). */
export async function renderPng(onProgress) {
  const [w, h] = ctx.exportSize();
  S.playing = false;
  ctx.syncTimeline();
  const pic = await ctx.engine.renderStill(w, h, settings.export.samples, onProgress, !!settings.export.trim);
  const png = await encode(pic, toCanvas(pic));
  return { png, name: fileName(pic.width, pic.height, ''), width: pic.width, height: pic.height };
}
/** Same, as a PNG that keeps its transparency: the batch export's (it writes .png files) */
async function renderBatchPng(onProgress) {
  const [w, h] = ctx.exportSize();
  S.playing = false;
  const pic = await ctx.engine.renderStill(w, h, settings.export.samples, onProgress, !!settings.export.trim);
  const anim = S.clipIndex >= 0 ? S.clips[S.clipIndex].name : '';
  const name = [clean(S.modelLabel) || 'skin', clean(anim) || 'pose', `${pic.width}x${pic.height}`].join('_') + '.png';
  const col = backColour();
  const bytes = col ? await blobBytes(onBack(toCanvas(pic), pic.width, pic.height), 'png') : ctx.Engine.encodePng(pic.pixels, pic.width, pic.height);
  return { png: bytes, name, width: pic.width, height: pic.height };
}
ctx.renderPng = renderPng;

/* ------------------------------------------------------------ the contact sheet */

const CELL = { w: 360, h: 480 };
const framesOf = () => {
  const c = S.clips[S.clipIndex], n = ex.frames;
  return Array.from({ length: n }, (_, i) => (c.duration * i) / n);
};
const gridCols = () => 4;
/** The sheet's size at a cell scale (1 = 360 × 480 cells). */
function sheetSize(k) {
  const k0 = sheetScale() * k, cw = Math.round(CELL.w * k0), ch = Math.round(CELL.h * k0), gap = Math.round(cw * 0.05), head = Math.round(cw * 0.34), lab = Math.round(cw * 0.12);
  if (ex.layout === 'trail') { const step = Math.round(cw * 0.22); return [gap * 3 + Math.round(cw * 0.6) + step * (ex.frames - 1), head + gap + ch + lab + gap * 2]; }
  const cols = gridCols(), rows = Math.ceil(ex.frames / cols);
  return [gap + cols * (cw + gap), head + rows * (ch + lab + gap) + gap];
}
const sheetScale = () => (ex.custom ? 1 : (SHORT[ex.res] || 1080) / 1080);

/** The box around the visible pixels of a picture, or null. */
function alphaBox({ pixels, width, height }) {
  let x0 = width, y0 = height, x1 = -1, y1 = -1;
  for (let y = 0; y < height; y++) for (let x = 0, i = y * width * 4 + 3; x < width; x++, i += 4) if (pixels[i] > 8) { if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y; }
  return x1 < 0 ? null : { x0, y0, x1: x1 + 1, y1: y1 + 1 };
}

/**
 * N frames of the current clip, each rendered by the engine's strip renderer from the current camera angle (wide,
 * see-through), laid out as a grid or as a trail of overlapping frames, with a title and the time under each frame.
 * `k` scales the cells (a small preview, or the real thing).
 */
async function drawSheet(k, samples, onStep, stopped = () => false) {
  const clip = S.clips[S.clipIndex];
  const k0 = sheetScale() * k, cw = Math.round(CELL.w * k0), ch = Math.round(CELL.h * k0);
  const [W, H] = sheetSize(k);
  const gap = Math.round(cw * 0.05), head = Math.round(cw * 0.34), lab = Math.round(cw * 0.12);
  const cv = document.createElement('canvas');
  cv.width = W; cv.height = H;
  const g = cv.getContext('2d');
  const col = backColour();
  if (col) { g.fillStyle = col; g.fillRect(0, 0, W, H); }
  const dark = col ? lum(col) < 0.5 : true;
  const ink = dark ? '#fcfcfc' : '#111113', soft = dark ? '#9f9fa9' : '#4a4a52';
  g.textBaseline = 'alphabetic';
  g.fillStyle = ink; g.font = `600 ${Math.round(cw * 0.1)}px "Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif`;
  const title = [S.modelLabel ? String(S.modelLabel).split(/[\\/]/).pop() : 'Skin', clip.name].filter(Boolean).join(' · ');
  g.fillText(title, gap, Math.round(cw * 0.14));
  g.fillStyle = soft; g.font = `${Math.round(cw * 0.058)}px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif`;
  g.fillText(`${clip.duration.toFixed(2)} s · ${ex.frames} frames · Huss`, gap, Math.round(cw * 0.23));
  const times = framesOf(), step = Math.round(cw * 0.22), trail = ex.layout === 'trail';
  // every frame is drawn big, then cut to the box all of them share (the character, not the empty stage around it)
  const pics = [];
  let box = null;
  for (let i = 0; i < times.length; i++) {
    if (stopped()) return null;
    onStep?.((i / times.length) * 0.9);
    const pic = await ctx.engine.renderStripFrame(times[i], cw * 2, ch * 2, samples);
    if (!pic) { pics.push(null); continue; }
    const b = alphaBox(pic);
    if (b) box = box ? { x0: Math.min(box.x0, b.x0), y0: Math.min(box.y0, b.y0), x1: Math.max(box.x1, b.x1), y1: Math.max(box.y1, b.y1) } : b;
    pics.push(toCanvas(pic));
  }
  if (!box) box = { x0: 0, y0: 0, x1: cw * 2, y1: ch * 2 };
  const pad = Math.round(cw * 0.1), bx = Math.max(0, box.x0 - pad), by = Math.max(0, box.y0 - pad);
  const bw = Math.min(cw * 2, box.x1 + pad) - bx, bh = Math.min(ch * 2, box.y1 + pad) - by;
  const fitW = trail ? Math.round(cw * 0.6) : cw, fit = Math.min(fitW / bw, ch / bh);
  const dw = Math.round(bw * fit), dh = Math.round(bh * fit);
  for (let i = 0; i < pics.length; i++) {
    let x, y;
    if (trail) {
      x = gap * 1.5 + i * step; y = head + gap;
      g.globalAlpha = 0.4 + 0.6 * (i / Math.max(1, times.length - 1));
    } else {
      const c = i % gridCols(), r = Math.floor(i / gridCols());
      x = gap + c * (cw + gap); y = head + r * (ch + lab + gap);
      if (col) { g.fillStyle = dark ? 'rgb(255 255 255 / .04)' : 'rgb(0 0 0 / .04)'; g.beginPath(); g.roundRect(x, y, cw, ch, Math.round(cw * 0.04)); g.fill(); }
    }
    const ox = trail ? x : x + Math.round((cw - dw) / 2), oy = y + (ch - dh);
    if (pics[i]) g.drawImage(pics[i], bx, by, bw, bh, ox, oy, dw, dh);
    g.globalAlpha = 1;
    if (!trail || i === 0 || i === times.length - 1) {
      g.fillStyle = soft; g.font = `${Math.round(cw * 0.052)}px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif`;
      g.fillText(`${times[i].toFixed(2)} s`, trail ? x + Math.round(cw * 0.05) : x + 6, y + ch + Math.round(cw * 0.085));
    }
  }
  onStep?.(1);
  return cv;
}
const sheetSamples = () => Math.max(32, Math.min(256, Math.round((settings.export.samples || 512) / 3)));

async function renderSheetFile(onStep) {
  S.playing = false;
  ctx.syncTimeline();
  const cv = await drawSheet(1, sheetSamples(), onStep);
  const bytes = await blobBytes(cv, ex.fmt, ex.quality);
  return { png: bytes, name: fileName(cv.width, cv.height, `sheet-${ex.frames}`), width: cv.width, height: cv.height };
}

/* ------------------------------------------------------------ saving */

const raw = (cmd, bytes, headers) => ctx.invoke(cmd, bytes, { headers: Object.fromEntries(Object.entries(headers).map(([k, v]) => [k, encodeURIComponent(v)])) });

/** Exports with the choices as they are now: a picture, or a sheet. Asks where to save. */
export async function exportPicture() {
  if (!S.loaded || S.exporting) return;
  if (S.mode === 'video') { ctx.video?.exportVideo?.(); return; }
  if (S.mode === 'thumbnail') { ctx.thumb?.exportPng?.(); return; }
  await loadExport();
  if (ex.type === 'sheet' && S.clipIndex < 0) { ctx.toast('Pick an animation first, a sheet shows its frames.'); return; }
  exporting(true);
  ctx.busy('Rendering 0%');
  try {
    const step = (p) => ctx.busy(`Rendering ${Math.round(p * 100)}%`);
    const res = ex.type === 'sheet' ? await renderSheetFile(step) : await renderPng(step);
    ctx.busy('Saving');
    const saved = await raw('save_png', res.png, { 'x-name': res.name, 'x-ext': ex.fmt });
    if (saved) { S.lastExport = saved; ctx.toast('Saved ' + saved.split(/[\\/]/).pop(), '', { label: 'Show in folder', run: () => ctx.invoke('show_file', { path: saved }) }); }
    return saved;
  } catch (err) {
    console.error(err);
    ctx.toast('Export failed: ' + (err.message || err), 'error');
  } finally {
    exporting(false);
    ctx.busy(null);
    ctx.touchPreviews?.();
  }
}
ctx.exportPicture = exportPicture;

/** Puts the current picture on the clipboard (as a PNG, on the chosen background). */
export async function copyPicture() {
  if (!S.loaded || S.exporting || S.mode !== 'picture') return;
  await loadExport();
  exporting(true);
  ctx.busy('Rendering 0%');
  try {
    let canvas;
    if (ex.type === 'sheet' && S.clipIndex >= 0) canvas = await drawSheet(1, sheetSamples(), (p) => ctx.busy(`Rendering ${Math.round(p * 100)}%`));
    else {
      const [w, h] = ctx.exportSize();
      S.playing = false;
      const pic = await ctx.engine.renderStill(w, h, settings.export.samples, (p) => ctx.busy(`Rendering ${Math.round(p * 100)}%`), !!settings.export.trim);
      canvas = onBack(toCanvas(pic), pic.width, pic.height);
    }
    const blob = await new Promise((res) => canvas.toBlob(res, 'image/png'));
    await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
    ctx.toast('Copied the picture');
  } catch (err) {
    console.error(err);
    ctx.toast('Could not copy the picture: ' + (err.message || err), 'error');
  } finally {
    exporting(false);
    ctx.busy(null);
    ctx.touchPreviews?.();
  }
}
ctx.copyPicture = copyPicture;

/* ------------------------------------------------------------ the dialog */

/** A choice of one in the panels' style: [[value, label], ...]; `get`/`set` read and write the choice. */
function choice(host, label, items, get, set, { id } = {}) {
  const g = ui.el('div', { class: 'group' }, [ui.el('h3', { text: label })]);
  const row = ui.el('div', { class: 'seg full', role: 'radiogroup', 'aria-label': label });
  const paint = () => { for (const b of row.children) { const on = b.dataset.v === String(get()); b.classList.toggle('on', on); b.setAttribute('aria-checked', String(on)); } };
  for (const [v, text, tip] of items) row.append(ui.el('button', { type: 'button', role: 'radio', 'data-v': String(v), text, title: tip || null, onclick: () => { set(v); } }));
  g.paint = paint; paint();
  if (id) g.id = id;
  g.append(row);
  host.append(g);
  return g;
}

let dlg = null;
export async function openExport() {
  if (!S.loaded || S.exporting || dlg) return;
  if (S.mode === 'video') { ctx.video?.exportVideo?.(); return; }
  if (S.mode === 'thumbnail') { ctx.thumb?.exportPng?.(); return; }
  await loadExport();
  const d = dlg = ui.sheet('Export', { size: '', cls: 'vexport', onClose: () => { dlg = null; stopped = true; clearTimeout(timer); ctx.touchPreviews?.(); }, onEnter: () => go.click() });
  let stopped = false, timer = 0, run = 0;
  const groups = [];
  const refresh = () => { for (const g of groups) g.paint?.(); sync(); drawPreview(); };
  const change = (fn) => (v) => { fn(v); save(); refresh(); };

  /* ----- the preview: the picture's own shape, on the background it will have ----- */
  const view = ui.el('canvas', { width: 16, height: 9, 'aria-label': 'Preview' });
  const waiting = ui.el('span', { class: 'vturn-state' }, [ui.el('span', { class: 'spin' }), ui.el('span', { text: 'Drawing the preview' })]);
  const stage = ui.el('div', { class: 'vex-stage' }, [view, waiting]);
  const note = ui.el('p', { class: 'vex-sum' });
  const left = ui.el('div', { class: 'vex-left' }, [stage, note]);
  const right = ui.el('div', { class: 'vex-right' });
  d.body.append(ui.el('div', { class: 'vex-cols' }, [left, right]));

  /* ----- the choices ----- */
  const hasClip = S.clipIndex >= 0;
  groups.push(choice(right, 'Type', [['frame', 'Picture'], ['sheet', 'Sheet', hasClip ? 'A contact sheet of the animation' : 'Pick an animation first']], () => ex.type, change((v) => { ex.type = (v === 'sheet' && !hasClip) ? 'frame' : v; })));
  groups.push(choice(right, 'Format', [['png', 'PNG'], ['jpg', 'JPEG'], ['webp', 'WebP']], () => ex.fmt, change((v) => { ex.fmt = v; if (v === 'jpg' && ex.bg === 'transparent') ex.bg = 'stage'; })));
  const q = ui.el('div', { class: 'vex-q' });
  ui.slider(q, 'Quality', ex, 'quality', { min: 50, max: 100, step: 1, unit: '%', onChange: () => { save(); sync(); }, title: 'How much the file is squeezed. Lower is smaller, higher is cleaner' });
  right.append(q);
  groups.push(choice(right, 'Background', [['transparent', 'Transparent', 'Nothing behind the character (PNG and WebP)'], ['stage', 'Stage', 'The dark the view shows'], ['color', 'Colour', 'A solid colour']], () => ex.bg, change((v) => { ex.bg = v; if (v === 'transparent' && ex.fmt === 'jpg') ex.fmt = 'png'; })));
  const colRow = ui.el('div', { class: 'vex-col' });
  ui.color(colRow, 'Colour', ex, 'color', { onChange: () => { save(); sync(); drawPreviewSoon(); } });
  right.append(colRow);
  const shapes = [...Object.keys(SHAPES).map((k) => [k, k]), ['custom', 'Custom']];
  groups.push(choice(right, 'Shape', shapes, () => (ex.custom ? 'custom' : ex.shape), change((v) => { if (v === 'custom') ex.custom = true; else { ex.custom = false; ex.shape = v; } applySize(); }), { id: 'ex-shape' }));
  const sizes = [['hd', 'HD'], ['2k', '2K'], ['4k', '4K'], ['custom', 'Custom']];
  const sizeG = choice(right, 'Size', sizes, () => (ex.custom ? 'custom' : ex.res), change((v) => { if (v === 'custom') ex.custom = true; else { ex.custom = false; ex.res = v; } applySize(); }), { id: 'ex-size' });
  groups.push(sizeG);
  // typed size: width and height, kept inside what the card can draw
  const maxSide = Math.min(MAX_SIDE, ctx.engine?.info?.().maxSize || MAX_SIDE);
  const num = (key, label) => {
    const inp = ui.el('input', { type: 'number', min: 64, max: maxSide, step: 1, 'aria-label': label, class: 'vex-num' });
    inp.addEventListener('keydown', (e) => e.stopPropagation());
    const box = ui.el('label', { class: 'ctl box vex-dim' }, [ui.el('span', { class: 'lbl', text: label }), inp]);
    const paint = () => { if (document.activeElement !== inp) inp.value = String(ex[key]); };
    inp.addEventListener('change', () => { ex[key] = Math.max(64, Math.min(maxSide, Math.round(Number(inp.value) || 64))); ex.custom = true; inp.value = String(ex[key]); applySize(); save(); refresh(); });
    box.paint = paint; paint();
    return box;
  };
  const dims = ui.el('div', { class: 'vex-dims' }, [num('cw', 'Width'), num('ch', 'Height')]);
  right.append(dims);
  groups.push({ paint: () => { for (const n of dims.children) n.paint(); } });
  const sheetBox = ui.el('div', { class: 'vex-sheet' });
  groups.push(choice(sheetBox, 'Layout', [['grid', 'Grid', 'Frames in rows'], ['trail', 'Trail', 'Frames overlapping along a line']], () => ex.layout, change((v) => { ex.layout = v; })));
  groups.push(choice(sheetBox, 'Frames', [[8, '8'], [12, '12'], [16, '16']], () => ex.frames, change((v) => { ex.frames = v; })));
  right.append(sheetBox);
  const more = ui.el('div', { class: 'group vex-more' });
  ui.toggle(more, 'Trim empty space', settings.export, 'trim', { onChange: () => { saveSettings(settings); ctx.engine?.setSettings(JSON.stringify(settings)); drawPreviewSoon(); }, title: 'Crops the picture tightly around the character' });
  ui.select(more, 'Light quality', settings.export, 'samples', [[128, 'Draft', 'Fast'], [512, 'High'], [1536, 'Best', 'Slow']], { onChange: () => { saveSettings(settings); ctx.engine?.setSettings(JSON.stringify(settings)); }, title: 'How clean the light is. Higher takes longer' });
  right.append(more);

  /* ----- footer: the other exports, then Export ----- */
  const ghost = (label, icon, fn, tip) => ui.el('button', { type: 'button', 'data-icon': icon, text: label, title: tip, onclick: () => { d.close(); setTimeout(fn, 160); } });
  const go = ui.el('button', { type: 'button', class: 'primary', 'data-icon': 'image-down', text: 'Export picture', onclick: async () => { d.close(); setTimeout(() => exportPicture(), 160); } });
  d.foot.append(
    ghost('All poses…', 'folder-open', () => ctx.exportBatch(), 'Export all poses\nEvery pose shown in the list, at its best frame, into a folder you pick'),
    ghost('Turntable…', 'rotate-ccw', () => ctx.openTurntable(), 'Turntable\nA looping video of the camera going once around the character'),
    ui.el('span', { class: 'grow' }),
    ui.el('button', { type: 'button', text: 'Close', onclick: () => d.close() }), go);

  function sync() {
    const sheet = ex.type === 'sheet';
    right.querySelector('.vex-sheet').hidden = !sheet;
    q.hidden = ex.fmt === 'png';
    colRow.hidden = ex.bg !== 'color';
    dims.hidden = !ex.custom;
    for (const b of right.querySelectorAll('#ex-size button, #ex-shape button')) b.disabled = false;
    const tr = right.querySelector('[data-v="transparent"]'); if (tr) tr.disabled = ex.fmt === 'jpg';
    more.querySelector('.ctl.check').hidden = sheet;
    go.textContent = sheet ? 'Export sheet' : 'Export picture';
    go.dataset.icon = sheet ? 'grid' : 'image-down';
    note.textContent = summary();
    const [w, h] = sheet ? sheetSize(1) : pictureSize();
    stage.style.aspectRatio = `${w} / ${h}`;
    const k = Math.min(1, 300 / Math.max(1, h)) ;
    stage.style.width = `${Math.round(Math.min(380, Math.max(120, w * Math.min(k, 380 / w))))}px`;
    const col = backColour();
    stage.style.setProperty('--vex-back', col || '');
    stage.classList.toggle('see', !col);
  }

  /* ----- the live preview: the real render, small ----- */
  function drawPreviewSoon() { clearTimeout(timer); timer = setTimeout(drawPreview, 250); }
  async function drawPreview() {
    clearTimeout(timer);
    const mine = ++run;
    waiting.hidden = false;
    try {
      if (ex.type === 'sheet' && hasClip) {
        const [fw] = sheetSize(1), kk = Math.min(0.5, 460 / fw);
        const cv = await drawSheet(kk, 12, null, () => stopped || mine !== run);
        if (!cv || mine !== run) return;
        fit(cv);
      } else {
        const [w, h] = ctx.exportSize(), s = Math.min(1, 560 / Math.max(w, h));
        const pw = Math.max(16, Math.round(w * s)), ph = Math.max(16, Math.round(h * s));
        const pic = await ctx.engine.renderStill(pw, ph, 24, null, !!settings.export.trim);
        if (stopped || mine !== run) return;
        fit(toCanvas(pic));
      }
    } catch (e) { console.info('export preview:', e); }
    if (mine === run) waiting.hidden = true;
  }
  function fit(cv) {
    view.width = cv.width; view.height = cv.height;
    const g = view.getContext('2d');
    g.clearRect(0, 0, view.width, view.height);
    g.drawImage(cv, 0, 0);
    if (ex.type !== 'sheet') stage.style.aspectRatio = `${cv.width} / ${cv.height}`;
  }
  sync();
  d.show();
  drawPreview();
}
ctx.openExport = openExport;
ctx.exportSummary = summary;
ctx.exportFormatLine = () => summary().split(' · ').slice(1, 3).join(' · ');
ctx.loadExport = loadExport;

/** Every pose shown in the list (search and filter apply), each at its best frame, into one folder. Asks first
 *  (it can be many), and the busy card has Stop: the picture being rendered finishes, the rest are skipped. */
export async function exportBatch() {
  if (!S.loaded || S.exporting) return;
  const list = S.clips.filter((c) => c.shown !== false);
  if (!list.length) { ctx.toast('No pose is shown in the list. Clear the search first.'); return; }
  const [w, h] = ctx.exportSize();
  const filtered = list.length < S.clips.length;
  const go = await ui.confirm({
    title: `Export ${list.length} pose${list.length === 1 ? '' : 's'}`,
    text: `Each pose at its best frame, ${w} × ${h}, as PNG files in a folder you pick next.`,
    detail: filtered ? `Only the poses shown in the list. ${S.clips.length - list.length} more are hidden by the search or the filter.` : null,
    ok: 'Choose folder…', icon: 'folder-open',
  });
  if (!go) return;
  const dir = await ctx.invoke('pick_export_folder').catch((e) => { ctx.toast(String(e), 'error'); return null; });
  if (!dir) return;
  const keep = { index: S.clipIndex, time: S.time };
  exporting(true);
  let done = 0, stopped = false;
  const written = [];
  try {
    for (const c of list) {
      if (stopped) break;
      S.clipIndex = c.index;
      S.time = c.best ?? c.duration / 2;
      ctx.engine.setClip(c.index, S.time);
      await nextFrame();
      ctx.busy(`Pose ${done + 1} of ${list.length} · 0%`);
      busyStop(() => { stopped = true; });
      const res = await renderBatchPng((p) => ctx.busy(`Pose ${done + 1} of ${list.length} · ${Math.round(((done + p) / list.length) * 100)}%`));
      written.push(await raw('write_png', res.png, { 'x-dir': dir, 'x-name': res.name }));
      done++;
    }
    const n = `${done} picture${done === 1 ? '' : 's'}`;
    if (done) ctx.toast(stopped ? `Stopped. Saved ${n} of ${list.length}.` : `Saved ${n}`, '', { label: 'Show in folder', run: () => ctx.invoke('show_file', { path: written[0] }) });
    else ctx.toast('Stopped. No picture was saved.');
  } catch (err) {
    console.error(err);
    ctx.toast(`Export stopped after ${done} picture${done === 1 ? '' : 's'}: ${err.message || err}`, 'error');
  } finally {
    busyStop(null);
    exporting(false);
    ctx.busy(null);
    ctx.selectAnimation(keep.index, keep.time);
  }
  return written;
}
ctx.exportBatch = exportBatch;
