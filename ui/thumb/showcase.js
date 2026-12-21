// Showcase thumbnail style: two shots of the character (a big close-up on the left, a smaller shot behind the
// title), a giant striped word in the back, embers, and a script title with a soft warm glow. No template file:
// everything is drawn here on a 1920 x 1080 canvas, so it works for any game.
//
//   openShowcase(host, ctx, { left, right, bar }, { champion, skin, onDrawn }) -> { ready, close(), exportPng(),
//                                  saveToFootages(), undo(dir), canUndo(dir), rerender(), snapshot(w, h) }
//
// Each shot keeps its own pose and camera ("view"). "Pose in 3D" (or a double-click on the shot) swaps the
// picture for the live 3D view right here (pose3d.js); "Use this view" renders the shot again from it. On the
// picture: click to pick, drag to move (it snaps to the centre and to the other layers, Alt to move freely), the
// corner handles or the scroll wheel resize, arrows nudge (Shift: 10 px), H or Delete hides, Esc lets go, a
// double-click on a text edits its words. What you change is kept per skin (settings key `showcase.<root lower>`);
// the renders are kept for the session.

import { icon } from '../app/icons.js';
import * as ui from '../app/ui.js';
import { openPose3D, posing } from './pose3d.js';

const W = 1920, H = 1080, BAND_TOP = 44, BAND_BOTTOM = 40;
const FONTS_URL = new URL('./fonts/', import.meta.url).href;
const renders = new Map(); // root -> { close, small } as canvases, for the session
let fontsReady = null;

function loadFonts() {
  if (fontsReady) return fontsReady;
  const faces = [
    new FontFace('Showcase Script', `url("${FONTS_URL}Parisienne-Regular.ttf")`),
    new FontFace('Showcase Block', `url("${FONTS_URL}Bungee-Regular.ttf")`),
    // ITC Avant Garde when it is installed, else Questrial, which is close to it
    new FontFace('Showcase Sans', `local("ITC Avant Garde Gothic Std Medium"), local("ITCAvantGardeStd-Md"), local("ITC Avant Garde Std Md"), url("${FONTS_URL}Questrial-Regular.ttf")`),
  ];
  fontsReady = Promise.all(faces.map((f) => f.load().then((ff) => document.fonts.add(ff)).catch(() => {})));
  return fontsReady;
}

const clone = (o) => JSON.parse(JSON.stringify(o));
// the style's own fonts, used when no other is picked
const DEFAULT_FONT = { title: '"Showcase Script"', sub: '"Showcase Sans"', word: '"Showcase Block"' };
const FONT_NAME = { title: 'Parisienne', sub: 'Avant Garde', word: 'Bungee' };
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
const hexRgb = (h) => { const n = parseInt(String(h).replace('#', ''), 16) || 0; return [(n >> 16) & 255, (n >> 8) & 255, n & 255]; };
const rgba = (h, a) => { const [r, g, b] = hexRgb(h); return `rgba(${r},${g},${b},${a})`; };
const mix = (h, k) => { const [r, g, b] = hexRgb(h); return '#' + [r, g, b].map((v) => Math.round(Math.min(255, v * k)).toString(16).padStart(2, '0')).join(''); };

function defaults(champion, skin) {
  const word = (champion || skin || 'Huss').split(/\s+/)[0].toUpperCase();
  return {
    v: 1,
    title: { show: true, text: skin || champion || 'Skin', font: undefined, x: 1835, y: 505, scale: 1, glow: 1, color: '#ffffff' },
    sub: { show: true, text: champion ? champion.toLowerCase() : '', font: undefined, x: 1835, y: 831, scale: 1, glow: 1, from: '#ffffff', to: '#eec7c3' },
    word: { text: word, x: -230, y: -40, size: 1040, angle: -7, show: true },
    look: { stripes: '#631e10', fire: '#ff5a2a', embers: true, studio: true, key: 1.6, keyAz: 45, keyEl: 50 },
    shots: {
      small: { show: true, x: 540, y: -262, w: 1690, rim: 0.85, warm: 1, bloom: 0.2, view: null },
      close: { show: true, x: -462, y: -306, w: 1920, rim: 0.85, warm: 1, bloom: 0.2, view: null },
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
  const boxes = {};
  const fontOf = (which, name) => (name ? `"${faceFor(name, () => redraw()).fam}", ${DEFAULT_FONT[which]}` : DEFAULT_FONT[which]); // what each layer covers on the picture, for picking and the outline

  function stripes(g, w, h, light, dark) {
    g.save();
    g.fillStyle = dark;
    g.fillRect(0, 0, w, h);
    g.translate(w / 2, h / 2);
    g.rotate(Math.PI / 4);
    g.fillStyle = light;
    const R = Math.hypot(w, h);
    for (let x = -R; x < R; x += 13) g.fillRect(x, -R, 6.5, 2 * R);
    g.restore();
  }

  function drawWord(g) {
    const wd = D.word;
    if (!wd.show || !wd.text) { boxes.word = null; return; }
    const L = canvas(), l = L.getContext('2d');
    l.font = `${wd.size}px ${fontOf('word', wd.font)}`;
    l.letterSpacing = Math.round(wd.size * 0.029) + 'px';
    l.textBaseline = 'top';
    l.save();
    l.translate(wd.x, wd.y);
    l.rotate(wd.angle * Math.PI / 180);
    l.fillText(wd.text, 0, 0);
    const m = l.measureText(wd.text);
    l.restore();
    const st = canvas();
    stripes(st.getContext('2d'), W, H, D.look.stripes, mix(D.look.stripes, 0.56));
    l.globalCompositeOperation = 'source-in';
    l.drawImage(st, 0, 0);
    g.save();
    g.filter = 'blur(1.3px)';
    g.drawImage(L, 0, 0);
    g.restore();
    // the letters' own extent (u0, v0 from the word's turned origin), not the font's line
    const u0 = -m.actualBoundingBoxLeft, v0 = -m.actualBoundingBoxAscent;
    boxes.word = { x: wd.x, y: wd.y, u0, v0, w: m.actualBoundingBoxRight - u0, h: m.actualBoundingBoxDescent - v0, angle: wd.angle };
  }

  function drawBackground(g) {
    g.fillStyle = '#fff';
    g.fillRect(0, 0, W, H);
    g.save();
    g.beginPath(); g.rect(0, BAND_TOP, W, H - BAND_TOP - BAND_BOTTOM); g.clip();
    g.fillStyle = '#090302';
    g.fillRect(0, 0, W, H);
    drawWord(g);
    // fire glow on the right and embers
    const fire = D.look.fire;
    const glow = canvas(), gl = glow.getContext('2d');
    const blob = (cx, cy, rx, ry, a) => {
      gl.save(); gl.translate(cx, cy); gl.scale(1, ry / rx);
      const gr = gl.createRadialGradient(0, 0, 0, 0, 0, rx);
      gr.addColorStop(0, rgba(fire, a)); gr.addColorStop(0.7, rgba(fire, 0)); gl.fillStyle = gr;
      gl.fillRect(-rx, -rx, 2 * rx, 2 * rx); gl.restore();
    };
    const cy = BAND_TOP, ch = H - BAND_TOP - BAND_BOTTOM;
    blob(W * 0.88, cy + ch * 0.06, W * 0.18, ch * 0.16, 0.55);
    blob(W * 0.99, cy + ch * 0.6, W * 0.12, ch * 0.3, 0.45);
    blob(W * 0.8, cy + ch * 0.88, W * 0.22, ch * 0.28, 0.35);
    g.save(); g.globalCompositeOperation = 'screen'; g.filter = 'blur(6px)'; g.drawImage(glow, 0, 0); g.restore();
    if (D.look.embers) {
      g.save(); g.globalCompositeOperation = 'screen'; g.filter = 'blur(2px)';
      for (const [x, y, d] of [[1610, 64, 46], [1700, 114, 28], [1846, 474, 38], [1780, 864, 30]]) {
        const r = d / 2, gr = g.createRadialGradient(x + r, y + r, 0, x + r, y + r, r);
        gr.addColorStop(0, rgba(mix(fire, 1.4), 0.9)); gr.addColorStop(0.45, rgba(fire, 0.3)); gr.addColorStop(1, rgba(fire, 0));
        g.fillStyle = gr; g.fillRect(x, y, d, d);
      }
      g.restore();
    }
    // the top left corner sinks to black, and the left edge darkens
    const sh = g.createRadialGradient(0, cy, 0, 0, cy, W * 0.7 * 0.6);
    sh.addColorStop(0, 'rgba(9,3,2,.95)'); sh.addColorStop(1, 'rgba(9,3,2,0)');
    g.save(); g.translate(0, cy); g.scale(1, (ch * 0.8) / (W * 0.7)); g.translate(0, -cy); g.fillStyle = sh; g.fillRect(0, cy, W, ch / ((ch * 0.8) / (W * 0.7))); g.restore();
    const vg = canvas(), v = vg.getContext('2d');
    v.save(); v.translate(W * 0.55, cy + ch * 0.45); v.scale(1, ch / (W * 1.2));
    const vr = v.createRadialGradient(0, 0, 0, 0, 0, W * 1.2);
    vr.addColorStop(0.45, 'rgba(9,3,2,0)'); vr.addColorStop(1, 'rgba(9,3,2,.7)');
    v.fillStyle = vr; v.fillRect(-W * 2, -W * 2, W * 4, W * 4); v.restore();
    v.globalCompositeOperation = 'destination-in';
    const lm = v.createLinearGradient(0, 0, W, 0); lm.addColorStop(0.4, '#000'); lm.addColorStop(0.7, 'rgba(0,0,0,0)');
    v.fillStyle = lm; v.fillRect(0, 0, W, H);
    g.drawImage(vg, 0, 0);
    g.restore();
  }

  /** One shot, with its light passes kept inside its own outline. */
  function drawShot(g, img, s, { fade = null } = {}) {
    const { x, y, w } = s;
    const L = canvas(), l = L.getContext('2d');
    const sil = (fill, dx = 0, dy = 0) => {
      const c = canvas(), k = c.getContext('2d');
      k.drawImage(img, x, y, w, w);
      if (dx || dy) { k.globalCompositeOperation = 'destination-out'; k.drawImage(img, x - dx, y + dy, w, w); }
      k.globalCompositeOperation = 'source-in'; k.fillStyle = fill(k); k.fillRect(0, 0, W, H);
      return c;
    };
    l.filter = 'drop-shadow(0 6px 18px rgba(0,0,0,.4)) saturate(.9) contrast(1.08) hue-rotate(-6deg)';
    l.drawImage(img, x, y, w, w);
    l.filter = 'none';
    if (s.warm > 0) {
      const warm = sil((k) => {
        const gr = k.createLinearGradient(x, y + w * 0.4, x + w, y + w * 0.6);
        gr.addColorStop(0, 'rgba(90,50,70,.35)'); gr.addColorStop(0.5, 'rgba(255,200,190,0)'); gr.addColorStop(1, rgba(D.look.fire, 0.35)); return gr;
      });
      l.save(); l.globalAlpha = s.warm; l.globalCompositeOperation = 'soft-light'; l.drawImage(warm, 0, 0);
      l.globalAlpha = 0.16 * s.warm; l.drawImage(sil(() => 'rgb(255,214,208)'), 0, 0); l.restore();
    }
    if (s.rim > 0) {
      const rim = sil((k) => { const gr = k.createLinearGradient(0, y, 0, y + w); gr.addColorStop(0, mix(D.look.fire, 1.6)); gr.addColorStop(0.6, D.look.fire); return gr; }, Math.max(4, w * 0.0047), 4);
      l.save(); l.globalAlpha = s.rim; l.globalCompositeOperation = 'screen'; l.filter = 'blur(2.5px)'; l.drawImage(rim, 0, 0); l.restore();
    }
    if (s.bloom > 0) {
      l.save(); l.globalAlpha = s.bloom; l.globalCompositeOperation = 'screen'; l.filter = 'blur(18px) brightness(1.5) saturate(.8)'; l.drawImage(img, x, y, w, w); l.restore();
    }
    if (fade) {
      l.globalCompositeOperation = 'destination-in';
      const gr = l.createLinearGradient(0, y, 0, y + w);
      gr.addColorStop(fade[0], '#000'); gr.addColorStop(fade[1], 'rgba(0,0,0,0)');
      l.fillStyle = gr; l.fillRect(0, 0, W, H);
    }
    g.drawImage(L, 0, 0);
  }

  function lineBox(g, font, size, lineHeight) {
    g.font = font;
    const m = g.measureText('Hg');
    const asc = m.fontBoundingBoxAscent, desc = m.fontBoundingBoxDescent;
    return (lineHeight * size - (asc + desc)) / 2 + asc; // baseline from the line's top, as CSS lays it out
  }
  const glowFilter = (k, gk, a) => a.map(([r, c, o]) => `drop-shadow(0 0 ${r * k}px rgba(${c},${o * gk}))`).join(' ');
  /** The title: right aligned to x, its line's top at y. */
  function drawTitle(g) {
    const t = D.title, k = t.scale;
    if (!t.show || !t.text) { boxes.title = null; return; }
    const T = canvas(), c = T.getContext('2d');
    const size = 330 * k, right = t.x - 14 * k;
    const font = `${size}px ${fontOf('title', t.font)}`;
    const base = t.y + lineBox(c, font, size, 1);
    c.font = font; c.textAlign = 'right'; c.lineJoin = 'round';
    c.lineWidth = 9 * k; c.strokeStyle = t.color; c.fillStyle = t.color;
    c.strokeText(t.text, right, base); c.fillText(t.text, right, base);
    const m = c.measureText(t.text);
    g.save();
    g.filter = glowFilter(k, t.glow, [[3, '255,236,230', 0.9], [10, '255,160,140', 0.4], [36, '255,110,90', 0.22]]);
    g.drawImage(T, 0, 0);
    g.restore();
    const x0 = right - m.actualBoundingBoxLeft - 6 * k, x1 = right + m.actualBoundingBoxRight + 6 * k;
    boxes.title = { x: x0, y: base - m.actualBoundingBoxAscent - 6 * k, w: x1 - x0, h: m.actualBoundingBoxAscent + m.actualBoundingBoxDescent + 12 * k };
  }
  /** The line under it: right aligned to x, white on the left fading to a colour on the right. */
  function drawSub(g) {
    const t = D.sub, k = t.scale;
    if (!t.show || !t.text) { boxes.sub = null; return; }
    const T = canvas(), c = T.getContext('2d');
    const size = 76 * k;
    const font = `${size}px ${fontOf('sub', t.font)}`;
    const base = t.y + lineBox(c, font, size, 1.1);
    c.font = font; c.letterSpacing = (-2 * k) + 'px'; c.textAlign = 'right';
    const m = c.measureText(t.text), tw = m.width;
    const gr = c.createLinearGradient(t.x - tw, 0, t.x, 0);
    gr.addColorStop(0, t.from); gr.addColorStop(0.25, t.from); gr.addColorStop(0.6, mix(t.to, 1.07)); gr.addColorStop(1, t.to);
    c.fillStyle = gr; c.fillText(t.text, t.x, base);
    g.save();
    g.filter = glowFilter(k, t.glow, [[3, '255,220,215', 0.7], [14, '255,140,120', 0.4]]);
    g.drawImage(T, 0, 0);
    g.restore();
    boxes.sub = { x: t.x - tw - 4 * k, y: base - m.actualBoundingBoxAscent - 6 * k, w: tw + 8 * k, h: m.actualBoundingBoxAscent + m.actualBoundingBoxDescent + 12 * k };
  }

  /** Where a shot's character is (not its whole square): from the render's alpha, once per render. */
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
  function shotBox(id, s, yMin, yMax) {
    const img = shots[id], b = contentBox(img), k = s.w / img.width;
    const y0 = Math.max(s.y + b.y0 * k, yMin), y1 = Math.min(s.y + b.y1 * k, yMax);
    return { x: s.x + b.x0 * k, y: y0, w: (b.x1 - b.x0) * k, h: Math.max(0, y1 - y0) };
  }

  function compose(g = pctx) {
    drawBackground(g);
    const sm = D.shots.small, cl = D.shots.close;
    if (sm.show && shots.small) {
      // fades out just above the bottom band
      const end = Math.min(1, Math.max(0.05, (H - BAND_BOTTOM - 20 - sm.y) / sm.w));
      drawShot(g, shots.small, sm, { fade: [Math.max(0, end - 0.08), end] });
      boxes.small = shotBox('small', sm, -Infinity, sm.y + sm.w * end);
    } else boxes.small = null;
    // warm haze behind the title
    g.save(); g.translate(1450, 900); g.scale(1, 260 / 550);
    const hz = g.createRadialGradient(0, 0, 0, 0, 0, 550);
    hz.addColorStop(0, 'rgba(255,150,120,.35)'); hz.addColorStop(0.55, 'rgba(220,90,60,.18)'); hz.addColorStop(1, 'rgba(220,90,60,0)');
    g.fillStyle = hz; g.filter = 'blur(10px)'; g.fillRect(-550, -550, 1100, 1100); g.restore();
    if (cl.show && shots.close) {
      // cut by the top band, over the bottom one
      g.save(); g.beginPath(); g.rect(0, BAND_TOP, W, H - BAND_TOP); g.clip();
      drawShot(g, shots.close, cl);
      g.restore();
      boxes.close = shotBox('close', cl, BAND_TOP, Infinity);
    } else boxes.close = null;
    drawTitle(g);
    drawSub(g);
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
    { id: 'word', label: 'Big word', icon: 'shape' },
    { id: 'look', label: 'Colours and light', icon: 'sliders' },
  ];
  const TEXT = new Set(['title', 'sub', 'word']);
  const alphaAt = (id, px, py) => {
    const img = shots[id], s = D.shots[id];
    if (!img) return false;
    const u = Math.floor(((px - s.x) / s.w) * img.width), v = Math.floor(((py - s.y) / s.w) * img.height);
    if (u < 0 || v < 0 || u >= img.width || v >= img.height) return false;
    img._a ||= img.getContext('2d').getImageData(0, 0, img.width, img.height).data;
    return img._a[(v * img.width + u) * 4 + 3] > 40;
  };
  const inBox = (b, x, y) => b && x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h;
  function pick(x, y) {
    if (inBox(boxes.sub, x, y)) return 'sub';
    if (inBox(boxes.title, x, y)) return 'title';
    if (boxes.close && y >= BAND_TOP && alphaAt('close', x, y)) return 'close';
    if (boxes.small && inBox(boxes.small, x, y) && alphaAt('small', x, y)) return 'small';
    if (boxes.word && y >= BAND_TOP && y <= H - BAND_BOTTOM) return 'word';
    return null;
  }
  const docPoint = (e) => { const r = overlay.getBoundingClientRect(); return [((e.clientX - r.left) / r.width) * W, ((e.clientY - r.top) / r.height) * H]; };
  const screenK = () => (overlay.getBoundingClientRect().width || W) / W; // screen px per picture px
  const posOf = (id) => (id === 'title' || id === 'sub' || id === 'word' ? D[id] : D.shots[id]);

  /** Makes a layer f times as big, with the picture point (ax, ay) staying where it is. */
  function scaleLayer(id, f, ax, ay) {
    if (id === 'title' || id === 'sub') {
      const t = D[id], s = Math.min(4, Math.max(0.2, t.scale * f)); f = s / t.scale;
      t.x = Math.round(ax + (t.x - ax) * f); t.y = Math.round(ay + (t.y - ay) * f); t.scale = Math.round(s * 1000) / 1000;
    } else if (id === 'word') {
      const w = D.word, s = Math.min(2400, Math.max(120, w.size * f)); f = s / w.size;
      w.x = Math.round(ax + (w.x - ax) * f); w.y = Math.round(ay + (w.y - ay) * f); w.size = Math.round(s);
    } else {
      const s = D.shots[id], nw = Math.min(5000, Math.max(200, s.w * f)); f = nw / s.w;
      s.x = Math.round(ax + (s.x - ax) * f); s.y = Math.round(ay + (s.y - ay) * f); s.w = Math.round(nw);
    }
  }
  /** The outline of a layer as drawn: the box clamped to the picture, or the big word's turned box. */
  function outline(id) {
    const b = boxes[id];
    if (!b || b.w <= 0 || b.h <= 0) return null;
    if (id === 'word') {
      const a = (b.angle * Math.PI) / 180, c = Math.cos(a), s = Math.sin(a);
      const at = (u, v) => [b.x + (b.u0 + u) * c - (b.v0 + v) * s, b.y + (b.u0 + u) * s + (b.v0 + v) * c];
      return [at(0, 0), at(b.w, 0), at(b.w, b.h), at(0, b.h)];
    }
    const x0 = Math.max(b.x, 0), y0 = Math.max(b.y, 0), x1 = Math.min(b.x + b.w, W), y1 = Math.min(b.y + b.h, H);
    if (x1 <= x0 || y1 <= y0) return null;
    return [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
  }
  /** A polygon cut to a rectangle (Sutherland-Hodgman): what of the big word's turned box is on the picture. */
  function clipTo(q, x0, y0, x1, y1) {
    const edges = [[(p) => p[0] >= x0, (a, b) => [x0, a[1] + (b[1] - a[1]) * (x0 - a[0]) / (b[0] - a[0])]],
      [(p) => p[0] <= x1, (a, b) => [x1, a[1] + (b[1] - a[1]) * (x1 - a[0]) / (b[0] - a[0])]],
      [(p) => p[1] >= y0, (a, b) => [a[0] + (b[0] - a[0]) * (y0 - a[1]) / (b[1] - a[1]), y0]],
      [(p) => p[1] <= y1, (a, b) => [a[0] + (b[0] - a[0]) * (y1 - a[1]) / (b[1] - a[1]), y1]]];
    for (const [inside, cut] of edges) {
      const out = [];
      q.forEach((p, i) => {
        const prev = q[(i + q.length - 1) % q.length];
        if (inside(p)) { if (!inside(prev)) out.push(cut(prev, p)); out.push(p); } else if (inside(prev)) out.push(cut(prev, p));
      });
      q = out;
      if (!q.length) break;
    }
    return q.length > 2 ? q : null;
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
    if (id === 'word') return [dx, dy];
    const tol = 7 / screenK();
    const xs = [[0, 0], [W / 2, 1], [W, 0]], ys = [[BAND_TOP, 0], [H / 2, 1], [H - BAND_BOTTOM, 0]];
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
      p.x = Math.round(drag.ox + dx); p.y = Math.round(drag.oy + dy);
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
    // the big word is far bigger than the picture: its turned box is drawn cut to the part between the bands
    // (half a line in, so the edges along the picture's sides show whole)
    const shown = (id, q, lw) => (id === 'word' && q ? clipTo(q, lw / 2, BAND_TOP + lw / 2, W - lw / 2, H - BAND_BOTTOM - lw / 2) : q);
    // what the pointer is over
    if (hover && hover !== selected && (hover !== 'word' || hoverFromList) && !drag) {
      const q = shown(hover, outline(hover), dpr * px);
      if (q) { path(q); octx.lineWidth = dpr * px; octx.strokeStyle = 'rgba(255,255,255,.55)'; octx.stroke(); }
    }
    // the picked layer: its outline and four handles
    const q = selected && selected !== 'look' && posOf(selected)?.show ? outline(selected) : null;
    const qs = shown(selected, q, 1.5 * dpr * px);
    if (qs) {
      path(qs);
      octx.lineWidth = 1.5 * dpr * px; octx.strokeStyle = '#0485f7'; octx.stroke();
      if (!drag || drag.kind === 'scale') {
        const s = 8 * dpr * px;
        for (let [cx, cy] of q) {
          // kept whole inside the picture; the big word's corners only where they are on it
          if (selected === 'word') { if (cx < 0 || cx > W || cy < BAND_TOP || cy > H - BAND_BOTTOM) continue; } else { cx = Math.min(W - s / 2, Math.max(s / 2, cx)); cy = Math.min(H - s / 2, Math.max(s / 2, cy)); }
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
  const SECTIONS = [[null, ['look']], ['Text', ['title', 'sub']], ['Character', ['close', 'small']], ['Background', ['word']]];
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
    if (t) pvText(pvCanvas(t), D.title.text, fontOf('title', D.title.font), () => D.title.color, { max: 36 });
    const u = rows.get('sub');
    if (u) pvText(pvCanvas(u), D.sub.text, fontOf('sub', D.sub.font), (g, w) => { const gr = g.createLinearGradient((PV[0] - w) / 2, 0, (PV[0] + w) / 2, 0); gr.addColorStop(0, D.sub.from); gr.addColorStop(1, D.sub.to); return gr; }, { max: 22 });
    const wd = rows.get('word');
    if (wd) pvText(pvCanvas(wd), D.word.text, fontOf('word', D.word.font), () => mix(D.look.stripes, 1.9), { max: 30, pad: 6 });
    const lk = rows.get('look');
    if (lk) {
      const g = pvCanvas(lk);
      g.fillStyle = '#090302'; g.fillRect(0, 0, PV[0], PV[1]);
      g.save(); g.globalAlpha = 0.9; stripes(g, PV[0] * 0.55, PV[1], mix(D.look.stripes, 1.2), mix(D.look.stripes, 0.56)); g.restore();
      const gr = g.createRadialGradient(PV[0] * 0.85, PV[1] * 0.35, 0, PV[0] * 0.85, PV[1] * 0.35, PV[0] * 0.5);
      gr.addColorStop(0, rgba(D.look.fire, 0.95)); gr.addColorStop(1, rgba(D.look.fire, 0));
      g.globalCompositeOperation = 'screen'; g.fillStyle = gr; g.fillRect(0, 0, PV[0], PV[1]);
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
  // colour pairs for the Colours and light panel: [name, fire, stripes]
  const THEMES = [['Ember', '#ff5a2a', '#631e10'], ['Gold', '#ffb43a', '#5e3a0c'], ['Rose', '#ff4f8b', '#5c1030'], ['Violet', '#a86bff', '#33145e'], ['Ice', '#4fb6ff', '#0f325a'], ['Toxic', '#8cff4f', '#1d4a12']];
  let themeTimer = 0;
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
        ui.slider(s, 'Glow', D.title, 'glow', { min: 0, max: 2, step: 0.01, ...ui.pct, ...upd });
        ui.color(s, 'Colour', D.title, 'color', upd);
        ui.note(props, 'Drag the title to move it, a corner to resize it. Double-click it to change the words.');
      } else if (id === 'sub') {
        const g = ui.group(props, 'Text');
        words(g, 'Words', D.sub, 'text');
        fontPick(g, D.sub, 'font', 'sub');
        const s = ui.group(props, 'Style');
        ui.slider(s, 'Size', D.sub, 'scale', { min: 0.2, max: 4, step: 0.01, ...ui.pct, ...upd });
        ui.slider(s, 'Glow', D.sub, 'glow', { min: 0, max: 2, step: 0.01, ...ui.pct, ...upd });
        ui.color(s, 'Left colour', D.sub, 'from', upd);
        ui.color(s, 'Right colour', D.sub, 'to', { ...upd, title: 'The words fade from the left colour into this one' });
        ui.note(props, 'Drag the subtitle to move it, a corner to resize it. Double-click it to change the words.');
      } else if (id === 'close' || id === 'small') {
        const s = D.shots[id];
        const g = ui.group(props, 'Pose');
        ui.buttons(g, [
          { label: 'Pose in 3D', icon: 'pose', onClick: () => poseIn3D(id), title: 'Pose in 3D\nShows this shot in the 3D view, right here. Pick a pose, turn and zoom the camera, then use the view (or double-click the shot)' },
          { label: 'Render again', icon: 'refresh', onClick: () => renderShots([id]), title: 'Render again\nRenders this shot again with its pose, the current look and quality' },
        ]);
        ui.note(g, s.view ? 'This shot keeps its own pose and camera.' : 'Starts from the pose in the 3D view.');
        const l = ui.group(props, 'Light');
        ui.slider(l, 'Rim light', s, 'rim', { min: 0, max: 1.5, step: 0.01, ...ui.pct, ...upd, title: 'The fire-coloured edge on the side facing the glow' });
        ui.slider(l, 'Warmth', s, 'warm', { min: 0, max: 2, step: 0.01, ...ui.pct, ...upd, title: 'Warm light from the right, cooler on the left' });
        ui.slider(l, 'Glow', s, 'bloom', { min: 0, max: 1, step: 0.01, ...ui.pct, ...upd, title: 'A soft dreamy glow over the character' });
        const p = ui.group(props, 'Place');
        ui.slider(p, 'Size', s, 'w', { min: 200, max: 5000, step: 1, unit: ' px', ...upd });
        ui.note(props, 'Drag the character to move it. Drag a corner or scroll to resize.');
      } else if (id === 'word') {
        const g = ui.group(props, 'Word');
        words(g, 'Word', D.word, 'text');
        fontPick(g, D.word, 'font', 'word');
        ui.toggle(g, 'Show', D.word, 'show', upd);
        const s = ui.group(props, 'Style');
        ui.slider(s, 'Size', D.word, 'size', { min: 120, max: 2400, step: 1, unit: ' px', ...upd });
        ui.slider(s, 'Angle', D.word, 'angle', { min: -30, max: 30, step: 0.5, unit: '°', ...upd });
        ui.color(s, 'Stripes', D.look, 'stripes', upd);
      } else {
        const g = ui.group(props, 'Colours');
        // a pair of colours in one click: the glow and the stripes that go with it
        const dots = ui.el('span', { class: 'ht-dots' }, THEMES.map(([name, fire, stripes]) => {
          const b = ui.el('button', { type: 'button', class: 'ht-dot', style: `--c:linear-gradient(135deg, ${fire} 50%, ${stripes} 50%)`, title: name, 'aria-label': name });
          b.addEventListener('click', () => {
            if (D.look.fire === fire && D.look.stripes === stripes) return;
            D.look.fire = fire; D.look.stripes = stripes;
            changed();
            // the warm studio light puts the glow's colour in the character's rims: render them with the new one
            if (D.look.studio) { clearTimeout(themeTimer); themeTimer = setTimeout(() => renderShots(['close', 'small']), 600); }
          });
          live.add(() => b.classList.toggle('on', D.look.fire === fire && D.look.stripes === stripes));
          return b;
        }));
        g.append(ui.el('div', { class: 'ctl box ht-swrow' }, [ui.el('span', { class: 'lbl', text: 'Themes' }), dots]));
        ui.color(g, 'Fire', D.look, 'fire', { onChange: () => { redraw(); changedSoon(); if (D.look.studio) { clearTimeout(themeTimer); themeTimer = setTimeout(() => renderShots(['close', 'small']), 900); } }, title: 'The glow, the embers and the rim light on the characters' });
        ui.color(g, 'Stripes', D.look, 'stripes', { ...upd, title: 'The big word in the back' });
        ui.toggle(g, 'Embers', D.look, 'embers', upd);
        const l = ui.group(props, 'Character light');
        ui.toggle(l, 'Warm studio light', D.look, 'studio', { onChange: () => { changed(); fillProps(); renderShots(['close', 'small']); }, title: 'Renders the shots with a warm key light from the right and fire-coloured rims, made for this style. Off: the light you set in Picture mode' });
        if (D.look.studio) {
          // where the light comes from: both shots are rendered again once the slider rests
          const relight = { onChange: () => { changedSoon(); clearTimeout(themeTimer); themeTimer = setTimeout(() => renderShots(['close', 'small']), 700); } };
          ui.slider(l, 'Side', D.look, 'keyAz', { min: -180, max: 180, step: 1, unit: '°', ...relight, title: 'Where the light comes from, around the character' });
          ui.slider(l, 'Height', D.look, 'keyEl', { min: -30, max: 89, step: 1, unit: '°', ...relight });
          ui.slider(l, 'Strength', D.look, 'key', { min: 0, max: 4, step: 0.01, ...ui.pct, ...relight });
        }
        ui.buttons(l, [{ label: 'Render both again', icon: 'refresh', onClick: () => renderShots(['close', 'small']), title: 'Render both again\nRenders the close-up and the second shot again with their poses, this light and the current quality' }]);
      }
    });
  }

  /* ---------- fonts: the style's own, or any installed one, searchable ---------- */
  function fontPick(g, obj, k, which) {
    const none = FONT_NAME[which] + ' (style)';
    const value = ui.el('span', { class: 'select-value' });
    const chev = icon('chevron-down', 16); chev.classList.add('select-chevron');
    const trig = ui.el('button', { type: 'button', class: 'select-trigger', 'aria-haspopup': 'listbox' }, [value, chev]);
    const show = () => { value.textContent = obj[k] || none; value.style.fontFamily = obj[k] ? `"${faceFor(obj[k]).fam}"` : ''; };
    show(); live.add(show);
    const sample = () => (which === 'word' ? D.word.text : D[which].text) || 'Aa';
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
  function studioLook(base) {
    const s = JSON.parse(base);
    Object.assign(s.grade, { contrast: 0.95, saturation: 1.1, temperature: 0.2 });
    Object.assign(s.light, { relight: 1, key: D.look.key ?? 1.6, keyColor: '#ffd9b8', keyAz: D.look.keyAz ?? 45, keyEl: D.look.keyEl ?? 50, fill: 0.15, ambient: 0.3, ambientColor: '#cdb6c6', shadowSoft: 0.35 });
    Object.assign(s.highlights, { amount: 2.2, width: 0.75, colorA: D.look.fire, strengthA: 1, colorB: mix(D.look.fire, 1.2), strengthB: 0.9 });
    Object.assign(s.fx, { bloom: 0, grain: 0 });
    return JSON.stringify(s);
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
        if (D.look.studio) engine.setSettings(studioLook(keepSettings));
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
      look: D.look.studio ? studioLook(engine.getSettings()) : null,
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
    const lit = (d) => JSON.stringify([d.look.studio, d.look.studio && [d.look.fire, d.look.key, d.look.keyAz, d.look.keyEl]]);
    const was = lit(D);
    D = JSON.parse(hist.list[at]);
    redraw(); fillList(); fillProps(); save();
    // the light the shots were rendered with came back too: render them with it
    if (lit(D) !== was) { clearTimeout(themeTimer); themeTimer = setTimeout(() => renderShots(['close', 'small']), 300); }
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
      if (saved && saved.v === 1) {
        const d0 = defaults(champion, skin);
        // kept before the title and the line under it were apart
        if (!saved.sub && saved.title) {
          const t = saved.title, k = t.scale ?? 1;
          saved.sub = { ...d0.sub, text: t.sub ?? d0.sub.text, font: t.subFont, x: t.x, y: t.y + 326 * k, scale: k, glow: t.glow ?? 1, to: t.subTo || d0.sub.to };
          saved.title = { ...d0.title, text: t.text, font: t.font, x: t.x, y: t.y, scale: k, glow: t.glow ?? 1 };
        }
        D = { ...d0, ...saved, title: { ...d0.title, ...saved.title }, sub: { ...d0.sub, ...saved.sub }, word: { ...d0.word, ...saved.word }, look: { ...d0.look, ...saved.look }, shots: { close: { ...d0.shots.close, ...saved.shots?.close }, small: { ...d0.shots.small, ...saved.shots?.small } } };
      }
    } catch { /* first time */ }
    await loadFonts();
    await Promise.all([D.title.font, D.sub.font, D.word.font].filter(Boolean).map((n) => faceFor(n).loaded));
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
  })().catch((err) => { busy(null); ctx.toast(err?.message || String(err), 'error'); });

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
      clearTimeout(pvTimer); clearTimeout(themeTimer);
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
