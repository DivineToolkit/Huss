// Timeline under the picture: play / pause, frame steps, best frame, scrubbing and the filmstrip (app.js timeline).
// In Video mode W2's studio takes the timeline over by setting ctx.videoTimeline = { time, length, name, rate,
// playing, busy, aspect, togglePlay(), step(dir), scrub(p), frameAt(p, w, h) }.
import { icon } from './icons.js';
import { ctx, $, nextFrame, prettyName, putPixels } from './core.js';
import * as ui from './ui.js';

const S = ctx.state;
const clip = () => (S.clipIndex >= 0 ? S.clips[S.clipIndex] : null);
const vt = () => (S.mode === 'video' ? ctx.videoTimeline : null);

export function setTime(t) {
  const c = clip();
  if (!c) return;
  S.time = Math.min(Math.max(t, 0), c.duration);
  ctx.engine.setTime(S.time);
  ctx.emit('pose');
  syncTimeline();
}
ctx.setTime = setTime;

ctx.tickPlayback = (ms) => {
  const c = clip();
  if (!S.playing || !c || S.mode !== 'picture') return;
  let t = S.time + Math.min(0.1, ms / 1000);
  if (t > c.duration) t = c.duration > 0 ? t % c.duration : 0;
  S.time = t;
  ctx.engine.setTime(t);
  ctx.emit('pose');
  syncTimeline();
};

export function togglePlay() {
  if (vt()) { vt().togglePlay?.(); syncTimeline(); return; }
  const c = clip();
  if (!c) return;
  if (!S.playing && S.time >= c.duration - 1e-4) S.time = 0;
  S.playing = !S.playing;
  if (S.playing && S.poseMode) ctx.setPoseMode(false);
  if (!S.playing) { ctx.generateStripSoon(); ctx.touchPreviews?.(); }
  syncTimeline();
}
export function stepFrame(dir) {
  if (vt()) { for (let i = 0; i < Math.abs(dir); i++) vt().step?.(Math.sign(dir)); syncTimeline(); return; }
  const c = clip();
  if (!c) return;
  S.playing = false;
  setTime(S.time + dir / (c.fps || 30));
}
export function jumpToBest() {
  const c = clip();
  if (S.mode !== 'picture' || !c || c.best == null) return;
  S.playing = false;
  setTime(c.best);
}
Object.assign(ctx, { togglePlay, stepFrame, jumpToBest });

const fmtTime = (x) => String(Math.floor(x / 60)).padStart(2, '0') + ':' + (x % 60).toFixed(2).padStart(5, '0');

export function syncTimeline(rebuild = false) {
  let t = 0, dur = 0, name = '', meta = '', rate = '', playing = S.playing;
  const v = vt();
  const c = clip();
  if (v) { t = v.time; dur = v.length; name = v.name || ''; rate = v.rate || ''; meta = v.meta || ''; playing = v.playing; }
  else if (c) {
    t = S.time; dur = c.duration;
    const fps = c.fps || 30, frames = Math.max(1, Math.round(dur * fps));
    name = prettyName(c.name); meta = `Frame ${Math.round(t * fps)} of ${frames}`; rate = `${Math.round(fps)} fps`;
  } else if (S.loaded) name = 'Rest pose';
  const active = dur > 0;
  $('track').classList.toggle('off', !active);
  $('clip-name').textContent = name;
  $('clip-meta').textContent = meta;
  $('clip-rate').textContent = rate;
  $('time-label').textContent = active ? `${fmtTime(t)} / ${fmtTime(dur)}` : '';
  const p = active ? Math.min(1, Math.max(0, t / dur)) : 0;
  // the 2px playhead stays whole at both ends of the track
  $('phl').style.left = `calc(${p * 100}% - ${p * 2}px)`; $('past').style.width = p * 100 + '%';
  $('phl').hidden = !active;
  const best = !v && c?.best != null && active;
  $('best-mark').hidden = !best;
  if (best) { $('best-mark').style.left = (c.best / dur) * 100 + '%'; $('best-mark').title = `Best frame · ${c.best.toFixed(2)} s`; }
  $('btn-best').disabled = !best;
  $('btn-best').hidden = !best; // nothing to jump to (Video mode, or a clip without a best frame): no dead button
  const play = $('btn-play');
  for (const id of ['btn-prev', 'btn-play', 'btn-next']) $(id).disabled = !active || !!v?.busy;
  if (play.dataset.icon !== (playing ? 'pause' : 'play')) {
    play.dataset.icon = playing ? 'pause' : 'play';
    play.replaceChildren(icon(play.dataset.icon, 16));
    play.setAttribute('aria-label', playing ? 'Pause' : 'Play');
    play.dataset.tip = playing ? 'Pause (Space)' : 'Play (Space)';
  }
  if (rebuild) generateStrip();
}
ctx.syncTimeline = syncTimeline;

function scrubTo(p) {
  if (vt()) { vt().scrub?.(p); syncTimeline(); return; }
  S.playing = false;
  const c = clip();
  if (c) setTime(p * c.duration);
}
{
  const tr = $('track');
  const at = (e) => { const r = tr.getBoundingClientRect(); return Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)); };
  tr.addEventListener('pointerdown', (e) => { if (e.button) return; tr.setPointerCapture(e.pointerId); tr.dataset.drag = '1'; scrubTo(at(e)); });
  tr.addEventListener('pointermove', (e) => { if (tr.dataset.drag) scrubTo(at(e)); showHover(at(e)); });
  tr.addEventListener('pointerleave', () => { $('hover-line').hidden = true; });
  const end = () => { if (tr.dataset.drag) { delete tr.dataset.drag; ctx.generateStripSoon(); ctx.touchPreviews?.(); ctx.recordHistory?.(); } };
  tr.addEventListener('pointerup', end); tr.addEventListener('pointercancel', end);
  $('best-mark').addEventListener('pointerdown', (e) => { e.stopPropagation(); jumpToBest(); });
  new ResizeObserver(() => ctx.generateStripSoon()).observe(tr);
}
$('btn-play').addEventListener('click', togglePlay);
$('btn-prev').addEventListener('click', () => stepFrame(-1));
$('btn-next').addEventListener('click', () => stepFrame(1));
$('btn-best').addEventListener('click', jumpToBest);

/** A faint line under the pointer with the frame (or time) it would jump to. */
function showHover(p) {
  const line = $('hover-line'), v = vt(), c = clip();
  const dur = v ? v.length : c?.duration || 0;
  if (!(dur > 0)) { line.hidden = true; return; }
  const t = p * dur;
  $('hover-tag').textContent = v ? fmtTime(t) : String(Math.round(t * (c.fps || 30)));
  line.hidden = false;
  line.style.left = `calc(${p * 100}% - ${p * 2}px)`;
  line.classList.toggle('flip', p > 0.9);
}

/** Home / End: the first or last frame. */
export function jumpTo(end) {
  if (vt()) { vt().scrub?.(end ? 1 : 0); syncTimeline(); return; }
  const c = clip();
  if (!c) return;
  S.playing = false;
  setTime(end ? c.duration : 0);
  ctx.generateStripSoon(); ctx.touchPreviews?.();
}
ctx.jumpTo = jumpTo;

/* ------------------------------------------------------------ filmstrip (<= 24 small renders along the clip) */

let stripToken = 0, stripTimer = 0;
const STRIP_WIDE = 256;
function alphaBox(pic) {
  const { pixels: d, width, height } = pic;
  let x0 = width, y0 = height, x1 = -1, y1 = -1;
  for (let y = 0; y < height; y++) for (let x = 0; x < width; x++) {
    if (d[(y * width + x) * 4 + 3] > 24) { if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y; }
  }
  return x1 < 0 ? null : { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1, cx: (x0 + x1 + 1) / 2 };
}
ctx.generateStripSoon = () => { clearTimeout(stripTimer); stripTimer = setTimeout(generateStrip, 500); };
async function generateStrip() {
  const token = ++stripToken;
  const strip = $('strip');
  if (vt()?.frameAt && strip.clientWidth) { videoStrip(token, strip); return; }
  const width = strip.clientWidth;
  const count = Math.max(4, Math.min(24, Math.floor(width / 56)));
  const c = clip();
  if (S.mode !== 'picture' || !c || !width || !ctx.engine) { strip.replaceChildren(...Array.from({ length: count }, () => ui.el('span', { class: 'blank' }))); return; }
  const h = strip.clientHeight || 36, w = Math.max(32, Math.round(width / count));
  const canvases = Array.from({ length: count }, () => ui.el('canvas', { width: w * 2, height: h * 2 }));
  strip.replaceChildren(...canvases);
  const src = ui.el('canvas', { width: STRIP_WIDE, height: STRIP_WIDE });
  for (let i = 0; i < count; i++) {
    while (S.exporting || S.playing || S.orbiting) { await nextFrame(); if (token !== stripToken) return; }
    if (token !== stripToken || clip() !== c) return;
    const pic = await Promise.resolve().then(() => ctx.engine.renderStripFrame((c.duration * (i + 0.5)) / count, STRIP_WIDE, STRIP_WIDE, 2)).catch(() => null);
    if (token !== stripToken) return;
    const cv = canvases[i], g = cv.getContext('2d');
    const box = pic && alphaBox(pic);
    if (box) {
      putPixels(src.getContext('2d'), pic);
      const bh = Math.max(box.h * 0.66, 24), bw = bh * (cv.width / cv.height);
      g.drawImage(src, box.cx - bw / 2, box.y - bh * 0.04, bw, bh, 0, 0, cv.width, cv.height);
    }
    await nextFrame();
  }
}
/** Video mode: the move itself along the track, in the video's own shape (the old frames stay until redrawn). */
async function videoStrip(token, strip) {
  const { aspect } = vt(), h = strip.clientHeight || 40, width = strip.clientWidth;
  const count = Math.max(4, Math.min(24, Math.round(width / (h * aspect))));
  const cw = Math.round((width / count) * 2), ch = h * 2, fw = Math.round(ch * aspect);
  let canvases = [...strip.children];
  if (canvases.length !== count || canvases[0].tagName !== 'CANVAS' || canvases[0].width !== cw || canvases[0].height !== ch) {
    canvases = Array.from({ length: count }, () => ui.el('canvas', { width: cw, height: ch }));
    strip.replaceChildren(...canvases);
  }
  const src = ui.el('canvas', { width: fw, height: ch });
  for (let i = 0; i < count; i++) {
    while (S.exporting || S.orbiting || vt()?.playing) { await nextFrame(); if (token !== stripToken) return; }
    const pic = await vt()?.frameAt((i + 0.5) / count, fw, ch);
    if (token !== stripToken || !vt()) return;
    const g = canvases[i].getContext('2d');
    g.clearRect(0, 0, cw, ch);
    if (pic) { putPixels(src.getContext('2d'), pic); g.drawImage(src, Math.round((cw - fw) / 2), 0); }
    await nextFrame();
  }
}
