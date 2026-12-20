// Showcase thumbnail style: two shots of the character (a big close-up on the left, a smaller shot behind the
// title), a giant striped word in the back, embers, and a script title with a soft warm glow. No template file:
// everything is drawn here on a 1920 x 1080 canvas, so it works for any game.
//
//   openShowcase(host, ctx, { left, right, bar }) -> { ready, close(), exportPng(), saveToFootages(), undo(dir),
//                                                      canUndo(dir), rerender() }
//
// Each shot keeps its own pose and camera ("view"). "Pose in 3D" sends you to Picture mode; coming back with the
// Thumbnail button puts what the 3D view shows into that shot. What you change is kept per skin
// (settings key `showcase.<root lower>`); the renders are kept for the session.

import { icon } from '../app/icons.js';
import * as ui from '../app/ui.js';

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
    look: { stripes: '#631e10', fire: '#ff5a2a', embers: true, studio: true },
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
    const tw = l.measureText(wd.text).width;
    l.restore();
    const st = canvas();
    stripes(st.getContext('2d'), W, H, D.look.stripes, mix(D.look.stripes, 0.56));
    l.globalCompositeOperation = 'source-in';
    l.drawImage(st, 0, 0);
    g.save();
    g.filter = 'blur(1.3px)';
    g.drawImage(L, 0, 0);
    g.restore();
    boxes.word = { x: wd.x, y: wd.y, w: tw, h: wd.size * 0.86, angle: wd.angle };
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

  function compose(g = pctx) {
    drawBackground(g);
    const sm = D.shots.small, cl = D.shots.close;
    if (sm.show && shots.small) {
      // fades out just above the bottom band
      const end = Math.min(1, Math.max(0.05, (H - BAND_BOTTOM - 20 - sm.y) / sm.w));
      drawShot(g, shots.small, sm, { fade: [Math.max(0, end - 0.08), end] });
      boxes.small = { x: sm.x, y: sm.y, w: sm.w, h: sm.w * end };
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
      boxes.close = { x: cl.x, y: Math.max(cl.y, BAND_TOP), w: cl.w, h: cl.y + cl.w - Math.max(cl.y, BAND_TOP) };
    } else boxes.close = null;
    drawTitle(g);
    drawSub(g);
  }

  let raf = 0;
  function redraw() {
    if (raf || closed) return;
    raf = requestAnimationFrame(() => { raf = 0; if (closed) return; compose(); paintView(); });
  }

  /* ---------- picking, dragging and scrolling on the picture ---------- */
  const LAYERS = [
    { id: 'title', label: 'Title', icon: 'type' },
    { id: 'sub', label: 'Subtitle', icon: 'type' },
    { id: 'close', label: 'Close-up', icon: 'user' },
    { id: 'small', label: 'Second shot', icon: 'user' },
    { id: 'word', label: 'Big word', icon: 'shape' },
    { id: 'look', label: 'Colours and light', icon: 'sliders' },
  ];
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
    if (y >= BAND_TOP && y <= H - BAND_BOTTOM) return 'word';
    return null;
  }
  const docPoint = (e) => { const r = overlay.getBoundingClientRect(); return [((e.clientX - r.left) / r.width) * W, ((e.clientY - r.top) / r.height) * H]; };
  const posOf = (id) => (id === 'title' || id === 'sub' || id === 'word' ? D[id] : D.shots[id]);
  let drag = null;
  on(overlay, 'pointerdown', (e) => {
    if (e.button !== 0) return;
    const [x, y] = docPoint(e);
    const id = pick(x, y);
    select(id);
    if (!id) return;
    const p = posOf(id);
    drag = { id, x, y, ox: p.x, oy: p.y, moved: false };
    overlay.setPointerCapture(e.pointerId);
  });
  on(overlay, 'pointermove', (e) => {
    const [x, y] = docPoint(e);
    if (!drag) { overlay.classList.toggle('move', !!pick(x, y)); return; }
    const p = posOf(drag.id);
    p.x = Math.round(drag.ox + x - drag.x); p.y = Math.round(drag.oy + y - drag.y);
    drag.moved = true;
    redraw();
  });
  on(overlay, 'pointerup', () => { if (drag?.moved) changed(); drag = null; });
  on(overlay, 'wheel', (e) => {
    const [x, y] = docPoint(e);
    const id = selected && selected !== 'look' ? selected : pick(x, y);
    if (!id || id === 'look') return;
    e.preventDefault();
    const k = e.deltaY < 0 ? 1.04 : 1 / 1.04;
    if (id === 'title' || id === 'sub') {
      const t = D[id], s = Math.min(4, Math.max(0.2, t.scale * k)), f = s / t.scale;
      t.x = Math.round(x + (t.x - x) * f); t.y = Math.round(y + (t.y - y) * f); t.scale = s;
    } else if (id === 'word') {
      const w = D.word, s = Math.min(2400, Math.max(120, w.size * k)), f = s / w.size;
      w.x = Math.round(x + (w.x - x) * f); w.y = Math.round(y + (w.y - y) * f); w.size = Math.round(s);
    } else {
      const s = D.shots[id], nw = Math.min(5000, Math.max(200, s.w * k)), f = nw / s.w;
      s.x = Math.round(x + (s.x - x) * f); s.y = Math.round(y + (s.y - y) * f); s.w = Math.round(nw);
    }
    redraw(); changedSoon();
  }, { passive: false });

  function paintOverlay() {
    octx.clearRect(0, 0, overlay.width, overlay.height);
    const b = selected && selected !== 'look' ? boxes[selected] : null;
    if (!b) return;
    const k = overlay.width / W;
    octx.save();
    octx.scale(k, k);
    if (selected === 'word') { octx.translate(b.x, b.y); octx.rotate(b.angle * Math.PI / 180); octx.translate(-b.x, -b.y); }
    octx.lineWidth = 2 / k;
    octx.setLineDash([8 / k, 6 / k]);
    octx.strokeStyle = 'rgba(4,133,247,.95)';
    const x0 = Math.max(b.x, 0), y0 = Math.max(b.y, 0), x1 = Math.min(b.x + b.w, W), y1 = Math.min(b.y + b.h, H);
    if (selected === 'word') octx.strokeRect(b.x, b.y, b.w, b.h); else octx.strokeRect(x0 + 1, y0 + 1, x1 - x0 - 2, y1 - y0 - 2);
    octx.restore();
  }

  /* ---------- the layer list and each layer's settings ---------- */
  const rows = new Map();
  function fillList() {
    list.replaceChildren(ui.el('div', { class: 'ht-sect' }, LAYERS.map((L) => {
      const pv = ui.el('span', { class: 'ht-pv' }, [svg(L.icon)]);
      const row = ui.el('div', { class: 'ht-row' + (L.id === 'look' ? ' global' : ''), role: 'button', tabindex: '0', title: L.label }, [pv, ui.el('span', { class: 'ht-nm', text: L.label })]);
      if (L.id !== 'look') {
        const o = () => posOf(L.id);
        const eye = ui.el('button', { type: 'button', class: 'ht-ib sm', title: 'Hide' }, [svg('eye')]);
        const sync = () => { const s = o(); eye.replaceChildren(svg(s.show ? 'eye' : 'eye-off')); eye.title = s.show ? 'Hide' : 'Show'; row.classList.toggle('off', !s.show); };
        eye.addEventListener('click', (e) => { e.stopPropagation(); o().show = !o().show; sync(); changed(); });
        sync();
        row.append(eye);
      }
      row.addEventListener('click', () => select(L.id));
      row.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); select(L.id); } });
      rows.set(L.id, { row, pv });
      return row;
    })));
    paintPreviews();
    for (const [id, r] of rows) r.row.classList.toggle('on', selected === id);
  }
  function paintPreviews() {
    for (const id of ['close', 'small']) {
      const r = rows.get(id), img = shots[id];
      if (!r || !img) continue;
      const c = canvas(100, 56), k = c.getContext('2d');
      const s = Math.max(100 / img.width, 56 / (img.height * 0.5));
      k.drawImage(img, (100 - img.width * s) / 2, -img.height * s * 0.08, img.width * s, img.height * s);
      r.pv.replaceChildren(ui.el('img', { alt: '', src: c.toDataURL() }));
    }
  }
  function select(id) {
    selected = id;
    for (const [k, r] of rows) r.row.classList.toggle('on', k === id);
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
      ui.header(props, L.label);
      if (id === 'title') {
        const g = ui.group(props, 'Text');
        words(g, 'Words', D.title, 'text');
        fontPick(g, D.title, 'font', 'title');
        const s = ui.group(props, 'Style');
        ui.slider(s, 'Size', D.title, 'scale', { min: 0.2, max: 4, step: 0.01, ...ui.pct, ...upd });
        ui.slider(s, 'Glow', D.title, 'glow', { min: 0, max: 2, step: 0.01, ...ui.pct, ...upd });
        ui.color(s, 'Colour', D.title, 'color', upd);
        ui.note(props, 'Drag the title on the picture to move it, scroll on it to resize it.');
      } else if (id === 'sub') {
        const g = ui.group(props, 'Text');
        words(g, 'Words', D.sub, 'text');
        fontPick(g, D.sub, 'font', 'sub');
        const s = ui.group(props, 'Style');
        ui.slider(s, 'Size', D.sub, 'scale', { min: 0.2, max: 4, step: 0.01, ...ui.pct, ...upd });
        ui.slider(s, 'Glow', D.sub, 'glow', { min: 0, max: 2, step: 0.01, ...ui.pct, ...upd });
        ui.color(s, 'Left colour', D.sub, 'from', upd);
        ui.color(s, 'Right colour', D.sub, 'to', { ...upd, title: 'The words fade from the left colour into this one' });
        ui.note(props, 'Drag the subtitle on the picture to move it, scroll on it to resize it.');
      } else if (id === 'close' || id === 'small') {
        const s = D.shots[id];
        const g = ui.group(props, 'Pose');
        ui.buttons(g, [
          { label: 'Pose in 3D', primary: true, icon: 'pose', onClick: () => poseIn3D(id), title: 'Pose in 3D\nOpens Picture mode. Pose and frame the character there, then press Thumbnail to bring that view back here' },
          { label: 'Render again', icon: 'refresh', onClick: () => renderShots([id]), title: 'Render again\nRenders this shot again with the app\'s current look and quality' },
        ]);
        ui.note(g, s.view ? 'This shot keeps its own pose and camera.' : 'Starts from the pose in the 3D view.');
        const l = ui.group(props, 'Light');
        ui.slider(l, 'Rim light', s, 'rim', { min: 0, max: 1.5, step: 0.01, ...ui.pct, ...upd, title: 'The fire-coloured edge on the side facing the glow' });
        ui.slider(l, 'Warmth', s, 'warm', { min: 0, max: 2, step: 0.01, ...ui.pct, ...upd, title: 'Warm light from the right, cooler on the left' });
        ui.slider(l, 'Glow', s, 'bloom', { min: 0, max: 1, step: 0.01, ...ui.pct, ...upd, title: 'A soft dreamy glow over the character' });
        const p = ui.group(props, 'Place');
        ui.slider(p, 'Size', s, 'w', { min: 200, max: 5000, step: 1, unit: ' px', ...upd });
        ui.note(props, 'Drag the character on the picture to move it, scroll on it to resize it.');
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
        ui.color(g, 'Fire', D.look, 'fire', { ...upd, title: 'The glow, the embers and the rim light on the characters' });
        ui.color(g, 'Stripes', D.look, 'stripes', { ...upd, title: 'The big word in the back' });
        ui.toggle(g, 'Embers', D.look, 'embers', upd);
        const l = ui.group(props, 'Character light');
        ui.toggle(l, 'Warm studio light', D.look, 'studio', { onChange: () => { changed(); renderShots(['close', 'small']); }, title: 'Renders the shots with a warm key light from the right and fire-coloured rims, made for this style. Off: the light you set in Picture mode' });
        ui.buttons(l, [{ label: 'Render both again', icon: 'refresh', onClick: () => renderShots(['close', 'small']) }]);
        ui.buttons(props, [{ label: 'Start over', icon: 'rotate-ccw', onClick: () => startOver(), title: 'Start over\nEvery setting of this style back to how it starts' }]);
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
    };
  };
  function applyView(v) {
    engine.setClip(v.clip ?? -1, v.time ?? 0);
    engine.setAdjust({ ...S.adjust, ...(v.adjust || {}) });
    (v.parts || []).forEach((shown, i) => { if (S.parts?.[i]) engine.setPartShown(i, shown); });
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
    Object.assign(s.light, { relight: 1, key: 1.6, keyColor: '#ffd9b8', keyAz: 45, keyEl: 50, fill: 0.15, ambient: 0.3, ambientColor: '#cdb6c6', shadowSoft: 0.35 });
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
        for (let i = 0; i < ids.length; i++) {
          const id = ids[i], s = D.shots[id];
          if (!s.view) s.view = defaultView(id);
          applyView(s.view);
          // rendered at about the size it is drawn, square
          const size = Math.round(Math.min(2400, Math.max(900, s.w)) / 8) * 8;
          const label = id === 'close' ? 'Rendering the close-up' : 'Rendering the second shot';
          busy(label, 0);
          const p = await engine.renderStill(size, size, samples, (v) => busy(label, (i + v) / ids.length), false);
          const c = canvas(p.width, p.height);
          c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(p.pixels.buffer ?? p.pixels, p.pixels.byteOffset ?? 0, p.width * p.height * 4), p.width, p.height), 0, 0);
          shots[id] = c;
          if (closed) return;
          redraw();
        }
      } catch (err) {
        ctx.toast('The character could not be rendered: ' + (err?.message || err), 'error');
      } finally {
        engine.setSettings(keepSettings);
        applyView(keepCam);
        engine.setAdjust(S.adjust);
        S.exporting = false;
        busy(null);
        save();
        paintPreviews();
      }
    })();
    return rendering;
  }
  function poseIn3D(id) {
    const s = D.shots[id];
    // the 3D view shows this shot's pose and camera to start from
    if (s.view) {
      if (s.view.clip !== S.clipIndex) ctx.selectAnimation(s.view.clip, s.view.time); else ctx.setTime?.(s.view.time);
      Object.assign(S.adjust, s.view.adjust || {});
      ctx.pushAdjust?.();
      engine.setCamera(...s.view.eye, ...s.view.target);
    }
    ctx.showcasePending = { root, id };
    ctx.setMode('picture');
    ctx.toast(`Pose and frame the ${id === 'close' ? 'close-up' : 'second shot'}, then press Thumbnail to bring it back.`);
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
  function changed() { redraw(); clearTimeout(saveTimer); saveTimer = setTimeout(save, 400); step(); live.forEach((f) => f()); }
  let soon = 0;
  function changedSoon() { clearTimeout(soon); soon = setTimeout(changed, 350); }
  function undo(dir) {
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
    ui.buttons(bar, [
      { label: 'Export PNG…', onClick: () => exportPng(), title: 'Export PNG\nSaves the thumbnail as a 1920 × 1080 PNG where you pick' },
      { label: 'Render character', onClick: () => renderShots(['close', 'small']), title: 'Render character\nRenders both shots again with their poses and the current quality' },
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
    close() {
      if (closed) return;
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
