// The timeline under the picture: transport (play, frame steps held to repeat, jump), the animation picker, a time
// readout (seconds or frames), speed and loop mode, and the track: a tick ruler over the filmstrip with a playhead,
// scrubbing snapped to frames, an in/out range that playback loops inside, zoom (Ctrl + wheel, slider) with panning,
// and a right-click menu.
//
// In Video mode the studio takes the track over by setting ctx.videoTimeline = { time, length, name, rate, playing,
// busy, aspect, togglePlay(), step(dir), scrub(p), frameAt(p, w, h) } (video.js). It gets the same ruler, readout, speed,
// loop mode, range and zoom; its playback loop calls ctx.tlAdvance().
//
// ctx API: setTime, togglePlay, stepFrame(n), jumpTo(end), jumpToBest, syncTimeline(rebuild), generateStripSoon,
//   tlAdvance(t, ms, dur, cap) -> { t, stop }  (one playback tick: speed, loop mode and range applied)
//   timelineKey(e) -> true when the key was a timeline key (main.js calls it)
//   timelineRange() -> { a, b } in seconds or null (the in/out range of what is on the track)
//   isFav(name) / toggleFav(name)  favourites of the animation picker, per skin; ctx.emit('favs') when they change
import { icon } from './icons.js';
import { ctx, $, nextFrame, prettyName, putPixels } from './core.js';
import * as ui from './ui.js';
import { searchBox } from './widgets.js';
import { openMenu, closeMenu } from './menu.js';

const S = ctx.state;
const clip = () => (S.clipIndex >= 0 ? S.clips[S.clipIndex] : null);
const vt = () => (S.mode === 'video' ? ctx.videoTimeline : null);
const clamp = (x, lo, hi) => Math.min(Math.max(x, lo), hi);
const readJson = (k) => { try { return JSON.parse(localStorage.getItem(k) || 'null'); } catch { return null; } };
const writeJson = (k, v) => { try { localStorage.setItem(k, JSON.stringify(v)); } catch { /* not kept */ } };

/* ------------------------------------------------------------ preferences (kept on this PC) */

const SPEEDS = [0.25, 0.5, 1, 1.5, 2];
const LOOPS = [
  { id: 'loop', label: 'Loop', icon: 'repeat', tip: 'Plays again from the start' },
  { id: 'once', label: 'Once', icon: 'repeat-one', tip: 'Plays once and stops on the last frame' },
  { id: 'pingpong', label: 'Ping-pong', icon: 'ping-pong', tip: 'Plays forward, then backward' },
];
const pref = { speed: 1, loop: 'loop', vloop: 'once', disp: 'sec', ...(readJson('huss.timeline') || {}) };
if (!SPEEDS.includes(pref.speed)) pref.speed = 1;
const savePref = () => writeJson('huss.timeline', pref);
const loopId = () => pref[vt() ? 'vloop' : 'loop'];

/* ------------------------------------------------------------ what is on the track */

/** The clip (Picture) or the shot (Video) as { dur, fps, t, key, video }, or null. */
function info() {
  const v = vt();
  if (v) {
    const dur = v.length || 0;
    return dur > 0 ? { video: true, dur, fps: parseFloat(v.rate) || 30, t: v.time || 0, key: 'v|' + (v.name || '') } : null;
  }
  const c = clip();
  return c && c.duration > 0 ? { video: false, dur: c.duration, fps: c.fps || 30, t: S.time, key: 'p|' + c.name } : null;
}
const frames = (inf) => Math.max(1, Math.round(inf.dur * inf.fps));
const snap = (t, inf) => clamp(Math.round(t * inf.fps) / inf.fps, 0, inf.dur);
const isPlaying = () => (vt() ? !!vt().playing : !!S.playing);
const trackKey = (inf) => `${S.root || ''}|${S.modelId}|${inf.key}`;

/* range: in / out points, kept per skin and clip */
let range = null, curKey = '', lastDur = 0;
const RANGE_KEY = 'huss.ranges';
function loadRange(inf) {
  const r = (readJson(RANGE_KEY) || {})[trackKey(inf)];
  range = r && r.b > r.a && r.a < inf.dur ? { a: Math.max(0, r.a), b: Math.min(inf.dur, r.b) } : null;
}
function saveRange() {
  const inf = info();
  if (!inf) return;
  const all = readJson(RANGE_KEY) || {}, key = trackKey(inf);
  if (range) all[key] = range; else delete all[key];
  const keys = Object.keys(all);
  for (const k of keys.slice(0, Math.max(0, keys.length - 300))) delete all[k];
  writeJson(RANGE_KEY, all);
}
ctx.timelineRange = () => (range ? { ...range } : null);

/* zoom and scroll: the visible window is [t0, t0 + dur / z] */
const view = { z: 1, t0: 0 };
const trackEl = $('track');
const W = () => trackEl.clientWidth || 1;
const span = (inf) => inf.dur / view.z;
const pps = (inf) => W() / span(inf);
const maxZoom = (inf) => Math.max(1, Math.min(64, (frames(inf) * 24) / W()));
const xOf = (t, inf) => (t - view.t0) * pps(inf);
const tOfX = (x, inf) => view.t0 + x / pps(inf);
function clampView(inf) {
  view.z = clamp(view.z, 1, maxZoom(inf));
  view.t0 = clamp(view.t0, 0, Math.max(0, inf.dur - span(inf)));
}
function zoomTo(z, anchorT, frac) {
  const inf = info();
  if (!inf) return;
  view.z = clamp(z, 1, maxZoom(inf));
  view.t0 = anchorT - frac * span(inf);
  clampView(inf);
  layout(true);
  scheduleStrip(140);
}
const fit = () => { view.z = 1; view.t0 = 0; layout(true); scheduleStrip(60); };

/* ------------------------------------------------------------ playback */

export function setTime(t) {
  const c = clip();
  if (!c) return;
  S.time = clamp(t, 0, c.duration);
  ctx.engine.setTime(S.time);
  ctx.emit('pose');
  syncTimeline();
}
ctx.setTime = setTime;

let dir = 1; // 1 forward, -1 backward (ping-pong)

/** One playback tick from time `t` over `ms`: speed, loop mode and the in/out range applied. */
function advance(t, ms, dur, cap = 0.1) {
  const mode = loopId();
  const lo = range ? range.a : 0, hi = range ? range.b : dur, len = hi - lo;
  t += Math.min(cap, ms / 1000) * pref.speed * dir;
  if (dir > 0 && t >= hi) {
    if (mode === 'once') return { t: hi, stop: true };
    if (mode === 'pingpong') { dir = -1; t = Math.max(lo, hi - (t - hi)); }
    else t = len > 1e-6 ? lo + ((t - lo) % len) : lo;
  } else if (dir < 0 && t <= lo) {
    t = Math.min(hi, lo + (lo - t)); dir = 1;
  }
  return { t, stop: false };
}
ctx.tlAdvance = advance;

ctx.tickPlayback = (ms) => {
  const c = clip();
  if (!S.playing || !c || S.mode !== 'picture') return;
  const r = advance(S.time, ms, c.duration);
  S.time = r.t;
  ctx.engine.setTime(r.t);
  ctx.emit('pose');
  if (r.stop) { S.playing = false; ctx.touchPreviews?.(); }
  syncTimeline();
};

/** Where play starts from: the range's in point when the head is outside the range, the start when at the end. */
function prepareStart(inf) {
  dir = 1;
  const lo = range ? range.a : 0, hi = range ? range.b : inf.dur;
  if (inf.t < lo - 1e-4 || inf.t >= hi - 1e-4) seek(lo);
}

export function togglePlay() {
  const inf = info();
  if (!inf) return;
  const v = vt();
  if (v) {
    if (v.busy) return;
    if (!v.playing) prepareStart(inf);
    v.togglePlay?.();
    syncTimeline();
    return;
  }
  if (!S.playing) prepareStart(inf);
  S.playing = !S.playing;
  if (S.playing && S.poseMode) ctx.setPoseMode(false);
  if (!S.playing) ctx.touchPreviews?.();
  syncTimeline();
}

/** Moves the head by `n` frames (negative = back), pausing. */
export function stepFrame(n) {
  const inf = info();
  if (!inf) return;
  const v = vt();
  if (v) { for (let i = 0; i < Math.abs(n); i++) v.step?.(Math.sign(n)); syncTimeline(); return; }
  S.playing = false;
  setTime(snap((Math.round(S.time * inf.fps) + n) / inf.fps, inf));
}
export function jumpToBest() {
  const c = clip();
  if (S.mode !== 'picture' || !c || c.best == null) return;
  S.playing = false;
  setTime(c.best);
}

/** Puts the head at `t` seconds (snapped to a frame) without touching the play state. */
function seek(t) {
  const inf = info();
  if (!inf) return;
  t = snap(t, inf);
  const v = vt();
  if (v) { v.scrub?.(t / inf.dur); syncTimeline(); return; }
  setTime(t);
}
function pause() {
  if (vt()) { if (vt().playing) vt().togglePlay?.(); } else S.playing = false;
}
function resume() {
  dir = 1;
  if (vt()) { if (!vt().playing) vt().togglePlay?.(); } else S.playing = true;
}

/** Home / End: the first or last frame (of the range, when there is one). */
export function jumpTo(end) {
  const inf = info();
  if (!inf) return;
  pause();
  seek(end ? (range ? range.b : inf.dur) : (range ? range.a : 0));
  if (!vt()) ctx.touchPreviews?.();
  syncTimeline();
}
Object.assign(ctx, { togglePlay, stepFrame, jumpToBest, jumpTo });

/* in / out points */
function setIn(t) {
  const inf = info();
  if (!inf) return;
  const f = 1 / inf.fps;
  t = snap(t, inf);
  range = range ? { a: Math.min(t, range.b - f), b: range.b } : { a: Math.min(t, inf.dur - f), b: inf.dur };
  range.a = Math.max(0, range.a);
  saveRange(); layout();
}
function setOut(t) {
  const inf = info();
  if (!inf) return;
  const f = 1 / inf.fps;
  t = snap(t, inf);
  range = range ? { a: range.a, b: Math.max(t, range.a + f) } : { a: 0, b: Math.max(t, f) };
  range.b = Math.min(inf.dur, range.b);
  saveRange(); layout();
}
function clearRange() { if (!range) return; range = null; saveRange(); layout(); }

/* ------------------------------------------------------------ readout, buttons and the head */

const fmtS = (t) => t.toFixed(2) + ' s';
const readEl = $('time-label'), readMain = readEl.querySelector('b'), readSub = readEl.querySelector('span');
const flagEl = $('phl').querySelector('.flag');
function setText(el, s) { if (el.textContent !== s) el.textContent = s; }

export function syncTimeline(rebuild = false) {
  const inf = info();
  const v = vt();
  const active = !!inf;
  const playing = isPlaying();
  if (active) {
    const key = trackKey(inf);
    if (key !== curKey) { curKey = key; loadRange(inf); view.z = 1; view.t0 = 0; dirtyRuler = true; }
    if (Math.abs(inf.dur - lastDur) > 1e-6) { lastDur = inf.dur; dirtyRuler = true; clampView(inf); }
  } else { curKey = ''; range = null; lastDur = 0; }
  trackEl.classList.toggle('off', !active);

  // the name is the animation picker's button (Video shows the shot, which is not a pick)
  const name = v ? v.name || '' : clip() ? prettyName(clip().name) : S.loaded ? 'Rest pose' : '';
  const pick = $('clip-pick');
  setText($('clip-name'), name);
  pick.disabled = !!v || !S.loaded;
  pick.classList.toggle('static', !!v);
  if (!pick.dataset.tip) pick.dataset.tip = 'Choose a pose';
  setText($('clip-rate'), active ? `${Math.round(inf.fps)} fps` : '');

  if (active) {
    const f = Math.min(Math.round(inf.t * inf.fps), frames(inf)), b = `${f} / ${frames(inf)}`, a = fmtS(inf.t);
    setText(readMain, pref.disp === 'sec' ? a : b);
    setText(readSub, '· ' + (pref.disp === 'sec' ? b : a));
    readEl.dataset.tip = pref.disp === 'sec' ? 'Time and frame\nClick to show frames first' : 'Frame and time\nClick to show seconds first';
    readEl.disabled = false;
  } else { setText(readMain, ''); setText(readSub, ''); readEl.disabled = true; }

  const best = !v && clip()?.best != null && active;
  $('btn-best').disabled = !best;
  $('btn-best').hidden = !best;
  for (const id of ['btn-prev', 'btn-play', 'btn-next', 'btn-start', 'btn-end']) $(id).disabled = !active || !!v?.busy;
  const play = $('btn-play');
  if (play.dataset.icon !== (playing ? 'pause' : 'play')) {
    play.dataset.icon = playing ? 'pause' : 'play';
    play.replaceChildren(icon(play.dataset.icon, 16));
    play.setAttribute('aria-label', playing ? 'Pause' : 'Play');
    play.dataset.tip = playing ? 'Pause (Space)' : 'Play (Space)';
    play.removeAttribute('title');
  }
  paintOptions();
  layout();
  if (rebuild) { stripGen++; scheduleStrip(0); }
}
ctx.syncTimeline = syncTimeline;

/** Speed and loop buttons: what they say now. */
function paintOptions() {
  const sp = $('btn-speed'), lp = $('btn-loopmode');
  const label = pref.speed + '×';
  setText(sp, label);
  sp.dataset.tip = `Speed (S)\nPlayback speed, now ${label}`;
  sp.removeAttribute('title');
  const L = LOOPS.find((x) => x.id === loopId());
  if (lp.dataset.icon !== L.icon) { lp.dataset.icon = L.icon; lp.replaceChildren(icon(L.icon, 16)); }
  lp.dataset.tip = `Loop mode (Shift L)\nNow: ${L.label}. ${L.tip}`;
  lp.removeAttribute('title');
  sp.disabled = lp.disabled = !info();
}

/* ------------------------------------------------------------ the track: ruler, head, range */

const rulerEl = $('ruler');
let dirtyRuler = true, lastW = 0, dragging = null;
const STEPS_S = [[0.01, 5], [0.02, 4], [0.05, 5], [0.1, 5], [0.2, 4], [0.5, 5], [1, 5], [2, 4], [5, 5], [10, 5], [15, 5], [30, 6], [60, 6], [120, 4], [300, 5], [600, 5]];
const STEPS_F = [[1, 1], [2, 2], [5, 5], [10, 5], [20, 4], [50, 5], [100, 5], [200, 4], [500, 5], [1000, 5], [2000, 4], [5000, 5]];

function fmtTick(t, step) {
  if (t >= 60 && step >= 1) return Math.floor(t / 60) + ':' + String(Math.round(t % 60)).padStart(2, '0');
  return t.toFixed(step >= 1 ? 0 : step >= 0.1 ? 1 : 2) + (step >= 1 ? ' s' : '');
}

function drawRuler(inf) {
  const w = W(), h = rulerEl.clientHeight || 16, dpr = window.devicePixelRatio || 1;
  if (rulerEl.width !== Math.round(w * dpr) || rulerEl.height !== Math.round(h * dpr)) { rulerEl.width = Math.round(w * dpr); rulerEl.height = Math.round(h * dpr); }
  const g = rulerEl.getContext('2d');
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, w, h);
  if (!inf) return;
  const p = pps(inf), frameMode = pref.disp === 'frames';
  // a major tick every 64 px or more; the table says how many minor ticks sit between
  const table = frameMode ? STEPS_F : STEPS_S, unit = frameMode ? 1 / inf.fps : 1;
  let [step, sub] = table[table.length - 1];
  for (const [s, n] of table) if (s * unit * p >= 64) { step = s; sub = n; break; }
  const major = step * unit, minor = major / sub;
  const t0 = view.t0, t1 = view.t0 + span(inf);
  g.lineWidth = 1;
  g.font = '500 10.5px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif';
  // one tick per frame when they are far enough apart to read
  const pf = p / inf.fps;
  if (pf >= 7 && minor * p > pf * 1.5) {
    g.strokeStyle = 'rgba(255,255,255,.09)';
    g.beginPath();
    for (let f = Math.max(0, Math.floor(t0 * inf.fps)); f / inf.fps <= t1 + 1e-6; f++) { const x = Math.round((f / inf.fps - t0) * p) + 0.5; g.moveTo(x, h - 3); g.lineTo(x, h); }
    g.stroke();
  }
  g.strokeStyle = 'rgba(255,255,255,.17)';
  g.beginPath();
  for (let i = Math.floor(t0 / minor - 1e-6); i <= Math.ceil(t1 / minor); i++) {
    if (i % sub === 0) continue;
    const t = i * minor; if (t < -1e-9 || t > inf.dur + 1e-9) continue;
    const x = Math.round((t - t0) * p) + 0.5;
    g.moveTo(x, h - 5); g.lineTo(x, h);
  }
  g.stroke();
  g.strokeStyle = 'rgba(255,255,255,.34)';
  g.fillStyle = '#71717a';
  g.beginPath();
  const labels = [];
  for (let i = Math.floor(t0 / major - 1e-6); i <= Math.ceil(t1 / major); i++) {
    const t = i * major; if (t < -1e-9 || t > inf.dur + 1e-9) continue;
    const x = Math.round((t - t0) * p) + 0.5;
    g.moveTo(x, h - 8); g.lineTo(x, h);
    labels.push([x, frameMode ? String(Math.round(t * inf.fps)) : fmtTick(t, step)]);
  }
  g.stroke();
  for (const [x, s] of labels) if (x >= 0) g.fillText(s, x + 4, 10);
}

/** Places the head, the range band and the best mark; redraws the ruler and the filmstrip tiles when the view moved. */
function layout(full = false) {
  const inf = info();
  const w = W();
  if (w !== lastW) { lastW = w; dirtyRuler = true; full = true; }
  if (!inf) {
    $('phl').hidden = true; $('range').hidden = true; $('best-mark').hidden = true; $('past').style.width = '0';
    $('range-dim-l').hidden = $('range-dim-r').hidden = true;
    $('zoom-slider').disabled = $('btn-fit').disabled = true;
    if (dirtyRuler) { drawRuler(null); dirtyRuler = false; }
    if (full) layoutStrip();
    return;
  }
  clampView(inf);
  // follow the head while it plays out of the visible part
  if (view.z > 1 && isPlaying() && !dragging) {
    const x = xOf(inf.t, inf);
    if (x < 0 || x > w - 8) { view.t0 = clamp(inf.t - span(inf) * 0.12, 0, inf.dur - span(inf)); full = true; scheduleStrip(200); }
  }
  if (full) dirtyRuler = true;
  if (dirtyRuler) { drawRuler(inf); dirtyRuler = false; }
  const x = xOf(inf.t, inf);
  const head = $('phl');
  head.hidden = x < -3 || x > w + 3;
  const px = clamp(x, 1, w - 1);
  head.style.transform = `translateX(${px}px)`;
  setText(flagEl, pref.disp === 'sec' ? inf.t.toFixed(2) : String(Math.round(inf.t * inf.fps)));
  const fw = flagEl.offsetWidth || 36;
  flagEl.style.left = clamp(px - fw / 2, 0, w - fw) - px + 'px';
  $('past').style.width = clamp(x, 0, w) + 'px';
  const r = $('range');
  r.hidden = !range;
  $('range-dim-l').hidden = $('range-dim-r').hidden = !range;
  if (range) {
    const xa = xOf(range.a, inf), xb = xOf(range.b, inf);
    r.style.left = xa + 'px'; r.style.width = Math.max(2, xb - xa) + 'px';
    $('range-dim-l').style.width = clamp(xa, 0, w) + 'px';
    $('range-dim-r').style.left = clamp(xb, 0, w) + 'px'; $('range-dim-r').style.width = Math.max(0, w - clamp(xb, 0, w)) + 'px';
  }
  const bm = $('best-mark'), b = inf.video ? null : clip()?.best;
  const bx = b == null ? null : xOf(b, inf);
  bm.hidden = bx == null || bx < 0 || bx > w;
  if (!bm.hidden) { bm.style.transform = `translateX(${clamp(bx, 1, w - 1)}px)`; bm.title = `Best frame · ${b.toFixed(2)} s`; }
  const mz = maxZoom(inf), sl = $('zoom-slider');
  sl.disabled = mz <= 1.001; $('btn-fit').disabled = view.z <= 1.001;
  const sv = mz > 1.001 ? Math.round((Math.log(view.z) / Math.log(mz)) * 100) : 0;
  if (Math.abs(Number(sl.value) - sv) > 0) sl.value = String(sv);
  if (full) { layoutStrip(); if (hoverX != null && !$('hover-line').hidden) showHover({ clientX: hoverX }, inf); }
}

/* pointer: scrub, hover, range handles, zoom */

const clientT = (e, inf) => { const r = trackEl.getBoundingClientRect(); return clamp(tOfX(e.clientX - r.left, inf), 0, inf.dur); };
function seekAt(e) { const inf = info(); if (inf) seek(clientT(e, inf)); }

let panTimer = 0;
/** Dragging past either end of a zoomed track scrolls it. */
function edgePan(e) {
  cancelAnimationFrame(panTimer);
  const inf = info();
  if (!dragging || !inf || view.z <= 1) return;
  const r = trackEl.getBoundingClientRect();
  const over = e.clientX < r.left ? e.clientX - r.left : e.clientX > r.right ? e.clientX - r.right : 0;
  if (!over) return;
  const tick = () => {
    if (!dragging) return;
    view.t0 = clamp(view.t0 + (over / pps(inf)) * 0.12, 0, inf.dur - span(inf));
    layout(true);
    if (dragging.handle) { const t = snap(clamp(view.t0 + (over < 0 ? 0 : span(inf)), 0, inf.dur), inf); if (dragging.handle === 'rh-a') setIn(t); else setOut(t); } else seekAt(e);
    panTimer = requestAnimationFrame(tick);
  };
  panTimer = requestAnimationFrame(tick);
}

/** A faint line under the pointer with the time and frame it would jump to. */
let hoverX = null;
function showHover(e, inf) {
  const line = $('hover-line'), tag = $('hover-tag');
  const w = W();
  hoverX = e.clientX;
  const t = snap(clientT(e, inf), inf);
  const x = clamp(xOf(t, inf), 0, w);
  setText(tag, `${t.toFixed(2)} s · frame ${Math.round(t * inf.fps)}`);
  line.hidden = false;
  line.style.transform = `translateX(${x}px)`;
  const tw = tag.offsetWidth;
  tag.style.left = clamp(x - tw / 2, 4, w - tw - 4) - x + 'px';
}

function copyTime(t, inf) {
  const text = `${t.toFixed(2)} s (frame ${Math.round(t * inf.fps)})`;
  navigator.clipboard?.writeText(text).then(() => ctx.toast('Copied ' + text, '', null, 1800)).catch(() => ctx.toast('Could not copy the time.', 'error'));
}

{
  const tr = trackEl;
  tr.addEventListener('pointerdown', (e) => {
    if (e.button || e.target.closest('.rh')) return;
    if (!info()) return;
    tr.setPointerCapture(e.pointerId);
    dragging = { was: isPlaying() };
    tr.dataset.drag = '1';
    pause();
    seekAt(e);
  });
  tr.addEventListener('pointermove', (e) => {
    const inf = info();
    if (dragging && !dragging.handle) { seekAt(e); edgePan(e); }
    if (inf) showHover(e, inf);
  });
  tr.addEventListener('pointerleave', () => { $('hover-line').hidden = true; hoverX = null; });
  const end = () => {
    if (!dragging || dragging.handle) return;
    cancelAnimationFrame(panTimer);
    const was = dragging.was;
    dragging = null; delete tr.dataset.drag;
    if (was) resume();
    if (vt()) ctx.generateStripSoon(); // the camera path strip follows the animation's time
    ctx.touchPreviews?.(); ctx.recordHistory?.();
    syncTimeline();
  };
  tr.addEventListener('pointerup', end); tr.addEventListener('pointercancel', end);
  $('best-mark').addEventListener('pointerdown', (e) => { e.stopPropagation(); jumpToBest(); });
  // double-click on the ruler: show the whole clip
  tr.addEventListener('dblclick', (e) => { if (e.clientY - tr.getBoundingClientRect().top <= 17) fit(); });
  // Ctrl + wheel zooms around the pointer; the wheel (or Shift + wheel) scrolls when zoomed
  tr.addEventListener('wheel', (e) => {
    const inf = info();
    if (!inf) return;
    const r = tr.getBoundingClientRect(), frac = clamp((e.clientX - r.left) / r.width, 0, 1);
    if (e.ctrlKey || e.metaKey) {
      e.preventDefault();
      zoomTo(view.z * Math.exp(-e.deltaY * 0.0022), view.t0 + frac * span(inf), frac);
    } else if (view.z > 1.001) {
      e.preventDefault();
      view.t0 = clamp(view.t0 + (e.deltaX || e.deltaY) / pps(inf), 0, inf.dur - span(inf));
      layout(true);
      scheduleStrip(140);
    }
  }, { passive: false });
  new ResizeObserver(() => { dirtyRuler = true; layout(true); scheduleStrip(160); }).observe(tr);
  tr.addEventListener('contextmenu', (e) => {
    e.preventDefault();
    const inf = info();
    if (!inf) return;
    const t = snap(clientT(e, inf), inf);
    const hasBest = !inf.video && clip()?.best != null;
    openMenu({
      x: e.clientX, y: e.clientY, minWidth: 220,
      items: [
        { heading: `${fmtS(t)} · frame ${Math.round(t * inf.fps)}` },
        { label: 'Set in point here', icon: 'flag', hint: 'I', onSelect: () => setIn(t) },
        { label: 'Set out point here', icon: 'flag', hint: 'O', onSelect: () => setOut(t) },
        { label: 'Clear range', icon: 'x', hint: 'X', disabled: !range, onSelect: clearRange },
        { separator: true },
        { label: 'Jump to best frame', icon: 'star', hint: 'B', disabled: !hasBest, onSelect: jumpToBest },
        { label: 'Copy time', icon: 'copy', onSelect: () => copyTime(t, inf) },
        { separator: true },
        { label: 'Zoom to fit', icon: 'fit', disabled: view.z <= 1.001, onSelect: fit },
      ],
    });
  });
}

// range handles: drag to move the in or out point
for (const id of ['rh-a', 'rh-b']) {
  const h = $(id);
  h.addEventListener('pointerdown', (e) => {
    if (e.button) return;
    e.stopPropagation(); e.preventDefault();
    h.setPointerCapture(e.pointerId);
    h.dataset.drag = '1';
    dragging = { handle: id };
  });
  h.addEventListener('pointermove', (e) => {
    if (!h.dataset.drag || !range) return;
    const inf = info();
    if (!inf) return;
    const t = snap(clientT(e, inf), inf);
    if (id === 'rh-a') setIn(t); else setOut(t);
    showHover(e, inf);
    edgePan(e);
  });
  const end = () => { if (!h.dataset.drag) return; delete h.dataset.drag; dragging = null; cancelAnimationFrame(panTimer); };
  h.addEventListener('pointerup', end); h.addEventListener('pointercancel', end);
  h.addEventListener('dblclick', (e) => { e.stopPropagation(); clearRange(); });
}

/* buttons */

/** Acts at once, and again every 55 ms after a short wait while the button is held. */
function holdRepeat(btn, fn) {
  let wait = 0, rep = 0;
  const stop = () => { clearTimeout(wait); clearInterval(rep); };
  btn.addEventListener('pointerdown', (e) => {
    if (e.button) return;
    fn();
    stop();
    wait = setTimeout(() => { rep = setInterval(fn, 55); }, 380);
  });
  for (const ev of ['pointerup', 'pointerleave', 'pointercancel', 'blur']) btn.addEventListener(ev, stop);
  btn.addEventListener('click', (e) => { if (e.detail === 0) fn(); }); // the keyboard
}
$('btn-play').addEventListener('click', togglePlay);
holdRepeat($('btn-prev'), () => stepFrame(-1));
holdRepeat($('btn-next'), () => stepFrame(1));
$('btn-start').addEventListener('click', () => jumpTo(false));
$('btn-end').addEventListener('click', () => jumpTo(true));
$('btn-best').addEventListener('click', jumpToBest);
readEl.addEventListener('click', () => { pref.disp = pref.disp === 'sec' ? 'frames' : 'sec'; savePref(); dirtyRuler = true; syncTimeline(); layout(true); });
$('btn-fit').addEventListener('click', fit);
$('zoom-slider').addEventListener('input', (e) => {
  const inf = info();
  if (!inf) return;
  const z = Math.exp((Number(e.target.value) / 100) * Math.log(maxZoom(inf)));
  const x = xOf(inf.t, inf), inside = x >= 0 && x <= W();
  zoomTo(z, inside ? inf.t : view.t0 + span(inf) / 2, inside ? x / W() : 0.5);
});

function setSpeed(s) { pref.speed = s; savePref(); paintOptions(); }
function cycleSpeed() { setSpeed(SPEEDS[(SPEEDS.indexOf(pref.speed) + 1) % SPEEDS.length]); }
function setLoop(id) { pref[vt() ? 'vloop' : 'loop'] = id; dir = 1; savePref(); paintOptions(); }
function cycleLoop() { setLoop(LOOPS[(LOOPS.findIndex((l) => l.id === loopId()) + 1) % LOOPS.length].id); }
$('btn-speed').addEventListener('click', () => openMenu({
  anchor: $('btn-speed'), placement: 'above', align: 'end', minWidth: 150,
  items: [{ heading: 'Speed' }, ...SPEEDS.map((s) => ({ label: s + '×', checked: pref.speed === s, onSelect: () => setSpeed(s) })), { separator: true }, { label: 'Next speed', hint: 'S', onSelect: cycleSpeed }],
}));
$('btn-loopmode').addEventListener('click', () => openMenu({
  anchor: $('btn-loopmode'), placement: 'above', align: 'end', minWidth: 190,
  items: [{ heading: 'When it ends' }, ...LOOPS.map((l) => ({ label: l.label, icon: l.icon, checked: loopId() === l.id, onSelect: () => setLoop(l.id) })), { separator: true }, { label: 'Next mode', hint: 'Shift L', onSelect: cycleLoop }],
}));

/* ------------------------------------------------------------ keys (main.js hands every key here first) */

/** Space, frame steps (held keys repeat), Home / End, B, I / O / X, S, Shift L. True when the key was one of these. */
ctx.timelineKey = (e) => {
  if (e.code === 'Space') { e.preventDefault(); if (!e.repeat) togglePlay(); return true; }
  if (!info()) return false;
  const shift = e.shiftKey;
  switch (e.code) {
    case 'Comma': case 'ArrowLeft': e.preventDefault(); stepFrame(shift ? -10 : -1); return true;
    case 'Period': case 'ArrowRight': e.preventDefault(); stepFrame(shift ? 10 : 1); return true;
    case 'Home': case 'End': e.preventDefault(); jumpTo(e.code === 'End'); return true;
    case 'KeyB': if (!e.repeat) jumpToBest(); return true;
    case 'KeyI': if (!e.repeat) setIn(info().t); return true;
    case 'KeyO': if (!e.repeat) setOut(info().t); return true;
    case 'KeyX': if (!e.repeat) clearRange(); return true;
    case 'KeyS': if (!e.repeat) cycleSpeed(); return true;
    case 'KeyL': if (shift) { if (!e.repeat) cycleLoop(); return true; } return false; // plain L is the Lighting tab
    default: return false;
  }
};

/* ------------------------------------------------------------ favourites (shared with the animation picker) */

const FAV_KEY = 'huss.favs';
const favKey = () => `${S.root || ''}|${S.modelId}`;
ctx.isFav = (name) => !!(readJson(FAV_KEY) || {})[favKey()]?.includes(name);
ctx.toggleFav = (name) => {
  const all = readJson(FAV_KEY) || {}, list = new Set(all[favKey()] || []);
  if (list.has(name)) list.delete(name); else list.add(name);
  all[favKey()] = [...list];
  writeJson(FAV_KEY, all);
  ctx.emit('favs');
  return list.has(name);
};

/* ------------------------------------------------------------ the animation picker */

const pickBtn = $('clip-pick');
let picker = null, lastTab = 'all', memKey = '';
const scrollMem = {};
pickBtn.append(icon('chevron-down', 16));
pickBtn.addEventListener('click', () => (picker ? picker.close() : openPicker()));

function openPicker() {
  if (!S.loaded || !S.clips.length || vt()) return;
  closeMenu();
  if (memKey !== favKey()) { memKey = favKey(); for (const k of Object.keys(scrollMem)) delete scrollMem[k]; lastTab = 'all'; }
  const root = ui.el('div', { class: 'tlp', role: 'dialog', 'aria-label': 'Choose a pose' });
  const input = ui.el('input', { type: 'text', placeholder: 'Search poses', spellcheck: 'false', 'aria-label': 'Search poses' });
  const tabsEl = ui.el('div', { class: 'tlp-tabs', role: 'tablist' });
  const list = ui.el('div', { class: 'tlp-list' });
  const empty = ui.el('div', { class: 'tlp-empty', hidden: true });
  root.append(ui.el('div', { class: 'tlp-find' }, [searchBox(input)]), tabsEl, list, empty);

  const groups = [...new Set(S.clips.map((a) => a.group || 'Other'))];
  const tabs = [{ id: 'all', label: 'All' }, { id: 'fav', label: 'Favourites', icon: 'star' }];
  if (S.clips.some((a) => a.top)) tabs.push({ id: 'best', label: 'Best' });
  if (groups.length > 1) for (const g of groups) tabs.push({ id: 'g:' + g, label: g });
  if (!tabs.some((t) => t.id === lastTab)) lastTab = 'all';
  let tab = lastTab, activeIdx = -1, items = [];

  const inTab = (a) => tab === 'all' || (tab === 'fav' && ctx.isFav(a.name)) || (tab === 'best' && a.top) || tab === 'g:' + (a.group || 'Other');
  const tabBtns = tabs.map((t) => {
    const b = ui.el('button', { type: 'button', class: 'tlp-tab', role: 'tab', 'data-id': t.id, onclick: () => { setTab(t.id); input.focus(); } }, [t.icon ? icon(t.icon, 13) : null, ui.el('span', { text: t.label })]);
    tabsEl.append(b);
    return b;
  });
  const paintFav = () => { for (const c of cells) c.classList.toggle('fav', ctx.isFav(S.clips[c._i].name)); };
  const flip = (i) => { ctx.toggleFav(S.clips[i].name); paintFav(); if (tab === 'fav') render(); };
  const cells = S.clips.map((a, i) => {
    const cv = ui.el('canvas', { width: 176, height: 208 });
    if (a.ctx?.canvas && a.tile?.classList.contains('drawn')) cv.getContext('2d').drawImage(a.ctx.canvas, 0, 0);
    const star = ui.el('span', { class: 'tlp-star', role: 'button', 'aria-label': 'Favourite', title: 'Favourite' }, [icon('star', 14)]);
    star.addEventListener('click', (e) => { e.stopPropagation(); flip(i); });
    const cell = ui.el('button', { type: 'button', class: 'tlp-item', title: prettyName(a.name) + '\n' + a.name, tabindex: '-1' }, [
      ui.el('span', { class: 'tlp-img' }, [cv, star, ui.el('small', { text: a.duration.toFixed(1) + ' s' })]),
      ui.el('span', { class: 'tlp-name', text: prettyName(a.name) }),
    ]);
    cell.addEventListener('click', () => choose(i));
    cell._i = i;
    return cell;
  });

  function choose(i) {
    const a = S.clips[i];
    picker.close();
    if (!a) return;
    ctx.selectAnimation(i);
    ctx.toast(prettyName(a.name), '', null, 1600);
  }
  function setActive(n, scroll = true) {
    items[activeIdx]?.classList.remove('kb');
    activeIdx = clamp(n, 0, items.length - 1);
    const c = items[activeIdx];
    if (!c) return;
    c.classList.add('kb');
    if (scroll) c.scrollIntoView({ block: 'nearest' });
  }
  function render() {
    const q = input.value.trim().toLowerCase().replace(/\s+/g, '_');
    items = cells.filter((c) => {
      const a = S.clips[c._i];
      const ok = inTab(a) && (!q || a.name.toLowerCase().includes(q) || prettyName(a.name).toLowerCase().replace(/\s+/g, '_').includes(q) || (a.group || '').toLowerCase().includes(q));
      c.hidden = !ok;
      return ok;
    });
    for (const c of cells) c.classList.toggle('on', c._i === S.clipIndex);
    empty.hidden = items.length > 0;
    empty.textContent = tab === 'fav' && !q ? 'Star a pose to keep it here.' : 'No pose matches.';
    activeIdx = -1;
    const cur = items.findIndex((c) => c._i === S.clipIndex);
    setActive(cur >= 0 ? cur : 0, false);
  }
  function setTab(id) {
    scrollMem[tab] = list.scrollTop;
    tab = lastTab = id;
    for (const b of tabBtns) { const on = b.dataset.id === id; b.classList.toggle('on', on); b.setAttribute('aria-selected', String(on)); }
    render();
    if (scrollMem[id] != null) list.scrollTop = scrollMem[id]; else { list.scrollTop = 0; items[activeIdx]?.scrollIntoView({ block: 'nearest' }); }
  }
  list.append(...cells);
  paintFav();
  document.body.append(root);
  const place = () => {
    const a = pickBtn.getBoundingClientRect(), E = 8;
    root.style.maxHeight = Math.max(200, a.top - E - 8) + 'px';
    root.style.left = clamp(a.left, E, innerWidth - root.offsetWidth - E) + 'px';
    root.style.top = Math.max(E, a.top - 8 - root.offsetHeight) + 'px';
  };
  setTab(tab);
  place();
  pickBtn.setAttribute('aria-expanded', 'true');
  input.focus();

  input.addEventListener('input', () => { render(); list.scrollTop = 0; });
  const cols = () => { const f = items[0]; if (!f) return 1; let n = 0; for (const c of items) { if (c.offsetTop !== f.offsetTop) break; n++; } return Math.max(1, n); };
  const onKey = (e) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const k = e.key, stop = () => { e.preventDefault(); e.stopPropagation(); };
    if (k === 'Escape') { stop(); picker.close(); pickBtn.focus({ preventScroll: true }); }
    else if (k === 'ArrowDown') { stop(); setActive(activeIdx + cols()); }
    else if (k === 'ArrowUp') { stop(); setActive(activeIdx - cols()); }
    else if (k === 'ArrowRight') { stop(); setActive(activeIdx + 1); }
    else if (k === 'ArrowLeft') { stop(); setActive(activeIdx - 1); }
    else if (k === 'Enter') { stop(); const c = items[activeIdx]; if (c) { if (e.shiftKey) flip(c._i); else choose(c._i); } }
    else if (k === 'Tab') { stop(); const n = tabs.findIndex((t) => t.id === tab); setTab(tabs[(n + (e.shiftKey ? -1 : 1) + tabs.length) % tabs.length].id); }
    else e.stopPropagation(); // typing goes to the search box; the app's own keys stay quiet
  };
  const onDown = (e) => { if (!root.contains(e.target) && !pickBtn.contains(e.target)) picker?.close(); };
  const onAway = (e) => { if (e?.target && root.contains(e.target)) return; picker?.close(); };
  document.addEventListener('keydown', onKey, true);
  document.addEventListener('pointerdown', onDown, true);
  addEventListener('resize', onAway); addEventListener('blur', onAway);
  picker = {
    close() {
      scrollMem[tab] = list.scrollTop;
      document.removeEventListener('keydown', onKey, true);
      document.removeEventListener('pointerdown', onDown, true);
      removeEventListener('resize', onAway); removeEventListener('blur', onAway);
      root.remove(); picker = null;
      pickBtn.setAttribute('aria-expanded', 'false');
    },
  };
}

/* ------------------------------------------------------------ filmstrip (small renders along the visible part of the track) */

let stripToken = 0, stripTimer = 0, stripGen = 0;
const STRIP_WIDE = 256;
const stripCache = new Map(); // `${trackKey}|${level}|${j}` -> { cv, gen }: a render is shown until a newer one replaces it
const stripEl = $('strip');
let slots = new Map();

function alphaBox(pic) {
  const { pixels: d, width, height } = pic;
  let x0 = width, y0 = height, x1 = -1, y1 = -1;
  for (let y = 0; y < height; y++) for (let x = 0; x < width; x++) {
    if (d[(y * width + x) * 4 + 3] > 24) { if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y; }
  }
  return x1 < 0 ? null : { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1, cx: (x0 + x1 + 1) / 2 };
}

/** The tiles the visible part needs. Tile j covers [j u, (j + 1) u); u halves with every doubling of the zoom, so a
 *  tile stays 1 to 2 times its width at fit and the renders carry over from one zoom step to the next. */
function plan() {
  const inf = info();
  if (!inf) return null;
  const w = W(), h = stripEl.clientHeight || 34;
  const tileW = inf.video ? Math.max(40, Math.round(h * (vt().aspect || 1.78))) : 56;
  const base = clamp(Math.floor(w / tileW), 4, 24);
  const level = Math.floor(Math.log2(Math.max(1, view.z)) + 1e-6);
  const u = inf.dur / base / 2 ** level;
  const j0 = Math.max(0, Math.floor(view.t0 / u)), j1 = Math.min(Math.ceil(inf.dur / u) - 1, Math.floor((view.t0 + span(inf)) / u));
  return { inf, u, level, j0, j1, h, cw: Math.round((w / base) * 2), key: trackKey(inf) };
}

/** Puts every tile of the visible part where it belongs (a blank until its render is there). */
function layoutStrip() {
  const p = plan();
  if (!p) { stripEl.replaceChildren(); slots = new Map(); return; }
  const { inf, u, j0, j1 } = p;
  const want = [], next = new Map();
  for (let j = j0; j <= j1; j++) {
    const k = `${p.key}|${p.level}|${j}`;
    let node = stripCache.get(k)?.cv;
    if (!node) { const old = slots.get(k); node = old && old.tagName === 'SPAN' ? old : ui.el('span', { class: 'blank' }); }
    const x0 = xOf(j * u, inf), x1 = xOf(Math.min((j + 1) * u, inf.dur), inf);
    node.style.left = x0 + 'px'; node.style.width = Math.max(1, x1 - x0) + 'px';
    next.set(k, node);
    want.push(node);
  }
  slots = next;
  const cur = stripEl.children;
  let same = cur.length === want.length;
  for (let i = 0; same && i < want.length; i++) if (cur[i] !== want[i]) same = false;
  if (!same) stripEl.replaceChildren(...want);
}

function scheduleStrip(ms) { clearTimeout(stripTimer); stripTimer = setTimeout(generateStrip, ms); }
/** Something on the picture changed (a setting, the pose): the tiles are out of date and get redrawn, one by one. */
ctx.generateStripSoon = () => { stripGen++; scheduleStrip(500); };

async function generateStrip() {
  const token = ++stripToken;
  const p = plan();
  if (!p || !ctx.engine || !stripEl.clientWidth) { layoutStrip(); return; }
  const { inf, u, level, key } = p;
  layoutStrip();
  if (!inf.video && S.mode !== 'picture') return;
  const c = clip(), v = vt();
  // the tiles that are missing or old, from the head outwards, so what you look at fills first
  const order = [];
  for (let j = p.j0; j <= p.j1; j++) if (stripCache.get(`${key}|${level}|${j}`)?.gen !== stripGen) order.push(j);
  const mid = inf.t / u;
  order.sort((a, b) => Math.abs(a + 0.5 - mid) - Math.abs(b + 0.5 - mid));
  const gen = stripGen;
  const src = ui.el('canvas', { width: STRIP_WIDE, height: STRIP_WIDE });
  for (const j of order) {
    while (S.exporting || S.orbiting || (inf.video ? vt()?.playing : S.playing)) { await nextFrame(); if (token !== stripToken) return; }
    if (token !== stripToken || (inf.video ? !vt() : clip() !== c)) return;
    const tc = Math.min((j + 0.5) * u, inf.dur), ch = p.h * 2;
    const cv = ui.el('canvas', { width: p.cw, height: ch });
    const g = cv.getContext('2d');
    if (inf.video) {
      const fw = Math.round(ch * (v.aspect || 1.78));
      cv.width = fw;
      const pic = await v.frameAt?.(tc / inf.dur, fw, ch);
      if (token !== stripToken || !vt()) return;
      if (pic) { const sc = ui.el('canvas', { width: fw, height: ch }); putPixels(sc.getContext('2d'), pic); cv.getContext('2d').drawImage(sc, 0, 0); }
    } else {
      const pic = await Promise.resolve().then(() => ctx.engine.renderStripFrame(tc, STRIP_WIDE, STRIP_WIDE, 2)).catch(() => null);
      if (token !== stripToken) return;
      const box = pic && alphaBox(pic);
      if (box) {
        putPixels(src.getContext('2d'), pic);
        const bh = Math.max(box.h * 0.66, 24), bw = bh * (cv.width / cv.height);
        g.drawImage(src, box.cx - bw / 2, box.y - bh * 0.04, bw, bh, 0, 0, cv.width, cv.height);
      }
    }
    stripCache.set(`${key}|${level}|${j}`, { cv, gen });
    if (stripCache.size > 320) stripCache.delete(stripCache.keys().next().value);
    layoutStrip();
    await nextFrame();
  }
}

paintOptions();
