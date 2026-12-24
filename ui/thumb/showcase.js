// Showcase thumbnail style, made from the user's own Photoshop design: a warm gradient that sinks to black, the
// character's second shot on the right behind a dark fade, the close-up on the left, soft light streaks added on
// top, and a glowing script title with "as <name>" under it. No template file: showcasefx.js draws it all on a
// 1920 x 1080 canvas the way Photoshop draws the PSD, so it works for any game.
//
//   openShowcase(host, ctx, { left, right, bar }, { champion, skin, onDrawn }) -> { ready, close(), exportPng(),
//                                  saveToFootages(), undo(dir), canUndo(dir), rerender(), snapshot(w, h) }
//
// Each shot keeps its own pose and camera ("view"). "Pose in 3D" (or a double-click on the shot) swaps the
// picture for the live 3D view right here (pose3d.js); "Use this view" renders the shot again from it. On the
// picture: click to pick, drag to move (it snaps to the centre and to the other layers, Alt to move freely), the
// corner handles or the scroll wheel resize, arrows nudge (Shift: 10 px), H or Delete hides, Esc lets go, a
// double-click on a text edits its words. What you change is kept per skin (settings key `showcase.<root lower>`),
// the light picture for every skin (`showcase.light`); the renders are kept for the session.

import { icon } from '../app/icons.js';
import * as ui from '../app/ui.js';
import { openPose3D, posing } from './pose3d.js';
import { drawShowcase, processLight, builtinLight, shotMatrix, PSD, W, H } from './showcasefx.js';

const FONTS_URL = new URL('./fonts/', import.meta.url).href;
const renders = new Map(); // root -> { close, small } as canvases, for the session
let fontsReady = null;
// the title's font as in the PSD when it is installed (Birds of Paradise is for personal use, so it is never
// shipped), else Parisienne; the subtitle's is Poppins Medium Italic (SIL Open Font License), shipped
const titleFont = { name: 'Parisienne' };
function loadFonts() {
  if (fontsReady) return fontsReady;
  const add = (fam, src, desc) => new FontFace(fam, src, desc).load().then((f) => { document.fonts.add(f); return true; });
  fontsReady = Promise.all([
    add('Showcase Title', 'local("Birds of Paradise - Personal use Only"), local("BirdsofParadise-PersonaluseOnly")')
      .then(() => { titleFont.name = 'Birds of Paradise'; })
      .catch(() => add('Showcase Title', `url("${FONTS_URL}Parisienne-Regular.ttf")`).catch(() => {})),
    add('Showcase Sub', `url("${FONTS_URL}Poppins-MediumItalic.ttf")`).catch(() => {}),
  ]);
  return fontsReady;
}

const clone = (o) => JSON.parse(JSON.stringify(o));
// the style's own fonts, used when no other is picked
const DEFAULT_FONT = { title: '"Showcase Title"', sub: '"Showcase Sub"' };
const fontLabel = (which) => (which === 'title' ? titleFont.name : 'Poppins');
// an installed font picked by its full name: one FontFace each, loaded on first use
const userFaces = new Map();
let fontList = null;
const installedFonts = (invoke) => (fontList ||= invoke('thumb_fonts').then((l) => l.map((s) => s.trim()).filter((s) => /^[\p{L}\p{N}]/u.test(s))).catch(() => []));
function faceFor(name, onLoad) {
  if (!userFaces.has(name)) {
    const fam = 'Showcase User ' + userFaces.size;
    const face = new FontFace(fam, `local("${name.replace(/["\\]/g, '')}")`);
    const entry = { fam, done: false };
    entry.loaded = face.load().then((f) => { document.fonts.add(f); }).catch(() => {}).finally(() => { entry.done = true; });
    userFaces.set(name, entry);
  }
  const entry = userFaces.get(name);
  // drawn before it loaded: draw again once it has
  if (onLoad && !entry.done && !entry.waiting) { entry.waiting = true; entry.loaded.then(onLoad); }
  return entry;
}
const canvas = (w = W, h = H) => { const c = document.createElement('canvas'); c.width = w; c.height = h; return c; };

// the light picture, kept for every skin: null until read, then { url, canvas } or false (the built-in light)
let lightPic = null;
async function readLight(invoke) {
  if (lightPic !== null) return lightPic;
  try {
    const url = await invoke('settings_get', { key: 'showcase.light' });
    if (typeof url === 'string' && url.startsWith('data:image/')) {
      const img = new Image();
      img.src = url;
      await img.decode();
      lightPic = { url, canvas: processLight(img) };
    } else lightPic = false;
  } catch { lightPic = false; }
  return lightPic;
}

// As in the PSD ("Apollo" over "as asta"): the title is the champion or hero, the line under it the skin, in
// lower case. A Huss render is square: drawn this wide, the character comes out about as big as in the PSD
// and the shots' framing (close-up, waist up) puts the face about where the PSD has it 100 px right and 120 up
const SHOT = { close: { w: 1807, dx: 100, dy: -120 }, small: { w: 1241, dx: 80, dy: -50 } };
function defaults(champion, skin) {
  return {
    v: 2,
    title: { show: true, text: champion || skin || 'Skin', font: undefined, x: Math.round((PSD.title.x + PSD.title.advance) * 100) / 100, y: Math.round(PSD.title.y * 100) / 100, scale: 1, glow: 1, top: '#e6b567', bottom: '#f3f9ff' },
    sub: { show: true, text: champion && skin ? 'as ' + skin.toLowerCase() : '', font: undefined, x: Math.round((PSD.sub.x + PSD.sub.advance) * 100) / 100, y: Math.round(PSD.sub.y * 100) / 100, scale: 1, color: '#e9eeff' },
    bg: { top: '#caa66d' },
    light: { show: true, strength: 1 },
    shots: {
      small: { show: true, x: Math.round(PSD.small.x + SHOT.small.dx), y: Math.round(PSD.small.y + SHOT.small.dy), w: SHOT.small.w, angle: PSD.small.angle, view: null },
      close: { show: true, x: Math.round(PSD.close.x + SHOT.close.dx), y: Math.round(PSD.close.y + SHOT.close.dy), w: SHOT.close.w, angle: PSD.close.angle, view: null },
    },
  };
}

export async function openShowcase(host, ctx, panes = {}, opts = {}) {
  const S = ctx.state, engine = ctx.engine, invoke = ctx.invoke;
  const root = S.root || '';
  const key = 'showcase.' + root.toLowerCase();
  const champion = opts.champion || '', skin = opts.skin || '';
  let D = defaults(champion, skin);
  let closed = false, selected = null;
  const shots = renders.get(root) || { close: null, small: null };
  renders.set(root, shots);
  const listeners = [];
  const on = (t, ev, fn, o) => { t.addEventListener(ev, fn, o); listeners.push(() => t.removeEventListener(ev, fn, o)); };
  const live = new Set(); // the right panel's refreshers

  /* ---------- frame: the picture where the 3D view was, the list left, settings right ---------- */
  // the template editor's stylesheet: the same stage, list rows and buttons
  if (!document.querySelector('link[data-hthumb]')) document.head.append(ui.el('link', { rel: 'stylesheet', href: new URL('./editor.css', import.meta.url).href, 'data-hthumb': '' }));
  host.replaceChildren();
  const pic = canvas();
  const pctx = pic.getContext('2d');
  const view = ui.el('canvas', { class: 'ht-view' });
  const overlay = ui.el('canvas', { class: 'ht-overlay' });
  const busyBar = ui.el('b'), busyText = ui.el('span');
  const busyBox = ui.el('div', { class: 'ht-busy', hidden: true }, [busyText, ui.el('i', {}, [busyBar])]);
  const frame = ui.el('div', { class: 'ht-frame' }, [view, overlay, busyBox]);
  const fit = ui.el('div', { class: 'ht-fit' }, [frame]);
  const rootEl = ui.el('div', { class: 'hthumb ht-app', tabindex: '-1' }, [ui.el('section', { class: 'ht-stage' }, [fit])]);
  host.append(rootEl);
  const list = ui.el('div', { class: 'ht-list' });
  panes.left?.append(list);
  const props = panes.right;
  const bar = panes.bar;
  const vctx = view.getContext('2d'), octx = overlay.getContext('2d');

  function busy(text, p = null) {
    busyBox.hidden = !text;
    busyText.textContent = text || '';
    busyBox.classList.toggle('spin', p == null);
    busyBar.style.width = p == null ? '' : Math.round(p * 100) + '%';
  }
  const ro = new ResizeObserver(() => layout());
  ro.observe(fit);
  function layout() {
    const r = fit.getBoundingClientRect(), pad = 48;
    const w = Math.max(160, Math.min(r.width - pad, (r.height - pad) * 16 / 9));
    frame.style.width = Math.round(w) + 'px';
    frame.style.height = Math.round(w * 9 / 16) + 'px';
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    for (const c of [view, overlay]) {
      const cw = Math.round(w * dpr), ch = Math.round(w * 9 / 16 * dpr);
      if (c.width !== cw || c.height !== ch) { c.width = cw; c.height = ch; }
    }
    paintView();
  }
  function paintView() {
    vctx.imageSmoothingQuality = 'high';
    vctx.drawImage(pic, 0, 0, view.width, view.height);
    paintOverlay();
  }

  /* ---------- drawing ---------- */
  const boxes = {}; // what each layer covers on the picture, for picking and the outline
  const fontOf = (which, name) => (name ? `"${faceFor(name, () => redraw()).fam}", ${DEFAULT_FONT[which]}` : DEFAULT_FONT[which]);
  const measurer = canvas(8, 8).getContext('2d');
  /** One line of words as showcasefx draws it: right aligned to x, on the baseline y; a title too wide for the
   *  picture is made smaller so it starts 40 px in from the left edge. */
  function line(which) {
    const t = D[which], font = fontOf(which, t.font);
    let size = (which === 'title' ? PSD.title.size : PSD.sub.size) * t.scale;
    measurer.font = `${size}px ${font}`;
    const wd = measurer.measureText(t.text || '').width;
    if (wd > 0 && t.x - wd < 40) size *= Math.max(0.2, (t.x - 40) / wd);
    return { show: t.show, text: t.text || '', x: t.x, y: t.y, size, font, align: 'right' };
  }
  function wordsFx() {
    return {
      title: { ...line('title'), glow: D.title.glow, top: D.title.top, bottom: D.title.bottom },
      sub: { ...line('sub'), color: D.sub.color },
    };
  }

  /** Where a shot's character is (not its whole picture): from the render's alpha, once per render. */
  function contentBox(img) {
    if (img._box) return img._box;
    img._a ||= img.getContext('2d').getImageData(0, 0, img.width, img.height).data;
    const a = img._a, w = img.width, h = img.height;
    let x0 = w, y0 = h, x1 = -1, y1 = -1;
    for (let y = 0; y < h; y += 2) {
      for (let x = 0; x < w; x += 2) {
        if (a[(y * w + x) * 4 + 3] > 40) { if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y; }
      }
    }
    img._box = x1 < 0 ? { x0: 0, y0: 0, x1: w, y1: h } : { x0, y0, x1: Math.min(w, x1 + 2), y1: Math.min(h, y1 + 2) };
    return img._box;
  }
  /** The shot's character on the picture: its box turned with the shot, then the box around that. */
  function shotBox(id) {
    const img = shots[id], s = D.shots[id], b = contentBox(img), m = shotMatrix(img, s);
    const pts = [[b.x0, b.y0], [b.x1, b.y0], [b.x1, b.y1], [b.x0, b.y1]].map(([u, v]) => [m[0] * u + m[2] * v + m[4], m[1] * u + m[3] * v + m[5]]);
    const xs = pts.map((p) => p[0]), ys = pts.map((p) => p[1]);
    const x0 = Math.min(...xs), y0 = Math.min(...ys);
    return { x: x0, y: y0, w: Math.max(...xs) - x0, h: Math.max(...ys) - y0 };
  }

  function compose(g = pctx) {
    const b = drawShowcase(g, { bg: D.bg, light: D.light, shots: D.shots, words: wordsFx() }, { close: shots.close, small: shots.small, light: lightPic ? lightPic.canvas : null });
    boxes.title = b.title; boxes.sub = b.sub;
    for (const id of ['close', 'small']) boxes[id] = D.shots[id].show && shots[id] ? shotBox(id) : null;
  }

  let raf = 0;
  function redraw() {
    if (raf || closed) return;
    raf = requestAnimationFrame(() => { raf = 0; if (closed) return; compose(); paintView(); if (shots.close || shots.small) opts.onDrawn?.(); });
  }

  /* ---------- picking, dragging, resizing and scrolling on the picture ---------- */
  const LAYERS = [
    { id: 'title', label: 'Title', icon: 'type' },
    { id: 'sub', label: 'Subtitle', icon: 'type' },
    { id: 'close', label: 'Close-up', icon: 'user' },
    { id: 'small', label: 'Second shot', icon: 'user' },
    { id: 'look', label: 'Background and light', icon: 'sliders' },
  ];
  const TEXT = new Set(['title', 'sub']);
  const alphaAt = (id, px, py) => {
    const img = shots[id], s = D.shots[id];
    if (!img) return false;
    // the picture point under (px, py): the shot's placing undone
    const [a, b, c, d, e, f] = shotMatrix(img, s), det = a * d - b * c;
    const u = Math.floor((d * (px - e) - c * (py - f)) / det), v = Math.floor((-b * (px - e) + a * (py - f)) / det);
    if (u < 0 || v < 0 || u >= img.width || v >= img.height) return false;
    img._a ||= img.getContext('2d').getImageData(0, 0, img.width, img.height).data;
    return img._a[(v * img.width + u) * 4 + 3] > 40;
  };
  const inBox = (b, x, y) => b && x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h;
  function pick(x, y) {
    if (inBox(boxes.sub, x, y)) return 'sub';
    if (inBox(boxes.title, x, y)) return 'title';
    if (boxes.close && alphaAt('close', x, y)) return 'close';
    if (boxes.small && inBox(boxes.small, x, y) && alphaAt('small', x, y)) return 'small';
    return null;
  }
  const docPoint = (e) => { const r = overlay.getBoundingClientRect(); return [((e.clientX - r.left) / r.width) * W, ((e.clientY - r.top) / r.height) * H]; };
  const screenK = () => (overlay.getBoundingClientRect().width || W) / W; // screen px per picture px
  const posOf = (id) => (id === 'title' || id === 'sub' ? D[id] : D.shots[id]);

  /** Makes a layer f times as big, with the picture point (ax, ay) staying where it is. */
  function scaleLayer(id, f, ax, ay) {
    if (id === 'title' || id === 'sub') {
      const t = D[id], s = Math.min(4, Math.max(0.2, t.scale * f)); f = s / t.scale;
      t.x = Math.round(ax + (t.x - ax) * f); t.y = Math.round(ay + (t.y - ay) * f); t.scale = Math.round(s * 1000) / 1000;
    } else {
      const s = D.shots[id], nw = Math.min(5000, Math.max(200, s.w * f)); f = nw / s.w;
      s.x = Math.round(ax + (s.x - ax) * f); s.y = Math.round(ay + (s.y - ay) * f); s.w = Math.round(nw);
    }
  }
  /** The outline of a layer as drawn: its box, clamped to the picture. */
  function outline(id) {
    const b = boxes[id];
    if (!b || b.w <= 0 || b.h <= 0) return null;
    const x0 = Math.max(b.x, 0), y0 = Math.max(b.y, 0), x1 = Math.min(b.x + b.w, W), y1 = Math.min(b.y + b.h, H);
    if (x1 <= x0 || y1 <= y0) return null;
    return [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
  }
  function handleAt(x, y) {
    if (!selected || selected === 'look' || !posOf(selected)?.show) return -1;
    const q = outline(selected), tol = 9 / screenK();
    if (!q) return -1;
    return q.findIndex(([cx, cy]) => Math.abs(x - cx) <= tol && Math.abs(y - cy) <= tol);
  }

  // snapping: the moved layer's edges and middle to the picture's middle and edges and to the other layers
  let guides = [];
  function snap(id, b, dx, dy) {
    guides = [];
    const tol = 7 / screenK();
    const xs = [[0, 0], [W / 2, 1], [W, 0]], ys = [[0, 0], [H / 2, 1], [H, 0]];
    for (const o of ['title', 'sub', 'close', 'small']) {
      const c = o !== id && posOf(o).show ? boxes[o] : null;
      if (!c) continue;
      xs.push([c.x, 0], [c.x + c.w, 0]);
      if (o === 'title' || o === 'sub') xs.push([c.x + c.w / 2, 0]);
      ys.push([c.y, 0], [c.y + c.h, 0]);
    }
    const best = (feats, targets) => {
      let m = null;
      for (const f of feats) for (const [t] of targets) { const d = t - f; if (Math.abs(d) <= tol && (!m || Math.abs(d) < Math.abs(m.d))) m = { d, t }; }
      return m;
    };
    const nx = b.x + dx, ny = b.y + dy;
    const sx = best([nx, nx + b.w / 2, nx + b.w], xs), sy = best([ny, ny + b.h / 2, ny + b.h], ys);
    if (sx) { dx += sx.d; guides.push({ x: sx.t }); }
    if (sy) { dy += sy.d; guides.push({ y: sy.t }); }
    return [dx, dy];
  }

  let drag = null, hover = null, hoverFromList = false;
  on(overlay, 'pointerdown', (e) => {
    if (e.button !== 0 || posing()) return;
    endInline(true);
    rootEl.focus({ preventScroll: true });
    const [x, y] = docPoint(e);
    const h = handleAt(x, y);
    if (h >= 0) {
      const q = outline(selected), [ax, ay] = q[(h + 2) % 4];
      drag = { kind: 'scale', id: selected, ax, ay, d0: Math.max(4, Math.hypot(x - ax, y - ay)), start: clone(posOf(selected)), moved: false };
    } else {
      const id = pick(x, y);
      select(id);
      if (!id) return;
      const p = posOf(id), b = boxes[id];
      drag = { kind: 'move', id, x, y, ox: p.x, oy: p.y, box: b ? { ...b } : null, moved: false };
    }
    try { overlay.setPointerCapture(e.pointerId); } catch { /* a synthetic event */ }
  });
  on(overlay, 'pointermove', (e) => {
    const [x, y] = docPoint(e);
    if (!drag) {
      if (posing()) return;
      const h = handleAt(x, y), id = h >= 0 ? selected : pick(x, y);
      overlay.className = 'ht-overlay ' + (h >= 0 ? (h % 2 ? 'scale2' : 'scale') : id ? 'move' : '');
      if (id !== hover || hoverFromList) { hover = id; hoverFromList = false; paintOverlay(); }
      return;
    }
    if (drag.kind === 'scale') {
      Object.assign(posOf(drag.id), clone(drag.start));
      scaleLayer(drag.id, Math.hypot(x - drag.ax, y - drag.ay) / drag.d0, drag.ax, drag.ay);
    } else {
      let dx = x - drag.x, dy = y - drag.y;
      if (e.shiftKey) { if (Math.abs(dx) > Math.abs(dy)) dy = 0; else dx = 0; } // straight across or up and down
      if (drag.box && !e.altKey) [dx, dy] = snap(drag.id, drag.box, dx, dy); else guides = [];
      const p = posOf(drag.id);
      p.x = Math.round((drag.ox + dx) * 100) / 100; p.y = Math.round((drag.oy + dy) * 100) / 100;
    }
    drag.moved = true;
    redraw();
  });
  const endDrag = () => { if (!drag) return; const moved = drag.moved; drag = null; guides = []; if (moved) { changed(); live.forEach((f) => f()); } paintOverlay(); };
  on(overlay, 'pointerup', endDrag);
  on(overlay, 'pointercancel', endDrag);
  on(overlay, 'pointerleave', () => { if (!drag && hover) { hover = null; paintOverlay(); } });
  on(overlay, 'wheel', (e) => {
    if (posing()) return;
    const [x, y] = docPoint(e);
    const id = selected && selected !== 'look' ? selected : pick(x, y);
    if (!id || id === 'look') return;
    e.preventDefault();
    scaleLayer(id, e.deltaY < 0 ? 1.04 : 1 / 1.04, x, y);
    redraw(); changedSoon();
  }, { passive: false });
  on(overlay, 'dblclick', (e) => {
    if (posing()) return;
    const [x, y] = docPoint(e);
    const id = pick(x, y);
    if (!id) return;
    select(id);
    if (TEXT.has(id)) editInline(id);
    else poseIn3D(id);
  });

  function paintOverlay() {
    octx.clearRect(0, 0, overlay.width, overlay.height);
    const k = overlay.width / W, px = 1 / k; // one device pixel, in picture units
    const dpr = overlay.width / (overlay.getBoundingClientRect().width || overlay.width);
    octx.save();
    octx.scale(k, k);
    const path = (q) => { octx.beginPath(); q.forEach(([x, y], i) => (i ? octx.lineTo(x, y) : octx.moveTo(x, y))); octx.closePath(); };
    // what the pointer is over
    if (hover && hover !== selected && !drag) {
      const q = outline(hover);
      if (q) { path(q); octx.lineWidth = dpr * px; octx.strokeStyle = 'rgba(255,255,255,.55)'; octx.stroke(); }
    }
    // the picked layer: its outline and four handles
    const q = selected && selected !== 'look' && posOf(selected)?.show ? outline(selected) : null;
    if (q) {
      path(q);
      octx.lineWidth = 1.5 * dpr * px; octx.strokeStyle = '#0485f7'; octx.stroke();
      if (!drag || drag.kind === 'scale') {
        const s = 8 * dpr * px;
        for (let [cx, cy] of q) {
          // kept whole inside the picture
          cx = Math.min(W - s / 2, Math.max(s / 2, cx)); cy = Math.min(H - s / 2, Math.max(s / 2, cy));
          octx.fillStyle = '#fcfcfc'; octx.fillRect(cx - s / 2, cy - s / 2, s, s);
          octx.lineWidth = 1.5 * dpr * px; octx.strokeStyle = '#0485f7'; octx.strokeRect(cx - s / 2, cy - s / 2, s, s);
        }
      }
    }
    // snapping guides
    if (guides.length) {
      octx.lineWidth = dpr * px; octx.strokeStyle = 'rgba(4,133,247,.9)'; octx.setLineDash([6 * dpr * px, 4 * dpr * px]);
      octx.beginPath();
      for (const g of guides) { if (g.x != null) { octx.moveTo(g.x, 0); octx.lineTo(g.x, H); } else { octx.moveTo(0, g.y); octx.lineTo(W, g.y); } }
      octx.stroke();
    }
    octx.restore();
  }

  /* ---------- the keyboard on the picture: nudge, hide, let go, edit the words ---------- */
  on(document, 'keydown', (e) => {
    if (closed || !rootEl.isConnected || posing() || inline) return;
    if (document.querySelector('.wn-veil:not([hidden])') || fontPop || document.querySelector('.pop')) return;
    const t = e.target;
    const typing = (t instanceof HTMLInputElement && !['checkbox', 'button'].includes(t.type)) || t instanceof HTMLTextAreaElement || t instanceof HTMLSelectElement;
    if (typing || e.ctrlKey || e.metaKey || e.altKey) return;
    const id = selected && selected !== 'look' ? selected : null;
    if (e.key === 'Escape' && selected) { e.preventDefault(); select(null); return; }
    if (!id) return;
    const d = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }[e.key];
    if (d) {
      e.preventDefault();
      const p = posOf(id), n = e.shiftKey ? 10 : 1;
      p.x += d[0] * n; p.y += d[1] * n;
      redraw(); changedSoon();
    } else if (e.code === 'KeyH' || e.key === 'Delete' || e.key === 'Backspace') {
      e.preventDefault();
      setShown(id, e.code === 'KeyH' ? !posOf(id).show : false);
    } else if (e.key === 'Enter' && TEXT.has(id) && !(t instanceof HTMLButtonElement) && !t.closest?.('.ht-row')) {
      e.preventDefault();
      editInline(id);
    }
  });
  function setShown(id, show) {
    posOf(id).show = show;
    rows.get(id)?.sync?.();
    changed();
    if (!show) ctx.toast(`${LAYERS.find((l) => l.id === id).label} hidden. Press H to show it again.`);
  }

  /* ---------- the words, typed right on the picture ---------- */
  let inline = null;
  function editInline(id) {
    endInline(true);
    const b = boxes[id];
    if (!b) return;
    const obj = D[id], was = obj.text;
    const input = ui.el('input', { type: 'text', class: 'ht-inline', spellcheck: 'false', 'aria-label': LAYERS.find((l) => l.id === id).label });
    input.value = was || '';
    const k = screenK(), fw = frame.clientWidth, fh = frame.clientHeight;
    const w = Math.min(fw - 16, Math.max(220, Math.min(b.w, W) * k));
    // under the words (over them when there is no room), so what is typed shows on the picture as it goes
    const cx = (Math.max(0, b.x) + Math.min(b.w, W) / 2) * k, below = (b.y + b.h) * k + 8, above = b.y * k - 40;
    input.style.width = Math.round(w) + 'px';
    input.style.left = Math.round(Math.min(fw - w - 8, Math.max(8, cx - w / 2))) + 'px';
    input.style.top = Math.round(below + 32 <= fh - 8 ? below : above >= 8 ? above : Math.max(8, fh - 40)) + 'px';
    input.addEventListener('input', () => { obj.text = input.value; redraw(); });
    input.addEventListener('keydown', (e) => {
      e.stopPropagation();
      if (e.key === 'Enter') { e.preventDefault(); endInline(true); }
      if (e.key === 'Escape') { e.preventDefault(); endInline(false); }
    });
    input.addEventListener('blur', () => endInline(true));
    frame.append(input);
    inline = { id, input, was };
    input.focus(); input.select();
  }
  function endInline(keep) {
    if (!inline) return;
    const { id, input, was } = inline;
    inline = null;
    input.remove();
    if (!keep) { D[id].text = was; redraw(); }
    else if (D[id].text !== was) changed();
    live.forEach((f) => f());
    paintPreviews();
    rootEl.focus({ preventScroll: true });
  }

  /* ---------- the layer list and each layer's settings ---------- */
  const rows = new Map();
  // the list as the Template's: the whole picture's settings first, then the layers by kind, front to back
  const SECTIONS = [[null, ['look']], ['Text', ['title', 'sub']], ['Character', ['close', 'small']]];
  function fillList() {
    rows.clear();
    list.replaceChildren(...SECTIONS.map(([cap, ids]) => ui.el('div', { class: 'ht-sect' }, [
      cap ? ui.el('div', { class: 'ht-cap' }, [ui.el('span', { class: 'ht-ct', text: cap }), ui.el('span', { class: 'ht-n', text: String(ids.length) })]) : null,
      ...ids.map(rowOf),
    ])));
    paintPreviews();
    markBusy();
    for (const [id, r] of rows) r.row.classList.toggle('on', (selected || 'look') === id);
  }
  function rowOf(id) {
    const L = LAYERS.find((l) => l.id === id);
    const pv = ui.el('span', { class: 'ht-pv' }, [svg(L.icon)]);
    const row = ui.el('div', { class: 'ht-row' + (id === 'look' ? ' global' : ''), role: 'button', tabindex: '0', title: L.label, 'data-id': id }, [pv, ui.el('span', { class: 'ht-nm', text: L.label })]);
    const r = { row, pv };
    if (id === 'close' || id === 'small') {
      const p = ui.el('button', { type: 'button', class: 'ht-ib sm', title: 'Pose in 3D', 'aria-label': 'Pose in 3D' }, [svg('pose')]);
      p.addEventListener('click', (e) => { e.stopPropagation(); poseIn3D(id); });
      row.append(p);
    }
    if (id !== 'look') {
      const o = () => posOf(id);
      const eye = ui.el('button', { type: 'button', class: 'ht-ib sm', title: 'Hide (H)' }, [svg('eye')]);
      r.sync = () => { const s = o(); eye.replaceChildren(svg(s.show ? 'eye' : 'eye-off')); eye.title = s.show ? 'Hide (H)' : 'Show (H)'; eye.setAttribute('aria-label', eye.title); row.classList.toggle('off', !s.show); };
      eye.addEventListener('click', (e) => { e.stopPropagation(); o().show = !o().show; r.sync(); changed(); });
      r.sync();
      row.append(eye);
    }
    row.addEventListener('click', () => select(id));
    row.addEventListener('dblclick', () => { if (TEXT.has(id)) editInline(id); else if (id === 'close' || id === 'small') poseIn3D(id); });
    row.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); select(id); } });
    row.addEventListener('pointerenter', () => { if (id !== 'look') { hover = id; hoverFromList = true; paintOverlay(); } });
    row.addEventListener('pointerleave', () => { if (hover === id) { hover = null; hoverFromList = false; paintOverlay(); } });
    rows.set(id, r);
    return row;
  }
  /** Each row's small picture: the shot's face and shoulders, each text in its own font and colours. */
  const PV = [100, 56];
  function pvCanvas(r) {
    let c = r.pv.querySelector('canvas');
    if (!c) { c = canvas(...PV); r.pv.replaceChildren(c); }
    const g = c.getContext('2d');
    g.setTransform(1, 0, 0, 1, 0, 0);
    g.clearRect(0, 0, PV[0], PV[1]);
    return g;
  }
  function pvText(g, text, font, fill, { pad = 10, max = 34 } = {}) {
    text = String(text || '').trim();
    if (!text) return;
    g.font = `${max}px ${font}`;
    const m = g.measureText(text), k = Math.min(1, (PV[0] - 2 * pad) / Math.max(1, m.width));
    g.font = `${Math.max(8, Math.floor(max * k))}px ${font}`;
    g.textAlign = 'center'; g.textBaseline = 'middle';
    g.fillStyle = fill(g, g.measureText(text).width);
    g.fillText(text, PV[0] / 2, PV[1] / 2 + 1);
  }
  function paintPreviews() {
    for (const id of ['close', 'small']) {
      const r = rows.get(id), img = shots[id];
      if (!r || !img) continue;
      const g = pvCanvas(r), b = contentBox(img);
      // the top of the character (the face), filling the width
      const cw = (b.x1 - b.x0), s = Math.max(PV[0] / cw, PV[1] / (img.height * 0.5));
      const ox = (PV[0] - img.width * s) / 2 + ((img.width - b.x0 - b.x1) / 2) * s;
      g.drawImage(img, ox, -b.y0 * s + 2, img.width * s, img.height * s);
    }
    const t = rows.get('title');
    // the title's gold-to-white fade, top to bottom
    if (t) pvText(pvCanvas(t), D.title.text, fontOf('title', D.title.font), (g) => { const gr = g.createLinearGradient(0, PV[1] * 0.2, 0, PV[1] * 0.75); gr.addColorStop(0, D.title.top); gr.addColorStop(1, D.title.bottom); return gr; }, { max: 36 });
    const u = rows.get('sub');
    if (u) pvText(pvCanvas(u), D.sub.text, fontOf('sub', D.sub.font), () => D.sub.color, { max: 22 });
    const lk = rows.get('look');
    if (lk) {
      // the background's gradient with the light added, as on the picture
      const g = pvCanvas(lk);
      const gr = g.createLinearGradient(0, 0, 0, PV[1]);
      gr.addColorStop(0, D.bg.top); gr.addColorStop(0.65, '#010101');
      g.fillStyle = gr; g.fillRect(0, 0, PV[0], PV[1]);
      if (D.light.show) { g.globalCompositeOperation = 'lighter'; g.globalAlpha = Math.min(1, D.light.strength); g.drawImage(lightPic ? lightPic.canvas : builtinLight(), 0, 0, PV[0], PV[1]); }
    }
  }
  let pvTimer = 0;
  const previewsSoon = () => { clearTimeout(pvTimer); pvTimer = setTimeout(paintPreviews, 120); };
  // the shots being rendered: a spinner on their rows
  const renderingIds = new Set();
  function markBusy() { for (const id of ['close', 'small']) rows.get(id)?.row.classList.toggle('busy', renderingIds.has(id)); }
  function select(id) {
    if (selected !== id) endInline(true);
    selected = id;
    for (const [k, r] of rows) r.row.classList.toggle('on', k === (id || 'look'));
    fillProps();
    paintOverlay();
  }

  function svg(name) { const s = icon(name, 16) || document.createElementNS('http://www.w3.org/2000/svg', 'svg'); s.classList.add('hi'); return s; }
  function words(g, label, obj, key) {
    const input = ui.el('input', { type: 'text', spellcheck: 'false', 'aria-label': label });
    input.value = obj[key] || '';
    input.addEventListener('input', () => { obj[key] = input.value; redraw(); changedSoon(); });
    input.addEventListener('keydown', (e) => e.stopPropagation());
    live.add(() => { if (document.activeElement !== input) input.value = obj[key] || ''; });
    g.append(ui.el('label', { class: 'ctl box text' }, [ui.el('span', { class: 'lbl', text: label }), input]));
  }
  const upd = { onChange: () => { redraw(); changedSoon(); } };
  function fillProps() {
    if (!props) return;
    live.clear();
    props.replaceChildren();
    ui.collect(live, () => {
      const id = selected || 'look';
      const L = LAYERS.find((l) => l.id === id);
      // the whole style's reset sits in the heading, as every panel's Reset does
      ui.header(props, L.label, id === 'look' ? { action: ui.el('button', { type: 'button', text: 'Start over', title: 'Start over\nEvery setting of this style back to how it starts. The poses stay', onclick: () => startOver() }) } : {});
      if (id === 'title') {
        const g = ui.group(props, 'Text');
        words(g, 'Words', D.title, 'text');
        fontPick(g, D.title, 'font', 'title');
        const s = ui.group(props, 'Style');
        ui.slider(s, 'Size', D.title, 'scale', { min: 0.2, max: 4, step: 0.01, ...ui.pct, ...upd });
        ui.slider(s, 'Glow', D.title, 'glow', { min: 0, max: 1.8, step: 0.01, ...ui.pct, ...upd, title: 'The warm glow around the title' });
        ui.color(s, 'Top colour', D.title, 'top', { ...upd, title: 'The words fade from this colour at the top' });
        ui.color(s, 'Bottom colour', D.title, 'bottom', { ...upd, title: 'into this one at the bottom' });
        ui.note(props, 'Drag the title to move it, a corner to resize it. Double-click it to change the words.');
      } else if (id === 'sub') {
        const g = ui.group(props, 'Text');
        words(g, 'Words', D.sub, 'text');
        fontPick(g, D.sub, 'font', 'sub');
        const s = ui.group(props, 'Style');
        ui.slider(s, 'Size', D.sub, 'scale', { min: 0.2, max: 4, step: 0.01, ...ui.pct, ...upd });
        ui.color(s, 'Colour', D.sub, 'color', upd);
        ui.note(props, 'Drag the subtitle to move it, a corner to resize it. Double-click it to change the words.');
      } else if (id === 'close' || id === 'small') {
        const s = D.shots[id];
        const g = ui.group(props, 'Pose');
        ui.buttons(g, [
          { label: 'Pose in 3D', icon: 'pose', onClick: () => poseIn3D(id), title: 'Pose in 3D\nShows this shot in the 3D view, right here. Pick a pose, turn and zoom the camera, then use the view (or double-click the shot)' },
          { label: 'Render again', icon: 'refresh', onClick: () => renderShots([id]), title: 'Render again\nRenders this shot again with its pose, the light of Picture mode and the current quality' },
        ]);
        ui.note(g, s.view ? 'This shot keeps its own pose and camera.' : 'Starts from the pose in the 3D view.');
        const p = ui.group(props, 'Place');
        ui.slider(p, 'Size', s, 'w', { min: 200, max: 5000, step: 1, unit: ' px', ...upd });
        ui.slider(p, 'Turn', s, 'angle', { min: -30, max: 30, step: 0.1, unit: '°', ...upd });
        ui.note(props, 'Drag the character to move it. Drag a corner or scroll to resize.');
      } else {
        const b = ui.group(props, 'Background');
        ui.color(b, 'Top colour', D.bg, 'top', { ...upd, title: 'The background fades from this colour at the top to black at the bottom' });
        const l = ui.group(props, 'Light');
        ui.toggle(l, 'Show', D.light, 'show', upd);
        ui.slider(l, 'Strength', D.light, 'strength', { min: 0, max: 2, step: 0.01, ...ui.pct, ...upd, title: 'How much of the light is added over the picture' });
        ui.buttons(l, [
          { label: 'Use a picture…', icon: 'image', onClick: () => pickLight(), title: 'Use a picture\nAny picture of light streaks or flares on black. It is greyed, darkened and added over the characters, under the words. Kept for every skin' },
          lightPic ? { label: 'Built-in light', onClick: () => setLight(null), title: 'Built-in light\nBack to the soft streaks this style comes with' } : null,
        ].filter(Boolean));
        ui.note(l, lightPic ? 'Your picture, for every skin.' : 'The built-in streaks and sparkles.');
      }
    });
  }

  /* ---------- the light picture, kept for every skin ---------- */
  function pickLight() {
    const input = ui.el('input', { type: 'file', accept: 'image/*' });
    input.addEventListener('change', async () => {
      const f = input.files?.[0];
      if (!f) return;
      try {
        const b = await createImageBitmap(f);
        // kept as the picture's 1920 x 1080 middle (the most the light layer shows)
        const c = canvas(), g = c.getContext('2d'), k = Math.max(W / b.width, H / b.height);
        g.fillStyle = '#000'; g.fillRect(0, 0, W, H);
        g.imageSmoothingQuality = 'high';
        g.drawImage(b, (W - b.width * k) / 2, (H - b.height * k) / 2, b.width * k, b.height * k);
        b.close?.();
        await setLight(c);
      } catch { ctx.toast('That picture could not be opened.', 'error'); }
    });
    input.click();
  }
  async function setLight(c) {
    if (!c) {
      lightPic = false;
      invoke('settings_set', { key: 'showcase.light', value: null }).catch(() => {});
    } else {
      const url = c.toDataURL('image/jpeg', 0.92);
      lightPic = { url, canvas: processLight(c) };
      invoke('settings_set', { key: 'showcase.light', value: url }).catch(() => ctx.toast('The picture could not be kept for next time.', 'error'));
    }
    redraw(); fillProps(); paintPreviews();
  }

  /* ---------- fonts: the style's own, or any installed one, searchable ---------- */
  function fontPick(g, obj, k, which) {
    const none = fontLabel(which) + ' (style)';
    const value = ui.el('span', { class: 'select-value' });
    const chev = icon('chevron-down', 16); chev.classList.add('select-chevron');
    const trig = ui.el('button', { type: 'button', class: 'select-trigger', 'aria-haspopup': 'listbox' }, [value, chev]);
    const show = () => { value.textContent = obj[k] || none; value.style.fontFamily = obj[k] ? `"${faceFor(obj[k]).fam}"` : ''; };
    show(); live.add(show);
    const sample = () => D[which].text || 'Aa';
    trig.addEventListener('click', () => openFonts(trig, () => obj[k], (v) => { obj[k] = v; show(); changed(); }, none, sample().trim().slice(0, 14)));
    g.append(ui.el('div', { class: 'ctl box pick' }, [ui.el('span', { class: 'lbl', text: 'Font' }), trig]));
  }
  let fontPop = null;
  function closeFonts() { if (!fontPop) return; fontPop.close(); fontPop = null; }
  function openFonts(trig, get, pickFont, none, sample) {
    if (fontPop?.trig === trig) { closeFonts(); return; }
    closeFonts();
    const q = ui.el('input', { type: 'text', placeholder: 'Search fonts', spellcheck: 'false', 'aria-label': 'Search fonts' });
    const search = ui.el('label', { class: 'search-box' }, [icon('search', 16), q]);
    const rowsEl = ui.el('div', { class: 'ht-fonts', role: 'listbox' });
    const pop = ui.el('div', { class: 'pop ht-fontpop' }, [search, rowsEl]);
    const row = (v, label) => {
      const on = (get() || undefined) === v;
      const r = ui.el('div', { class: 'pop-option' + (on ? ' selected' : ''), role: 'option' }, [ui.el('span', { class: 'pop-option-label', text: label })]);
      if (v) r.append(ui.el('span', { class: 'ht-fontsample', text: sample, style: `font-family: "${faceFor(v).fam}", "Segoe UI", sans-serif` }));
      if (on) { const t = icon('check', 15); t.classList.add('pop-option-tick'); r.append(t); }
      r.addEventListener('click', () => { pickFont(v); closeFonts(); });
      return r;
    };
    const cap = (t) => ui.el('div', { class: 'ht-fontcap', text: t });
    const MAX = 250;
    let all = null;
    const fill = () => {
      const f = q.value.trim().toLowerCase();
      const hit = (s) => !f || s.toLowerCase().includes(f);
      const kids = [];
      if (!f) kids.push(row(undefined, none));
      if (!all) kids.push(cap('Installed'), ui.el('div', { class: 'ht-fontnote', text: 'Reading your fonts…' }));
      else {
        const m = all.filter(hit);
        if (m.length) kids.push(cap('Installed'), ...m.slice(0, MAX).map((n) => row(n, n)));
        if (m.length > MAX) kids.push(ui.el('div', { class: 'ht-fontnote', text: `${m.length - MAX} more. Type to find them.` }));
        if (!m.length) kids.push(ui.el('div', { class: 'ht-fontnote', text: 'No font has that name.' }));
      }
      rowsEl.replaceChildren(...kids);
    };
    fill();
    installedFonts(invoke).then((l) => { all = l; if (fontPop?.pop === pop) fill(); });
    q.addEventListener('input', fill);
    q.addEventListener('keydown', (e) => {
      e.stopPropagation();
      if (e.key === 'Escape') { closeFonts(); trig.focus(); }
      if (e.key === 'Enter') rowsEl.querySelector('.pop-option')?.click();
    });
    document.body.append(pop);
    const r = trig.getBoundingClientRect(), w = Math.max(r.width, 260);
    pop.style.width = w + 'px';
    pop.style.left = Math.max(8, Math.min(r.right - w, innerWidth - w - 8)) + 'px';
    const below = innerHeight - r.bottom - 14;
    if (below >= 240) { pop.style.top = (r.bottom + 6) + 'px'; pop.style.maxHeight = Math.min(360, below) + 'px'; }
    else { pop.classList.add('pop-above'); pop.style.bottom = (innerHeight - r.top + 6) + 'px'; pop.style.maxHeight = Math.min(360, r.top - 14) + 'px'; }
    trig.classList.add('open');
    q.focus();
    const onPress = (e) => { if (!pop.contains(e.target) && !trig.contains(e.target)) closeFonts(); };
    document.addEventListener('pointerdown', onPress, true);
    fontPop = { trig, pop, close: () => { pop.remove(); trig.classList.remove('open'); document.removeEventListener('pointerdown', onPress, true); } };
  }

  /* ---------- the shots: each keeps its pose and camera, rendered from the 3D engine ---------- */
  const captureView = () => {
    const cam = engine.camera();
    return {
      eye: Array.from(cam.eye), target: Array.from(cam.target), fov: cam.fov,
      clip: S.clipIndex, time: S.time, adjust: { ...S.adjust }, parts: (S.parts || []).map((p) => !!p.visible),
      tweaks: engine.tweaks?.() ?? '{}',
    };
  };
  function applyView(v) {
    engine.setClip(v.clip ?? -1, v.time ?? 0);
    engine.setAdjust({ ...S.adjust, ...(v.adjust || {}) });
    (v.parts || []).forEach((shown, i) => { if (S.parts?.[i]) engine.setPartShown(i, shown); });
    engine.setTweaks?.(v.tweaks ?? '{}'); // a shot posed before joint turns were kept has none
    engine.setCamera(...v.eye, ...v.target);
  }
  /** The starting views from the 3D view's pose: a close-up facing the camera, and a waist-up from the right. */
  function defaultView(id) {
    if (id === 'close') { engine.frameShot('Close-up', true); engine.setAngle('Front'); }
    else { engine.frameShot('Waist up', true); engine.setAngle('Right 3/4'); engine.orbit(0, 0.04); }
    engine.setAdjust(S.adjust);
    const aim = engine.faceCamera?.();
    const v = captureView();
    if (aim) Object.assign(v.adjust, { headTurn: aim.headTurn, headUp: aim.headUp, headTilt: id === 'close' ? 12 : -8 });
    return v;
  }
  let rendering = null;
  async function renderShots(ids) {
    if (!engine || !S.loaded) { ctx.toast('Open a skin first: the thumbnail uses its character.'); return; }
    if (rendering) await rendering.catch(() => {});
    rendering = (async () => {
      const keepCam = captureView();
      const keepSettings = engine.getSettings();
      let samples = 128;
      try { samples = Math.min(512, Number(JSON.parse(keepSettings).export.samples) || 128); } catch { /* default */ }
      S.exporting = true;
      try {
        for (const id of ids) renderingIds.add(id);
        markBusy();
        for (let i = 0; i < ids.length; i++) {
          const id = ids[i], s = D.shots[id];
          if (!s.view) s.view = defaultView(id);
          applyView(s.view);
          // rendered at about the size it is drawn, square
          const size = Math.round(Math.min(2400, Math.max(900, s.w)) / 8) * 8;
          const label = (id === 'close' ? 'Rendering the close-up' : 'Rendering the second shot') + (ids.length > 1 ? ` (${i + 1} of ${ids.length})` : '');
          busy(label, 0);
          const p = await engine.renderStill(size, size, samples, (v) => busy(label, v), false);
          const c = canvas(p.width, p.height);
          c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(p.pixels.buffer ?? p.pixels, p.pixels.byteOffset ?? 0, p.width * p.height * 4), p.width, p.height), 0, 0);
          shots[id] = c;
          renderingIds.delete(id);
          markBusy();
          if (closed) return;
          redraw();
          paintPreviews();
        }
      } catch (err) {
        ctx.toast('The character could not be rendered: ' + (err?.message || err), 'error');
      } finally {
        engine.setSettings(keepSettings);
        applyView(keepCam);
        engine.setAdjust(S.adjust);
        S.exporting = false;
        renderingIds.clear();
        markBusy();
        busy(null);
        save();
        paintPreviews();
      }
    })();
    return rendering;
  }
  /** The shot in the live 3D view, right here; "Use this view" renders it again from there. */
  let pose = null;
  async function poseIn3D(id) {
    if (!engine || !S.loaded) { ctx.toast('Open a skin first: the thumbnail uses its character.'); return; }
    if (posing()) return;
    if (rendering) await rendering.catch(() => {});
    if (closed) return;
    endInline(true);
    select(id);
    const s = D.shots[id];
    if (!s.view) {
      // the starting view is worked out from the 3D view, which is then put back as it was
      const keep = captureView();
      s.view = defaultView(id);
      applyView(keep);
      engine.setAdjust(S.adjust);
    }
    const name = id === 'close' ? 'close-up' : 'second shot';
    pose = openPose3D(ctx, {
      size: [1000, 1000], title: 'Pose the ' + name, view: s.view,
      look: null,
      onUse: (v) => { pose = null; s.view = v; changed(); fillProps(); renderShots([id]); },
      onCancel: () => { pose = null; paintOverlay(); },
    });
  }

  /* ---------- keeping, undo ---------- */
  let saveTimer = 0;
  function save() {
    clearTimeout(saveTimer);
    if (root) invoke('settings_set', { key, value: D }).catch(() => {});
  }
  const hist = { list: [], at: -1 };
  function step() {
    const s = JSON.stringify(D);
    if (hist.list[hist.at] === s) return;
    hist.list.length = hist.at + 1;
    hist.list.push(s);
    if (hist.list.length > 100) hist.list.shift();
    hist.at = hist.list.length - 1;
    ctx.syncUndo?.();
  }
  function changed() { redraw(); clearTimeout(saveTimer); saveTimer = setTimeout(save, 400); step(); live.forEach((f) => f()); previewsSoon(); }
  let soon = 0;
  function changedSoon() { clearTimeout(soon); soon = setTimeout(changed, 350); }
  function undo(dir) {
    if (posing()) return;
    const at = hist.at + dir;
    if (at < 0 || at >= hist.list.length) return;
    hist.at = at;
    D = JSON.parse(hist.list[at]);
    redraw(); fillList(); fillProps(); save();
    ctx.syncUndo?.();
  }
  const canUndo = (dir) => (dir < 0 ? hist.at > 0 : hist.at < hist.list.length - 1);
  function startOver() {
    const views = { close: D.shots.close.view, small: D.shots.small.view };
    D = defaults(champion, skin);
    D.shots.close.view = views.close; D.shots.small.view = views.small;
    changed(); fillList(); fillProps();
  }

  /* ---------- export ---------- */
  async function png() {
    const c = canvas();
    compose(c.getContext('2d'));
    const blob = await new Promise((r) => c.toBlob(r, 'image/png'));
    return new Uint8Array(await blob.arrayBuffer());
  }
  const exportName = () => [skin, champion].filter(Boolean).join(' ') || 'Thumbnail';
  const showAction = (file) => ({ label: 'Show', run: () => invoke('show_file', { path: file }) });
  async function exportPng() {
    try {
      const file = await invoke('save_png', await png(), { headers: { 'x-name': encodeURIComponent(exportName() + ' Thumbnail.png') } });
      if (file) ctx.toast('Saved ' + file.split(/[\\/]/).pop(), '', showAction(file));
      return file;
    } catch (err) { ctx.toast('The thumbnail could not be saved: ' + (err?.message || err), 'error'); return null; }
  }
  async function saveToFootages() {
    try {
      const file = await invoke('ae_save_thumbnail', await png(), { headers: { 'x-skin': encodeURIComponent(exportName()), 'x-game': S.game === 'deadlock' ? 'deadlock' : 'league' } });
      if (file) ctx.toast('Saved ' + file, '', showAction(file));
      return file;
    } catch (err) { ctx.toast('The thumbnail could not be saved: ' + (err?.message || err), 'error'); return null; }
  }
  if (bar) {
    bar.replaceChildren();
    ui.buttons(bar, [{ label: 'Save to Footages', primary: true, icon: 'folder', onClick: () => saveToFootages(), title: "Save to Footages\nSaves Thumbnail.png in the skin's Footages folder (Ctrl E)" }]);
    // rendering the shots again lives with them: each shot's panel, and Colours and light for both
    ui.buttons(bar, [
      { label: 'Export PNG…', onClick: () => exportPng(), title: 'Export PNG\nSaves the thumbnail as a 1920 × 1080 PNG where you pick' },
    ]);
  }

  /* ---------- start ---------- */
  const ready = (async () => {
    layout();
    fillList();
    try {
      const saved = root ? await invoke('settings_get', { key }) : null;
      const d0 = defaults(champion, skin);
      if (saved && saved.v === 2) {
        D = { ...d0, ...saved, title: { ...d0.title, ...saved.title }, sub: { ...d0.sub, ...saved.sub }, bg: { ...d0.bg, ...saved.bg }, light: { ...d0.light, ...saved.light }, shots: { close: { ...d0.shots.close, ...saved.shots?.close }, small: { ...d0.shots.small, ...saved.shots?.small } } };
      } else if (saved && saved.v === 1) {
        // kept by the earlier Showcase design: its title font and poses carry over, its layout and words do not
        if (saved.title?.font) D.title.font = saved.title.font;
        for (const id of ['close', 'small']) if (saved.shots?.[id]?.view) D.shots[id].view = saved.shots[id].view;
      }
    } catch { /* first time */ }
    await Promise.all([loadFonts(), readLight(invoke)]);
    await Promise.all([D.title.font, D.sub.font].filter(Boolean).map((n) => faceFor(n).loaded));
    setTimeout(() => installedFonts(invoke), 1500);
    // back from "Pose in 3D": the 3D view becomes that shot
    const pend = ctx.showcasePending;
    ctx.showcasePending = null;
    const todo = [];
    if (pend && pend.root === root && D.shots[pend.id]) { D.shots[pend.id].view = captureView(); todo.push(pend.id); }
    for (const id of ['close', 'small']) if (!shots[id] && !todo.includes(id)) todo.push(id);
    hist.list = []; hist.at = -1; step();
    select(pend?.id || null);
    compose(); paintView();
    if (todo.length) await renderShots(todo);
    fillList();
    ctx.syncUndo?.();
  })().catch((err) => { busy(null); console.error(err); ctx.toast(err?.message || String(err), 'error'); });

  return {
    ready,
    rerender: () => renderShots(['close', 'small']),
    exportPng, saveToFootages,
    undo: (dir = -1) => undo(dir < 0 ? -1 : 1),
    redo: () => undo(1),
    canUndo,
    snapshot(w, h) {
      if (!shots.close && !shots.small) return null;
      const c = canvas(w, h), g = c.getContext('2d');
      g.imageSmoothingQuality = 'high';
      g.drawImage(pic, 0, 0, w, h);
      return c;
    },
    close() {
      if (closed) return;
      pose?.close();
      endInline(true);
      clearTimeout(pvTimer);
      save();
      closed = true;
      ro.disconnect();
      for (const off of listeners) off();
      cancelAnimationFrame(raf);
      closeFonts();
      host.replaceChildren();
      list.remove();
      live.clear();
      props?.replaceChildren();
      bar?.replaceChildren();
    },
  };
}
