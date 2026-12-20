// Turntable: the camera goes once around the character and every step is rendered into a looping MP4, a
// transparent MOV or a GIF, through the same encoder as Video (no After Effects). The light keeps its place
// relative to the camera, so it reads as the character turning on a stand.
import { ctx } from './core.js';
import { settings, getKey, setKey } from './settings.js';

const S = ctx.state;
const FPS = 30;
const KEY = 'turntable';
const opts = { seconds: 6, dir: 'left', format: 'mp4', back: 'black', idle: false, quality: 48 };
const BACKS = { black: [0, 0, 0], grey: [38, 38, 41], white: [255, 255, 255], green: [0, 177, 64] };
const clean = (t) => String(t || '').split('/').pop().replace(/[^a-z0-9]+/gi, '-').replace(/^-|-$/g, '').toLowerCase();

/** The picture's export size; a GIF fits inside 720 px (bigger ones get huge and play badly). */
function size() {
  let [w, h] = ctx.exportSize();
  if (opts.format === 'gif') { const k = Math.min(1, 720 / Math.max(w, h)); w = Math.round(w * k); h = Math.round(h * k); }
  return [w - (w % 2), h - (h % 2)];
}

/** Straight-alpha RGBA, top row first -> what the encoder wants: bottom row first, laid on a colour for MP4. */
function toFrame(px, w, h) {
  const out = new Uint8Array(w * h * 4), row = w * 4;
  for (let y = 0; y < h; y++) out.set(px.subarray((h - 1 - y) * row, (h - y) * row), y * row);
  if (opts.format === 'mp4') {
    const [r, g, b] = BACKS[opts.back] || BACKS.black;
    for (let i = 0; i < out.length; i += 4) {
      const a = out[i + 3] / 255, k = 1 - a;
      out[i] = out[i] * a + r * k; out[i + 1] = out[i + 1] * a + g * k; out[i + 2] = out[i + 2] * a + b * k; out[i + 3] = 255;
    }
  }
  return out;
}

/** A choice of one in the panels' style: [[value, label], ...] */
function choice(ui, host, label, key, items, onPick) {
  const g = ui.el('div', { class: 'group' }, [ui.el('h3', { text: label })]);
  const row = ui.el('div', { class: 'seg full' });
  const paint = () => { for (const b of row.children) b.classList.toggle('on', b.dataset.v === String(opts[key])); };
  for (const [v, text] of items) {
    row.append(ui.el('button', { type: 'button', 'data-v': String(v), text, onclick: () => { opts[key] = v; paint(); onPick?.(); } }));
  }
  paint();
  g.append(row);
  host.append(g);
  return g;
}

let running = false;

export async function openTurntable() {
  if (!S.loaded || S.exporting || running) return;
  Object.assign(opts, (await getKey(KEY)) || {});
  const { openSheet, hint } = await import('../video.js');
  const ui = ctx.ui;
  let abort = null;
  const d = openSheet(ctx, 'Turntable', { cls: 'small', text: 'The camera goes once around the character. The video loops, so it can play on repeat.', onClose: () => abort?.abort() });
  const where = ui.el('span', { class: 'vwhere' });
  const info = () => {
    const [w, h] = size();
    where.textContent = `${w} × ${h} · ${opts.seconds * FPS} frames`;
    backs.hidden = opts.format !== 'mp4';
    note.hidden = opts.format === 'mp4';
  };
  choice(ui, d.body, 'Length', 'seconds', [[4, '4 s'], [6, '6 s'], [8, '8 s'], [12, '12 s']], info).style.marginTop = '0';
  choice(ui, d.body, 'Turn', 'dir', [['left', 'To the left'], ['right', 'To the right']]);
  choice(ui, d.body, 'Format', 'format', [['mp4', 'MP4'], ['mov', 'MOV'], ['gif', 'GIF']], info);
  const backs = choice(ui, d.body, 'Background', 'back', [['black', 'Black'], ['grey', 'Grey'], ['white', 'White'], ['green', 'Green']]);
  const note = hint(ui, 'MOV and GIF keep the background see-through.');
  d.body.append(note);
  choice(ui, d.body, 'Quality', 'quality', [[16, 'Draft'], [48, 'High'], [128, 'Best']]);
  const idleWrap = ui.el('div', { class: 'group' });
  ui.toggle(idleWrap, 'Play the idle while it turns', opts, 'idle', { title: 'The pose moves too. The loop can jump a little where the idle starts over' });
  if (S.clipIndex >= 0) d.body.append(idleWrap);

  const pFill = ui.el('span', { class: 'fill' }), pText = ui.el('span', { class: 'lbl' }), pVal = ui.el('span', { class: 'val' });
  const progress = ui.el('div', { class: 'ctl box vprogress', role: 'progressbar', hidden: true }, [pFill, pText, pVal]);
  progress.style.marginTop = '20px';
  d.body.append(progress);
  const cancel = ui.el('button', { type: 'button', text: 'Cancel', onclick: () => (abort ? abort.abort() : d.close()) });
  const go = ui.el('button', { type: 'button', class: 'primary', 'data-icon': 'clapperboard', text: 'Export turntable' });
  d.foot.append(where, cancel, go);
  info();

  go.addEventListener('click', async () => {
    setKey(KEY, { ...opts });
    const check = await ctx.invoke('video_check').catch(() => ({ ffmpeg: false }));
    if (!check.ffmpeg) { ctx.toast('ffmpeg was not found on this PC. Install it (for example: winget install ffmpeg) and start the app again.', 'error'); return; }
    const [w, h] = size();
    const name = [clean(S.modelLabel) || 'skin', 'turntable', `${w}x${h}`].join('_') + '.' + opts.format;
    const out = await ctx.invoke('pick_save', { name, ext: opts.format });
    if (!out) return;
    abort = new AbortController();
    for (const b of d.body.querySelectorAll('button, input')) b.disabled = true;
    go.hidden = true;
    progress.hidden = false;
    const step = (text, f, val = '') => { pText.textContent = text; pVal.textContent = val; pFill.style.width = f * 100 + '%'; ctx.busy(text); };
    let path = null, error = null;
    try { path = await render(out, w, h, abort.signal, step); } catch (e) { error = String(e?.message || e); console.error(e); }
    const stopped = abort.signal.aborted;
    abort = null;
    ctx.busy(null);
    d.close();
    if (path) ctx.toast('Saved ' + path.split(/[\\/]/).pop(), '', { label: 'Show in folder', run: () => ctx.invoke('show_file', { path }) });
    else if (stopped) ctx.toast('Export cancelled.');
    else if (error) ctx.toast('Turntable export failed: ' + error, 'error');
  });
  d.show();
}

async function render(out, w, h, signal, step) {
  const engine = ctx.engine;
  const frames = opts.seconds * FPS;
  const cam = engine.camera();
  const [ex, ey, ez] = cam.eye, [tx, ty, tz] = cam.target;
  const dx = ex - tx, dz = ez - tz;
  const keep = { time: S.time, playing: S.playing };
  const clip = S.clipIndex >= 0 ? S.clips[S.clipIndex] : null;
  const sign = opts.dir === 'left' ? 1 : -1;
  S.playing = false;
  S.exporting = true;
  ctx.emit('exporting', true);
  running = true;
  let id = null;
  try {
    step('Starting', 0);
    const job = await ctx.invoke('video_start', { w, h, fps: FPS, format: opts.format, name: 'turntable', key: '', out });
    id = job.id;
    const t0 = performance.now();
    let sending = null;
    for (let f = 0; f < frames; f++) {
      if (signal.aborted) break;
      const a = sign * 2 * Math.PI * f / frames, c = Math.cos(a), s = Math.sin(a);
      engine.setCamera(tx + dx * c - dz * s, ey, tz + dx * s + dz * c, tx, ty, tz);
      if (opts.idle && clip?.duration > 0) engine.setTime((keep.time + f / FPS) % clip.duration);
      const pic = await engine.renderStill(w, h, opts.quality, null, false);
      const raw = toFrame(pic.pixels, w, h);
      if (sending) await sending;
      sending = ctx.invoke('video_frame', raw, { headers: { 'x-id': id } });
      const done = f + 1, left = (performance.now() - t0) / done * (frames - done) / 1000;
      step(`Frame ${done} of ${frames}`, done / frames, done > 4 ? (left < 90 ? `${Math.ceil(left)} s left` : `${Math.ceil(left / 60)} min left`) : '');
    }
    if (sending) await sending;
    if (!signal.aborted) step(opts.format === 'gif' ? 'Making the GIF' : 'Finishing the video', 1);
    const end = await ctx.invoke('video_end', { id, cancel: signal.aborted });
    id = null;
    return end.cancelled ? null : end.path;
  } finally {
    if (id) ctx.invoke('video_end', { id, cancel: true }).catch(() => {});
    engine.setCamera(ex, ey, ez, tx, ty, tz);
    if (clip) engine.setTime(keep.time);
    S.playing = keep.playing;
    S.exporting = false;
    running = false;
    ctx.emit('exporting', false);
    ctx.touchPreviews?.();
  }
}
ctx.openTurntable = openTurntable;
