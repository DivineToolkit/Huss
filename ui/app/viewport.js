// The picture: the frame in the export's shape, the render loop, the orbit camera, the overlay (guides, joints),
// the joint editor (pick a dot, drag to turn the joint) and picking the sharp point (app.js viewport + pointer).
import { ctx, $ } from './core.js';
import { settings } from './settings.js';
import * as ui from './ui.js';

const canvas = $('view'), overlay = $('overlay'), frameEl = $('frame');
const S = ctx.state;

/** Sizes the frame to the export shape inside the viewport (app.js layout). */
export function layout() {
  // room around the picture: the floating bar sits above it, the size readout below it
  const vp = $('viewport'), pad = 16, top = 68, bottom = 30;
  const availW = vp.clientWidth - pad * 2, availH = vp.clientHeight - top - bottom;
  if (availW < 32 || availH < 32) return;
  const [ew, eh] = ctx.exportSize(), aspect = ew / eh;
  let w = availW, h = w / aspect;
  if (h > availH) { h = availH; w = h * aspect; }
  w = Math.floor(w); h = Math.floor(h);
  frameEl.style.width = w + 'px'; frameEl.style.height = h + 'px';
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const k = Math.min(1, 2200 / (w * dpr));
  const cw = Math.max(16, Math.round(w * dpr * k)), chh = Math.max(9, Math.round(h * dpr * k));
  if (canvas.width !== cw || canvas.height !== chh) {
    canvas.width = cw; canvas.height = chh;
    ctx.engine?.resize(cw, chh);
    ctx.engine?.invalidate();
  }
  overlay.width = Math.round(w * dpr); overlay.height = Math.round(h * dpr);
  ctx.overlayDirty = true;
  placeReadout();
}

/** The size and format readout sits on the picture's own bottom edge, 8 under it, as wide as the picture. */
function placeReadout() {
  const ro = $('readout');
  if (!ro || frameEl.hidden) return;
  const x = frameEl.offsetLeft, y = frameEl.offsetTop + frameEl.offsetHeight + 8;
  Object.assign(ro.style, { left: x + 'px', top: y + 'px', width: frameEl.offsetWidth + 'px', right: 'auto', bottom: 'auto' });
}
ctx.layout = layout;
new ResizeObserver(layout).observe($('viewport'));

/* ------------------------------------------------------------ render loop */

let last = performance.now();
export function startLoop() {
  function tick(now) {
    requestAnimationFrame(tick);
    const ms = now - last;
    last = now;
    if (document.hidden) return; // the window waits while hidden (exports keep running)
    const e = ctx.engine;
    if (!e) return;
    ctx.tickPlayback?.(ms);
    ctx.tickVideo?.(ms); // W2: video preview playback
    if (S.mode === 'thumbnail') return; // the 3D preview is hidden behind the thumbnail editor
    try {
      const moving = (S.playing && S.mode === 'picture') || !!ctx.videoMoving?.();
      if (e.render(S.orbiting || S.playing || !!ctx.videoPlaying?.(), moving)) {
        e.tuneBatch(ms);
        const s = e.samples();
        $('st-samples').textContent = S.loaded ? `${s.samples} / ${s.target} samples` : '';
        $('progress').classList.toggle('done', !S.loaded || s.samples >= s.target);
        $('progress-bar').style.width = (S.loaded ? e.progress() * 100 : 0) + '%';
      }
    } catch (err) { console.error('render', err); }
    if (ctx.overlayDirty) drawOverlay();
  }
  requestAnimationFrame(tick);
}

/* ------------------------------------------------------------ pointer */

let drag = null;
const pos = (e) => { const r = overlay.getBoundingClientRect(); return { x: ((e.clientX - r.left) / r.width) * overlay.width, y: ((e.clientY - r.top) / r.height) * overlay.height, r }; };

overlay.addEventListener('contextmenu', (e) => e.preventDefault());
overlay.addEventListener('pointerdown', (e) => {
  if (!ctx.engine || !S.loaded) return;
  overlay.setPointerCapture(e.pointerId);
  const p = pos(e);
  if (e.button === 0 && S.pickFocus) { if (focusAt(p)) setPickFocus(false); return; }
  if (e.button === 0 && S.poseMode && !e.altKey) {
    const i = boneAt(p);
    if (i >= 0 && i !== S.selectedBone) { selectBone(i); return; }
    if (S.selectedBone >= 0) { drag = { x: e.clientX, y: e.clientY, joint: S.selectedBone, roll: e.shiftKey }; return; }
  }
  drag = { x: e.clientX, y: e.clientY, pan: e.button !== 0 || e.shiftKey };
  S.orbiting = true; S.angle = null;
});
overlay.addEventListener('pointermove', (e) => {
  if (!ctx.engine) return;
  if (!drag) {
    if (S.poseMode) { const i = boneAt(pos(e)); if (i !== S.hoverBone) { S.hoverBone = i; ctx.overlayDirty = true; } }
    return;
  }
  const h = overlay.getBoundingClientRect().height || 1;
  const dx = (e.clientX - drag.x) / h, dy = (e.clientY - drag.y) / h;
  drag.x = e.clientX; drag.y = e.clientY;
  if (drag.joint != null) {
    // drag turns the joint about the view: sideways = around the view's up, up/down = around its right; Shift = roll
    const k = Math.PI * 1.2;
    if (drag.roll) ctx.engine.rotateTweak(drag.joint, 0, 0, dx * k);
    else ctx.engine.rotateTweak(drag.joint, dx * k, dy * k, 0);
    ctx.overlayDirty = true;
    ctx.emit('pose');
    return;
  }
  if (drag.pan) ctx.engine.pan(dx, dy); else ctx.engine.orbit(dx * 1.4, dy * 1.4);
  ctx.overlayDirty = true;
});
const endDrag = () => {
  if (!drag) return;
  const was = drag;
  drag = null;
  S.orbiting = false;
  ctx.engine?.invalidate();
  ctx.touchPreviews?.();
  ctx.generateStripSoon?.();
  ctx.recordHistory?.(); // one undo step per gesture: a joint turn, an orbit or a pan
  ui.refreshAll();
};
overlay.addEventListener('pointerup', endDrag);
overlay.addEventListener('pointercancel', endDrag);
overlay.addEventListener('wheel', (e) => {
  e.preventDefault();
  if (!ctx.engine || !S.loaded) return;
  ctx.engine.zoom(Math.exp(e.deltaY * 0.0012));
  ctx.overlayDirty = true;
  ctx.touchPreviews?.();
  ctx.recordHistory?.(); // the wheel's steps join into one (350 ms)
}, { passive: false });
overlay.addEventListener('dblclick', (e) => { if (S.mode === 'picture' && S.loaded) focusAt(pos(e)); });

/* ------------------------------------------------------------ focus */

function focusAt(p) {
  const d = ctx.engine.pickFocus(p.x, p.y, overlay.width, overlay.height);
  if (d == null) { ctx.toast('Click on the character to focus there.'); return false; }
  settings.dof.focus = 'point';
  settings.dof.distance = d;
  settings.dof.enabled = true;
  ctx.changed();
  return true;
}
export function setPickFocus(on) {
  if (S.mode !== 'picture') on = false;
  S.pickFocus = on;
  overlay.classList.toggle('pick', on);
  showHint();
}
ctx.setPickFocus = setPickFocus;

function showHint() {
  const h = $('hint');
  const text = S.pickFocus ? 'Click the spot that should be sharp  ·  Esc to cancel'
    : S.poseMode ? (S.selectedBone >= 0 ? 'Drag to turn the joint, with Shift to roll it  ·  Right-drag moves the camera' : 'Click a dot to pick a joint, then drag to turn it') : '';
  h.hidden = !text; h.replaceChildren(ui.el('span', { text }));
}

/* ------------------------------------------------------------ joints */

let screen = []; // [{ i, x, y, z, parent, tweaked }]
let lastTarget = overlay; // the canvas the joints were last drawn on (their screen positions are in its pixels)
function boneAt(p, cv = overlay) {
  if (cv !== lastTarget) return -1;
  const r = cv.getBoundingClientRect();
  const reach = 11 * (cv.width / (r.width || cv.width));
  let best = -1, bestD = reach * reach, bestZ = Infinity;
  for (const b of screen) {
    const d = (b.x - p.x) ** 2 + (b.y - p.y) ** 2;
    if (d < bestD - 4 || (d < reach * reach && Math.abs(d - bestD) <= 4 && b.z < bestZ)) { best = b.i; bestD = d; bestZ = b.z; }
  }
  return best;
}
export function selectBone(i) {
  S.selectedBone = i;
  if (i >= 0) ctx.engine.beginTweak(i);
  // the panel names the picked joint; how to pick one is said once, on the picture (showHint)
  const n = $('bone-name');
  if (n) { n.hidden = i < 0; n.textContent = i >= 0 ? 'Selected: ' + ctx.engine.boneName(i) : ''; }
  ctx.overlayDirty = true;
  showHint();
}
ctx.selectBone = selectBone;
export function setPoseMode(on) {
  S.poseMode = on;
  if (on) { S.playing = false; ctx.syncTimeline?.(); } else selectBone(-1);
  $('btn-pose')?.classList.toggle('on', on);
  $('btn-pose')?.setAttribute('aria-pressed', String(on));
  overlay.classList.toggle('joints', on);
  ctx.overlayDirty = true;
  showHint();
}
ctx.setPoseMode = setPoseMode;

/* ------------------------------------------------------------ overlay */

/** Draws the guides and the joint dots onto `target` (default: the picture's own overlay canvas).
 *  Exposed as ctx.drawOverlay(target?) so Thumbnail mode's 3D posing (thumb/pose3d.js) can draw the joints over
 *  its own canvas: it is safe while S.mode === 'thumbnail' (guides are skipped there; joints draw whenever
 *  S.poseMode is on). Afterwards ctx.boneAt(x, y) picks a joint in that canvas's pixels (-1 = none). */
function drawOverlay(target = overlay) {
  if (target === overlay) ctx.overlayDirty = false;
  const cv = target;
  const g = cv.getContext('2d'), W = cv.width, H = cv.height;
  const px = W / (cv.clientWidth || W);
  g.clearRect(0, 0, W, H);
  const guides = settings.view.guides;
  if (guides !== 'none' && S.loaded && S.mode !== 'thumbnail') {
    g.lineWidth = px; g.strokeStyle = 'rgba(255,255,255,0.18)';
    g.beginPath();
    if (guides === 'thirds') for (const k of [1 / 3, 2 / 3]) { g.moveTo(W * k, 0); g.lineTo(W * k, H); g.moveTo(0, H * k); g.lineTo(W, H * k); }
    if (guides === 'center') { g.moveTo(W / 2, 0); g.lineTo(W / 2, H); g.moveTo(0, H / 2); g.lineTo(W, H / 2); }
    g.stroke();
  }
  screen = [];
  lastTarget = cv;
  if (!S.poseMode || !S.loaded || !ctx.engine) return;
  const f = ctx.engine.bonesOnScreen(W, H);
  const pts = new Map();
  for (let k = 0; k + 5 < f.length; k += 6) {
    const p = { i: f[k], x: f[k + 1], y: f[k + 2], z: f[k + 3], parent: f[k + 4], tweaked: f[k + 5] > 0 };
    pts.set(p.i, p); screen.push(p);
  }
  g.lineWidth = px; g.strokeStyle = 'rgba(220,220,230,0.35)';
  g.beginPath();
  for (const p of pts.values()) { const q = pts.get(p.parent); if (q) { g.moveTo(p.x, p.y); g.lineTo(q.x, q.y); } }
  g.stroke();
  for (const p of pts.values()) {
    const sel = p.i === S.selectedBone, hov = p.i === S.hoverBone;
    g.beginPath();
    g.arc(p.x, p.y, (sel ? 5.5 : hov ? 5 : 3) * px, 0, Math.PI * 2);
    g.fillStyle = sel ? '#ffffff' : p.tweaked ? '#9a9aa2' : hov ? '#ffffff' : 'rgba(215,215,225,0.9)';
    g.fill();
    g.strokeStyle = 'rgba(10,10,14,0.9)'; g.stroke();
    if (sel) { g.beginPath(); g.arc(p.x, p.y, 16 * px, 0, Math.PI * 2); g.strokeStyle = 'rgba(255,255,255,0.7)'; g.stroke(); }
  }
  const label = pts.get(S.hoverBone >= 0 ? S.hoverBone : S.selectedBone);
  if (label) {
    g.font = `${12 * px}px "Segoe UI", sans-serif`;
    const name = ctx.engine.boneName(label.i), tw = g.measureText(name).width;
    g.fillStyle = 'rgba(15,15,20,0.92)';
    g.fillRect(label.x + 9 * px, label.y - 9 * px, tw + 10 * px, 18 * px);
    g.fillStyle = '#fff';
    g.fillText(name, label.x + 14 * px, label.y + 4 * px);
  }
}
ctx.drawOverlay = drawOverlay;
ctx.boneAt = (x, y) => boneAt({ x, y }, lastTarget);
// the joints move with the pose and the camera
ctx.on('pose', () => { ctx.overlayDirty = true; });

/* ------------------------------------------------------------ framing (bar above the picture) */

// [the engine's name for it, the button's]. 'Thumbnail' stays the engine's (and the saved) name; the button says Wide,
// so it is not mistaken for Thumbnail mode
export const FRAMINGS = [['Full body', 'Full'], ['Thumbnail', 'Wide'], ['Waist up', 'Waist'], ['Bust', 'Bust'], ['Close-up', 'Face']];
export function frameShot(kind, resetAngle = false) {
  if (!S.loaded) return;
  S.framing = kind;
  ctx.engine.frameOnPose(kind, resetAngle);
  ctx.recordHistory?.();
  ctx.overlayDirty = true;
  ctx.touchPreviews?.();
  ctx.generateStripSoon?.();
  ui.refreshAll();
}
ctx.frameShot = frameShot;
export function setAngle(name) {
  S.angle = name;
  ctx.engine.setAngle(name);
  ctx.recordHistory?.();
  ctx.overlayDirty = true;
  ctx.touchPreviews?.();
  ctx.generateStripSoon?.();
  ui.refreshAll();
}
ctx.setAngle = setAngle;

ui.seg($('frame-seg'), FRAMINGS.map(([value, label]) => ({ value, label })), { get: () => S.framing, set: (v) => frameShot(v) });
// the preview background comes from ctx.backdrop (app/backdrop.js); thirds stay on the G key

ctx.updateReadout = () => {
  const [w, h] = ctx.exportSize();
  $('ro-left').textContent = S.loaded ? `${w} × ${h}` + (S.mode === 'video' ? '' : ` · ${Math.round(settings.camera.focal)} mm`) : '';
  $('ro-right').textContent = !S.loaded ? '' : S.mode === 'video' ? `${String(settings.video.format).toUpperCase()} · ${settings.video.fps} fps` : (ctx.exportFormatLine?.() || 'PNG · transparent');
};

/* ------------------------------------------------------------ guides (the floating bar's button, or G) */

export function toggleGuides() {
  settings.view.guides = settings.view.guides === 'none' ? 'thirds' : 'none';
  ctx.changed();
}
ctx.toggleGuides = toggleGuides;
$('btn-guides')?.addEventListener('click', toggleGuides);
ui.onRefresh(() => {
  const b = $('btn-guides');
  if (!b) return;
  const on = settings.view?.guides && settings.view.guides !== 'none';
  b.classList.toggle('on', !!on);
  b.setAttribute('aria-pressed', on ? 'true' : 'false');
  b.disabled = !S.loaded;
});
