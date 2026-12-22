// Turntable: the camera goes once around the character and every step is rendered into a looping MP4, a
// transparent MOV or a GIF, through the same encoder as Video (no After Effects). The light keeps its place
// relative to the camera, so it reads as the character turning on a stand.
import { ctx } from './core.js';
import { settings, getKey, setKey } from './settings.js';

const S = ctx.state;
const KEY = 'turntable';
const opts = { fps: 30, seconds: 6, dir: 'left', format: 'mp4', back: 'black', idle: false, quality: 48, frame: 'body' };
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
  const row = ui.el('div', { class: 'seg full', role: 'radiogroup', 'aria-label': label });
  const paint = () => { for (const b of row.children) { const on = b.dataset.v === String(opts[key]); b.classList.toggle('on', on); b.setAttribute('aria-checked', String(on)); } };
  for (const [v, text] of items) {
    row.append(ui.el('button', { type: 'button', role: 'radio', 'data-v': String(v), text, onclick: () => { opts[key] = v; paint(); onPick?.(); } }));
  }
  paint();
  g.append(row);
  host.append(g);
  return g;
}

/* ------------------------------------------------------------ the camera it goes round with */

/**
 * Where the turn starts: the picture's own camera, or (Whole body, the default) the same direction framed so the
 * whole character fits. The picture's camera is left as it was.
 */
function startCamera() {
  const engine = ctx.engine, cam = engine.camera();
  if (opts.frame === 'picture' || !engine.frameOnPose) return cam;
  try {
    engine.frameOnPose('Full body', false);
    return engine.camera();
  } catch (e) { console.info('turntable framing:', e); return cam; } finally { engine.setCamera(...cam.eye, ...cam.target); }
}

/* ------------------------------------------------------------ the preview: a few light frames going round */

const PREVIEW_FRAMES = 24;
/**
 * Renders PREVIEW_FRAMES small frames once around (2 samples, no idle) into ImageData, the camera put back after
 * each run. stop() ends it early; done resolves when the camera is back.
 */
function renderPreview(w, h, onFrame) {
  const engine = ctx.engine, cam = engine.camera(), from = startCamera();
  const [ex, ey, ez] = from.eye, [tx, ty, tz] = from.target, dx = ex - tx, dz = ez - tz;
  let stopped = false;
  const done = (async () => {
    try {
      for (let f = 0; f < PREVIEW_FRAMES && !stopped; f++) {
        const a = 2 * Math.PI * f / PREVIEW_FRAMES, c = Math.cos(a), s = Math.sin(a);
        engine.setCamera(tx + dx * c - dz * s, ey, tz + dx * s + dz * c, tx, ty, tz);
        const pic = await engine.renderStill(w, h, 2, null, false);
        if (stopped) break;
        onFrame(f, new ImageData(new Uint8ClampedArray(pic.pixels.buffer, pic.pixels.byteOffset, pic.pixels.byteLength), pic.width, pic.height));
      }
    } catch (e) { console.info('turntable preview:', e); } finally { engine.setCamera(...cam.eye, ...cam.target); ctx.touchPreviews?.(); }
  })();
  return { stop() { stopped = true; return done; }, done };
}

let running = false;

export async function openTurntable() {
  if (!S.loaded || S.exporting || running) return;
  Object.assign(opts, (await getKey(KEY)) || {});
  const { openSheet, hint } = await import('../video.js');
  const ui = ctx.ui;
  let abort = null, preview = null, timer = 0;
  const d = openSheet(ctx, 'Turntable', {
    cls: 'vturn', enter: true,
    text: 'The camera goes once around the character. The video loops, so it can play on repeat.',
    onClose: () => { abort?.abort(); clearInterval(timer); preview?.stop(); },
  });

  /* ----- the preview: the export's own shape (the box is that shape too), on the background it will have ----- */
  const [ew, eh] = ctx.exportSize();
  // at most STAGE_H tall and the dialog's width wide; drawn a little under the box's size to stay quick
  const STAGE_H = 324;
  const pw = Math.max(2, Math.round(Math.min(512, STAGE_H * ew / eh) / 2) * 2), ph = Math.max(2, Math.round(pw * eh / ew / 2) * 2);
  const view = ui.el('canvas', { width: pw, height: ph });
  const loadText = ui.el('span', { text: 'Drawing the preview' });
  const loading = ui.el('span', { class: 'vturn-state' }, [ui.el('span', { class: 'spin' }), loadText]);
  const stage = ui.el('div', { class: 'vturn-stage', 'aria-label': 'Preview' }, [view, loading]);
  stage.style.aspectRatio = `${ew} / ${eh}`;
  stage.style.width = `min(100%, ${Math.round(STAGE_H * ew / eh)}px)`;
  d.body.append(stage);
  let frames = new Array(PREVIEW_FRAMES).fill(null);
  const g = view.getContext('2d');
  let k = 0;
  const step = () => {
    // turning to the left the frames run forwards, to the right backwards
    const ready = frames.filter(Boolean).length;
    if (ready < PREVIEW_FRAMES) return;
    k = (k + (opts.dir === 'left' ? 1 : PREVIEW_FRAMES - 1)) % PREVIEW_FRAMES;
    g.putImageData(frames[k], 0, 0);
  };
  const pace = () => { clearInterval(timer); timer = setInterval(step, (opts.seconds * 1000) / PREVIEW_FRAMES); };
  const paintStage = () => {
    const [r, gg, b] = BACKS[opts.back] || BACKS.black;
    stage.style.setProperty('--vturn-back', opts.format === 'mp4' ? `rgb(${r} ${gg} ${b})` : '');
    stage.classList.toggle('see', opts.format !== 'mp4');
  };

  /* ----- the choices: how it moves on the left, what comes out on the right ----- */
  const cols = [ui.el('div', { class: 'vcol' }), ui.el('div', { class: 'vcol' })];
  d.body.append(ui.el('div', { class: 'vcols' }, cols));
  const where = ui.el('span', { class: 'vwhere' });
  const info = () => {
    const [w, h] = size();
    where.textContent = `${w} × ${h} · ${opts.seconds * opts.fps} frames`;
    backs.hidden = opts.format !== 'mp4';
    note.hidden = opts.format === 'mp4';
    paintStage();
  };
  choice(ui, cols[0], 'Length', 'seconds', [[4, '4 s'], [6, '6 s'], [8, '8 s'], [12, '12 s']], () => { info(); pace(); });
  choice(ui, cols[0], 'Turn', 'dir', [['left', 'Left'], ['right', 'Right']]);
  choice(ui, cols[0], 'Framing', 'frame', [['body', 'Whole body'], ['picture', "Picture's camera"]], () => startPreview());
  const idleWrap = ui.el('div', { class: 'group' });
  ui.toggle(idleWrap, 'Play the idle', opts, 'idle', { title: 'Play the idle while it turns\nThe pose moves too. The loop can jump a little where the idle starts over' });
  if (S.clipIndex >= 0) cols[0].append(idleWrap);
  choice(ui, cols[1], 'Format', 'format', [['mp4', 'MP4'], ['mov', 'MOV'], ['gif', 'GIF']], info);
  const backs = choice(ui, cols[1], 'Background', 'back', [['black', 'Black'], ['grey', 'Grey'], ['white', 'White'], ['green', 'Green']], paintStage);
  const note = hint(ui, 'MOV and GIF keep the background see-through.');
  note.classList.add('vturn-note');
  cols[1].append(note);
  choice(ui, cols[1], 'Frame rate', 'fps', [[30, '30 fps'], [60, '60 fps']], () => { info(); });
  choice(ui, cols[1], 'Quality', 'quality', [[16, 'Draft'], [48, 'High'], [128, 'Best']]);

  /* ----- the footer: the size, Cancel, Export; while it renders, its progress in their place ----- */
  const pFill = ui.el('span', { class: 'fill' }), pText = ui.el('span', { class: 'lbl' }), pVal = ui.el('span', { class: 'val' });
  const progress = ui.el('div', { class: 'ctl box vprogress', role: 'progressbar', 'aria-valuemin': '0', 'aria-valuemax': '100', hidden: true }, [pFill, pText, pVal]);
  const cancel = ui.el('button', { type: 'button', text: 'Cancel', onclick: () => (abort ? (abort.abort(), cancel.disabled = true, pText.textContent = 'Stopping') : d.close()) });
  const go = ui.el('button', { type: 'button', class: 'primary', 'data-icon': 'clapperboard', text: 'Export turntable' });
  d.foot.append(where, progress, cancel, go);
  info();

  go.addEventListener('click', async () => {
    setKey(KEY, { ...opts });
    const check = await ctx.invoke('video_check').catch(() => ({ ffmpeg: false }));
    if (!check.ffmpeg) { ctx.toast('ffmpeg was not found on this PC. Install it (for example: winget install ffmpeg) and start the app again.', 'error'); return; }
    const [w, h] = size();
    const name = [clean(S.modelLabel) || 'skin', 'turntable', `${w}x${h}`].join('_') + '.' + opts.format;
    const out = await ctx.invoke('pick_save', { name, ext: opts.format });
    if (!out) return;
    // the preview turns the same camera: it stops and puts the camera back first
    clearInterval(timer);
    await preview?.stop();
    abort = new AbortController();
    for (const b of d.body.querySelectorAll('button, input')) b.disabled = true;
    d.sheet.classList.add('busy');
    go.hidden = true; where.hidden = true;
    progress.hidden = false;
    cancel.textContent = 'Stop';
    const show = (text, f, val = '') => {
      pText.textContent = text; pVal.textContent = val; pFill.style.width = f * 100 + '%';
      progress.setAttribute('aria-valuenow', String(Math.floor(f * 100)));
      progress.classList.toggle('busy', f === 0 || f === 1);
      ctx.busy(text);
    };
    let path = null, error = null;
    try { path = await render(out, w, h, abort.signal, show); } catch (e) { error = String(e?.message || e); console.error(e); }
    const stopped = abort.signal.aborted;
    abort = null;
    ctx.busy(null);
    d.close();
    if (path) ctx.toast('Saved ' + path.split(/[\\/]/).pop(), '', { label: 'Show in folder', run: () => ctx.invoke('show_file', { path }) });
    else if (stopped) ctx.toast('Export cancelled.');
    else if (error) ctx.toast('Turntable export failed: ' + error, 'error');
  });
  d.show();

  // the preview draws after the dialog is up; it shows the first frame as soon as there is one. Another framing
  // draws it again.
  async function startPreview() {
    clearInterval(timer);
    const was = preview;
    preview = null;
    await was?.stop();
    if (abort || !d.sheet.isConnected) return;
    frames = new Array(PREVIEW_FRAMES).fill(null);
    k = 0;
    loading.hidden = false;
    const run = preview = renderPreview(pw, ph, (f, img) => {
      if (preview !== run) return;
      frames[f] = img;
      if (f === 0) g.putImageData(img, 0, 0);
      if (frames.every(Boolean)) { loading.hidden = true; stage.classList.add('ready'); pace(); }
    });
  }
  startPreview();
}

async function render(out, w, h, signal, step) {
  const engine = ctx.engine;
  const frames = opts.seconds * opts.fps;
  const cam = engine.camera(), from = startCamera();
  const [, ey] = from.eye, [tx, ty, tz] = from.target;
  const dx = from.eye[0] - tx, dz = from.eye[2] - tz;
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
    const job = await ctx.invoke('video_start', { w, h, fps: opts.fps, format: opts.format, name: 'turntable', key: '', out });
    id = job.id;
    const t0 = performance.now();
    let sending = null;
    for (let f = 0; f < frames; f++) {
      if (signal.aborted) break;
      const a = sign * 2 * Math.PI * f / frames, c = Math.cos(a), s = Math.sin(a);
      engine.setCamera(tx + dx * c - dz * s, ey, tz + dx * s + dz * c, tx, ty, tz);
      if (opts.idle && clip?.duration > 0) engine.setTime((keep.time + f / opts.fps) % clip.duration);
      const pic = await engine.renderStill(w, h, opts.quality, null, false);
      const raw = toFrame(pic.pixels, w, h);
      if (sending) await sending;
      sending = ctx.invoke('video_frame', raw, { headers: { 'x-id': id } });
      const done = f + 1, left = (performance.now() - t0) / done * (frames - done) / 1000;
      step(`Rendering ${Math.floor(done / frames * 100)}%`, done / frames, done > 4 ? (left < 90 ? `${Math.ceil(left)} s left` : `${Math.ceil(left / 60)} min left`) : '');
    }
    if (sending) await sending;
    if (!signal.aborted) step(opts.format === 'gif' ? 'Making the GIF' : 'Finishing the video', 1);
    const end = await ctx.invoke('video_end', { id, cancel: signal.aborted });
    id = null;
    return end.cancelled ? null : end.path;
  } finally {
    if (id) ctx.invoke('video_end', { id, cancel: true }).catch(() => {});
    engine.setCamera(...cam.eye, ...cam.target);
    if (clip) engine.setTime(keep.time);
    S.playing = keep.playing;
    S.exporting = false;
    running = false;
    ctx.emit('exporting', false);
    ctx.touchPreviews?.();
  }
}
ctx.openTurntable = openTurntable;
