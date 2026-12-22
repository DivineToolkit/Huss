// "ZZZ menu" background for the thumbnail editor, as the game's menu has it: giant block letters cut by black slits,
// each letter a rounded tile filled with fine carbon stripes, on black; a small tag tile, grey caption lines on the
// black, the whole scene tilted. Drawn here on a canvas at any size (the editor hands it to the compositor as the
// background picture), so the export has it at full resolution.
//
//   drawZzz(cfg, w, h) -> Promise<HTMLCanvasElement>
//   zzzPreset(name)    -> a full settings object
//
// No game font is bundled: the letters are drawn here as blocks (GLYPHS), and any installed font can be picked instead.

export const PRESETS = [
  ['grey', 'ZZZ grey'],
  ['red', 'Showcase red'],
  ['mono', 'Mono dark'],
];

const VERSION = 2;

const BASE = {
  v: VERSION, on: true, seed: 7,
  gap: 14, radius: 14, tileColor: '#19191a', backdrop: '#000000',
  words: ['ZENLESS', 'ZONE ZERO', 'BANGBOO'], wordFont: '', wordSize: 250,
  tag: 'ZENLESS ZONE ZERO',
  small: ['NEW ERIDU SETTLERS GUIDE', 'SURVIVE IN A HOLLOW', 'HOLLOWS ARE AN APOCALYPTIC-LEVEL', 'THE INTERNAL SPACE-TIME ENVIRONMENT'],
  smallFont: '', smallSize: 26, smallOpacity: 0.22,
  stripeKind: 'lines', stripeTwoTone: false, stripeAngle: -40, stripePeriod: 7, stripeDuty: 0.5, stripeContrast: 0.09, stripeTint: '#ffffff', stripeOn: 'letters',
  rotation: -13, offX: 0, offY: 0, vignette: 0.75, blur: 0,
};

const PRESET = {
  grey: {},
  red: {
    tileColor: '#3e0f08', backdrop: '#170403', wordSize: 330,
    stripeTwoTone: true, stripePeriod: 9, stripeContrast: 0.8, stripeTint: '#8c2c16',
    rotation: -9, vignette: 0.55, blur: 3, smallOpacity: 0.22,
  },
  mono: {
    tileColor: '#121212', stripeContrast: 0.05, smallOpacity: 0.16, vignette: 0.85,
  },
};

export function zzzPreset(name = 'grey', words) {
  const c = { ...BASE, words: [...BASE.words], small: [...BASE.small], ...PRESET[name] };
  if (words?.length >= 3) c.words = [...words];
  // the older one-word red look: that word (the name) goes on line 3, the other lines keep their defaults
  else if (words?.length) c.words = [BASE.words[0], BASE.words[1], words.at(-1) || BASE.words[2]];
  c.preset = name;
  return c;
}

/** Settings saved by the first version (dark text on random tiles) take the new look, keeping their words and seed. */
function upgrade(c) {
  if ((c.v | 0) >= VERSION) return c;
  const keep = { words: c.words, seed: c.seed ?? BASE.seed, on: c.on ?? true, preset: PRESET[c.preset] ? c.preset : 'grey' };
  for (const k of Object.keys(c)) delete c[k];
  return Object.assign(c, zzzPreset(keep.preset, keep.words), { seed: keep.seed, on: keep.on });
}

/* ---------- fonts: an installed font by its full name, as a FontFace made once ---------- */
const faces = new Map();
async function family(name, fallback) {
  if (!name) return fallback;
  if (!faces.has(name)) {
    const fam = 'zzzf' + faces.size;
    const face = new FontFace(fam, `local("${name.replace(/["\\]/g, '')}")`);
    faces.set(name, face.load().then((f) => { document.fonts.add(f); return `"${fam}"`; }).catch(() => null));
  }
  return (await faces.get(name)) || fallback;
}
const CAPTION = '"Bahnschrift SemiBold Condensed", "Bahnschrift", "Arial Narrow", sans-serif';
const TAG = '"Bahnschrift Bold", "Bahnschrift", "Arial Black", sans-serif';

/* ---------- helpers ---------- */
function rng(seed) {
  let a = (seed >>> 0) + 0x6d2b79f5;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
const hexRgb = (h) => { const n = parseInt(String(h).replace('#', ''), 16) || 0; return [(n >> 16) & 255, (n >> 8) & 255, n & 255]; };
const rgba = (h, a) => { const [r, g, b] = hexRgb(h); return `rgba(${r},${g},${b},${a})`; };
const dim = (h, k) => { const [r, g, b] = hexRgb(h); return '#' + [r, g, b].map((v) => Math.round(Math.min(255, v * k)).toString(16).padStart(2, '0')).join(''); };

function rrect(p, x, y, w, h, r) {
  r = Math.max(0, Math.min(r, w / 2, h / 2));
  p.moveTo(x + r, y);
  p.arcTo(x + w, y, x + w, y + h, r);
  p.arcTo(x + w, y + h, x, y + h, r);
  p.arcTo(x, y + h, x, y, r);
  p.arcTo(x, y, x + w, y, r);
  p.closePath();
}

/* ---------- block letters ----------
 * Each letter is a tile one unit high and `w` wide (an outline polygon, else a rounded rectangle) with cuts taken out:
 * [x, y, w, h] rectangles or [[x, y], ...] polygons, in letter units. Stems are 0.27 thick, slits 0.085. */
const T = 0.085;
const GLYPHS = {
  A: { w: 0.82, shape: [[0.3, 0], [0.82, 0], [0.82, 1], [0, 1], [0, 0.38]], cuts: [[0.29, 0.3, 0.26, 0.16], [0.29, 0.62, 0.26, 0.38]] },
  B: { w: 0.8, cuts: [[0.27, 0.27, 0.32, T], [0.27, 0.64, 0.32, T]] },
  C: { w: 0.78, cuts: [[0.27, 0.27, 0.51, 0.46]] },
  D: { w: 0.8, cuts: [[0.27, 0.27, 0.26, 0.46]] },
  E: { w: 0.74, cuts: [[0.27, 0.27, 0.47, T], [0.27, 0.64, 0.47, T]] },
  F: { w: 0.74, cuts: [[0.27, 0.27, 0.47, T], [0.27, 0.62, 0.47, 0.38]] },
  G: { w: 0.8, cuts: [[0.27, 0.27, 0.53, 0.12], [0.27, 0.39, 0.24, 0.34]] },
  H: { w: 0.8, cuts: [[0.27, 0, 0.26, 0.4], [0.27, 0.6, 0.26, 0.4]] },
  I: { w: 0.27, cuts: [] },
  J: { w: 0.7, cuts: [[0, 0, 0.43, 0.66]] },
  K: { w: 0.82, cuts: [[[0.27, 0], [0.6, 0], [0.27, 0.42]], [[0.27, 0.58], [0.6, 1], [0.27, 1]], [[0.82, 0.18], [0.82, 0.82], [0.52, 0.5]]] },
  L: { w: 0.7, cuts: [[0.27, 0, 0.43, 0.7]] },
  M: { w: 1.05, cuts: [[0.27, 0.3, 0.17, 0.7], [0.61, 0.3, 0.17, 0.7], [[0.36, 0], [0.69, 0], [0.525, 0.2]]] },
  N: { w: 0.9, cuts: [[[0.42, 0], [0.63, 0], [0.63, 0.64]], [[0.27, 0.36], [0.27, 1], [0.48, 1]]] },
  O: { w: 0.82, cuts: [[0.27, 0.27, 0.28, 0.46]] },
  P: { w: 0.8, cuts: [[0.27, 0.27, 0.26, 0.14], [0.27, 0.6, 0.53, 0.4]] },
  Q: { w: 0.82, cuts: [[0.27, 0.27, 0.28, 0.46], [[0.82, 0.72], [0.82, 1], [0.56, 1]]] },
  R: { w: 0.8, cuts: [[0.27, 0.27, 0.26, 0.14], [0.27, 0.6, 0.2, 0.4], [[0.56, 0.62], [0.8, 0.62], [0.8, 0.92]]] },
  S: { w: 0.8, cuts: [[0.27, 0.27, 0.53, T], [0, 0.64, 0.53, T]] },
  T: { w: 0.8, cuts: [[0, 0.3, 0.27, 0.7], [0.53, 0.3, 0.27, 0.7]] },
  U: { w: 0.82, cuts: [[0.27, 0, 0.28, 0.7]] },
  V: { w: 0.86, shape: [[0, 0], [0.86, 0], [0.6, 1], [0.26, 1]], cuts: [[[0.3, 0], [0.56, 0], [0.43, 0.62]]] },
  W: { w: 1.05, cuts: [[0.27, 0, 0.17, 0.7], [0.61, 0, 0.17, 0.7]] },
  X: { w: 0.86, cuts: [[[0.27, 0], [0.59, 0], [0.43, 0.36]], [[0.27, 1], [0.59, 1], [0.43, 0.64]], [[0, 0.22], [0.2, 0.5], [0, 0.78]], [[0.86, 0.22], [0.66, 0.5], [0.86, 0.78]]] },
  Y: { w: 0.86, cuts: [[[0.3, 0], [0.56, 0], [0.43, 0.36]], [0, 0.55, 0.29, 0.45], [0.57, 0.55, 0.29, 0.45]] },
  Z: { w: 0.8, cuts: [[[0, 0.27], [0.5, 0.27], [0, 0.66]], [[0.8, 0.34], [0.8, 0.73], [0.3, 0.73]]] },
  1: { w: 0.5, cuts: [[0, 0.25, 0.23, 0.75]] },
  2: { w: 0.8, cuts: [[0, 0.27, 0.53, T], [0.27, 0.64, 0.53, T]] },
  3: { w: 0.78, cuts: [[0, 0.27, 0.51, T], [0, 0.64, 0.51, T]] },
  4: { w: 0.8, cuts: [[0.27, 0, 0.26, 0.45], [0, 0.66, 0.53, 0.34]] },
  6: { w: 0.8, cuts: [[0.27, 0.27, 0.53, T], [0.27, 0.62, 0.26, 0.13]] },
  7: { w: 0.76, cuts: [[0, 0.3, 0.49, 0.7]] },
  9: { w: 0.8, cuts: [[0.27, 0.27, 0.26, 0.13], [0, 0.64, 0.53, T]] },
  '.': { w: 0.27, shape: [[0, 0.73], [0.27, 0.73], [0.27, 1], [0, 1]], cuts: [] },
  '-': { w: 0.42, shape: [[0, 0.38], [0.42, 0.38], [0.42, 0.62], [0, 0.62]], cuts: [] },
};
GLYPHS[0] = GLYPHS.O; GLYPHS[5] = GLYPHS.S; GLYPHS[8] = GLYPHS.B;
const SPACE = 0.45;

/** A word's width in letter units (gap `gu` between letters, also in units). */
function blockWidth(s, gu) {
  let w = 0;
  for (const ch of s) w += (GLYPHS[ch]?.w ?? SPACE) + gu;
  return Math.max(0, w - gu);
}

/** Draws `s` as block letters `h` high with its top left at (x, y): tiles filled, then the cuts taken out. */
function drawBlocks(g, s, x, y, h, gu, radius) {
  const tiles = new Path2D(), cuts = new Path2D();
  let cx = x;
  for (const ch of s) {
    const gl = GLYPHS[ch];
    if (!gl) { cx += (SPACE + gu) * h; continue; }
    const P = (pt) => [cx + pt[0] * h, y + pt[1] * h];
    if (gl.shape) {
      gl.shape.forEach((pt, i) => { const [px, py] = P(pt); i ? tiles.lineTo(px, py) : tiles.moveTo(px, py); });
      tiles.closePath();
    } else rrect(tiles, cx, y, gl.w * h, h, radius);
    for (const c of gl.cuts) {
      if (typeof c[0] === 'number') cuts.rect(cx + c[0] * h, y + c[1] * h, c[2] * h, c[3] * h);
      else { c.forEach((pt, i) => { const [px, py] = P(pt); i ? cuts.lineTo(px, py) : cuts.moveTo(px, py); }); cuts.closePath(); }
    }
    cx += (gl.w + gu) * h;
  }
  g.fillStyle = '#fff';
  g.fill(tiles);
  g.save(); g.globalCompositeOperation = 'destination-out'; g.fill(cuts); g.restore();
}

/** The stripe pattern(s): the game's BgObliqueLine01 measured (a diagonal stripe, half of each period, alpha only)
 *  made procedurally; drawn at 3x so a turned pattern stays crisp. */
function stripePatterns(g, c, k) {
  const S = 3, per = Math.max(2, c.stripePeriod * k) * S;
  const duty = Math.min(0.95, Math.max(0.05, c.stripeDuty));
  const a = c.stripeContrast;
  const make = (angle, kind) => {
    const t = document.createElement('canvas');
    const tg = t.getContext('2d');
    if (kind === 'dots') {
      // BgObliquePoint: a dot in each cell, a second one in the corners (checker)
      t.width = t.height = Math.max(4, Math.round(per));
      tg.fillStyle = rgba(c.stripeTint, a);
      const r = t.width * 0.17 * (0.5 + duty);
      for (const [x, y] of [[0.5, 0.5], [0, 0], [1, 0], [0, 1], [1, 1]]) { tg.beginPath(); tg.arc(x * t.width, y * t.height, r * (x === 0.5 ? 1 : 0.8), 0, 7); tg.fill(); }
    } else {
      t.width = Math.max(2, Math.round(per)); t.height = 4;
      tg.fillStyle = rgba(c.stripeTint, a); tg.fillRect(0, 0, t.width * duty, 4);
      if (c.stripeTwoTone) { tg.fillStyle = rgba(dim(c.stripeTint, 0.35), a); tg.fillRect(t.width * duty, 0, t.width * (1 - duty), 4); }
    }
    const pat = g.createPattern(t, 'repeat');
    pat.setTransform(new DOMMatrix().rotate(kind === 'dots' ? angle + 45 : 90 + angle).scale(1 / S));
    return pat;
  };
  const kind = c.stripeKind || 'lines';
  return kind === 'cross' ? [make(c.stripeAngle, 'lines'), make(-c.stripeAngle, 'lines')] : [make(c.stripeAngle, kind)];
}

export async function drawZzz(c, W = 1920, H = 1080) {
  upgrade(c);
  const k = W / 1920; // everything is sized for 1920 wide
  const font = c.wordFont ? await family(c.wordFont, null) : null;
  const smallFam = await family(c.smallFont, CAPTION);
  const cv = document.createElement('canvas');
  cv.width = W; cv.height = H;
  const g = cv.getContext('2d');
  g.fillStyle = c.backdrop; g.fillRect(0, 0, W, H);

  const R = Math.hypot(W, H) / 2 + 200 * k;
  const S = c.wordSize * k, gap = c.gap * k, gu = gap / S, rad = c.radius * k;
  const m = new DOMMatrix().translate(W / 2, H / 2).rotate(c.rotation).translate(c.offX * k, c.offY * k);

  // the letters' layer: white shapes first, coloured and striped after
  const lay = document.createElement('canvas'); lay.width = W; lay.height = H;
  const L = lay.getContext('2d');
  L.setTransform(m);

  const rand = rng(c.seed * 7919 + 13);
  const words = (c.words || []).map((s) => String(s || '').toUpperCase().trim());
  const pick = (i) => words[i] || words.find(Boolean) || '';
  /** One row of a word `h` high, repeated across the whole tilted scene, starting at a seeded place. */
  const row = (text, y, h) => {
    if (!text) return;
    if (font) {
      L.font = `900 ${h * 1.36}px ${font}`;
      L.textBaseline = 'alphabetic';
      L.fillStyle = '#fff';
      const ww = L.measureText(text + ' ').width;
      for (let x = -R - rand() * ww; x < R; x += ww) L.fillText(text, x, y + h);
      return;
    }
    const ww = (blockWidth(text, gu) + SPACE + gu) * h;
    for (let x = -R - rand() * ww; x < R; x += ww) drawBlocks(L, text, x, y, h, gu, rad * (h / S));
  };

  // the rows, top to bottom: the name, the tag and captions, a word, the name small, a word, and more past the edges
  const small = S * 0.42, band = S * 0.66;
  const yTag = -band / 2 - S * 0.25;
  row(pick(0), yTag - gap - S - gap - S, S);
  row(pick(2), yTag - gap - S, S);
  const yWord = yTag + band + gap;
  row(pick(0), yWord, S);
  row(pick(2), yWord + S + gap, small);
  row(pick(1), yWord + S + gap + small + gap, S);
  row(pick(2), yWord + 2 * S + 3 * gap + small, S);

  // the tag: a small tile on the band, left of the middle, with its words cut out of it
  const tag = String(c.tag || '').toUpperCase().split(/\s+/).filter(Boolean).slice(0, 3);
  const tagX = -W * 0.22 + (rand() - 0.5) * 120 * k, tagW = S * 1.25;
  if (tag.length) {
    const tile = new Path2D(); rrect(tile, tagX, yTag, tagW, band, rad);
    L.fillStyle = '#fff'; L.fill(tile);
    const ts = band / (tag.length + 0.9);
    L.save();
    L.globalCompositeOperation = 'destination-out';
    L.font = `700 ${ts * 1.18}px ${TAG}`;
    L.textBaseline = 'top';
    tag.forEach((s, i) => L.fillText(s, tagX + ts * 0.55, yTag + ts * (0.45 + i)));
    L.restore();
  }

  // colour, then stripes on the letters only (or over everything, after)
  L.setTransform(1, 0, 0, 1, 0, 0);
  L.globalCompositeOperation = 'source-in';
  L.fillStyle = c.tileColor; L.fillRect(0, 0, W, H);
  L.globalCompositeOperation = 'source-atop';
  L.setTransform(m);
  const pats = stripePatterns(L, c, k);
  if (c.stripeOn !== 'all') for (const p of pats) { L.fillStyle = p; L.fillRect(-R * 1.5, -R * 1.5, R * 3, R * 3); }
  L.globalCompositeOperation = 'source-over';
  L.setTransform(1, 0, 0, 1, 0, 0);

  if (c.blur > 0) g.filter = `blur(${c.blur * k}px)`;
  g.drawImage(lay, 0, 0);
  g.filter = 'none';

  // the captions: grey lines on the black band, two short columns right of the tag
  const lines = (c.small || []).map((s) => String(s).toUpperCase()).filter((s) => s.trim());
  if (lines.length && c.smallOpacity > 0) {
    const ss = c.smallSize * k;
    g.save();
    g.setTransform(m);
    g.font = `600 ${ss}px ${smallFam}`;
    g.letterSpacing = `${ss * 0.04}px`;
    g.textBaseline = 'top';
    // the letters' colour, lighter: grey on the grey look, a dusty red on the red one
    g.fillStyle = rgba(dim(c.tileColor, 2.6), Math.min(1, c.smallOpacity * 4));
    const half = Math.ceil(lines.length / 2), x0 = tag.length ? tagX + tagW + gap * 2 : -W * 0.2;
    const colW = Math.max(...lines.slice(0, half).map((s) => g.measureText(s).width)) + ss * 2.2;
    lines.forEach((s, i) => {
      const col = i < half ? 0 : 1, r = col ? i - half : i;
      g.fillText(s, x0 + col * colW, yTag + band * (col ? 0.12 : 0.42) + r * ss * 1.2);
    });
    g.restore();
  }

  if (c.stripeOn === 'all') {
    g.save(); g.setTransform(m);
    for (const p of stripePatterns(g, c, k)) { g.fillStyle = p; g.fillRect(-R * 1.5, -R * 1.5, R * 3, R * 3); }
    g.restore();
  }

  // the light: brightest a little up and left of the middle, falling to the backdrop toward the edges
  if (c.vignette > 0) {
    const gr = g.createRadialGradient(W * 0.42, H * 0.38, H * 0.1, W * 0.45, H * 0.45, Math.hypot(W, H) * 0.62);
    gr.addColorStop(0, rgba(c.backdrop, 0));
    gr.addColorStop(0.55, rgba(c.backdrop, Math.min(1, c.vignette) * 0.45));
    gr.addColorStop(1, rgba(c.backdrop, Math.min(1, c.vignette)));
    g.fillStyle = gr; g.fillRect(0, 0, W, H);
  }
  return cv;
}
