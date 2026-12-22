// "ZZZ menu" background for the thumbnail editor: dark rounded tiles with giant tone-on-tone words, small caption
// lines and fine carbon stripes, the whole scene tilted. Drawn here on a canvas at any size (the editor hands it to
// the compositor as the background picture), so the export has it at full resolution.
//
//   drawZzz(cfg, w, h) -> Promise<HTMLCanvasElement>
//   zzzPreset(name)    -> a full settings object
//
// No game font is bundled: the words use Arial Black by default, and any installed font can be picked.

export const PRESETS = [
  ['grey', 'ZZZ grey'],
  ['red', 'Showcase red'],
  ['mono', 'Mono dark'],
];

const BASE = {
  on: true, seed: 7,
  tiles: true, gap: 12, radius: 16, tileColor: '#1e1e20', backdrop: '#050506',
  words: ['ZENLESS', 'ZONE ZERO', 'BANGBOO'], wordFont: '', wordSize: 360, tracking: 0, wordColor: '#111112',
  small: ['NEW ERIDU SETTLERS GUIDE', 'SURVIVE IN A HOLLOW', 'HOLLOWS ARE AN APOCALYPTIC-LEVEL SPACE-TIME ENVIRONMENT'],
  smallFont: '', smallSize: 30, smallOpacity: 0.65,
  stripeKind: 'lines', stripeTwoTone: false, stripeAngle: -45, stripePeriod: 4, stripeDuty: 0.5, stripeContrast: 0.2, stripeTint: '#ffffff', stripeOn: 'tiles',
  rotation: -17, offX: 0, offY: 0, vignette: 0.45,
};

const PRESET = {
  grey: {},
  red: {
    tiles: false, backdrop: '#090302', wordColor: '#2a0c06', wordSize: 520, tracking: -10,
    stripeTwoTone: true, stripeAngle: -45, stripePeriod: 13, stripeDuty: 0.5, stripeContrast: 1, stripeTint: '#631e10', stripeOn: 'letters',
    rotation: -7, offX: 0, offY: 0, vignette: 0.35, smallOpacity: 0,
  },
  mono: {
    tileColor: '#171717', backdrop: '#030303', wordColor: '#080808', stripeTint: '#ffffff', stripeContrast: 0.12,
    smallOpacity: 0.5, vignette: 0.6,
  },
};

export function zzzPreset(name = 'grey', words) {
  const c = { ...BASE, words: [...BASE.words], small: [...BASE.small], ...PRESET[name] };
  if (name === 'red') c.words = [words?.at(-1) || 'BANGBOO'];
  else if (words?.length >= 3) c.words = [...words];
  // coming from the one-word red look: keep that word (the name) as line 3, the other lines go back to their defaults
  else if (words?.length) c.words = [BASE.words[0], BASE.words[1], words.at(-1) || BASE.words[2]];
  c.preset = name;
  return c;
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

/** The pattern(s): the game's BgObliqueLine01 measured (12 x 10 px tile, diagonal stripe, half of each period, alpha only,
 *  one step across per step down) made procedurally; drawn at 3x so a turned pattern stays crisp. */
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
    // lines run along the angle (-45 = the game's: from upper left to lower right); the pattern's columns are turned
    pat.setTransform(new DOMMatrix().rotate(kind === 'dots' ? angle + 45 : 90 + angle).scale(1 / S));
    return pat;
  };
  const kind = c.stripeKind || 'lines';
  return kind === 'cross' ? [make(c.stripeAngle, 'lines'), make(-c.stripeAngle, 'lines')] : [make(c.stripeAngle, kind)];
}

/** The tiles of a scene `R` wide each way around the middle: columns of different widths cut into different heights. */
function layout(c, R, k) {
  const rand = rng(c.seed * 7919 + 13);
  const out = [];
  let x = -R;
  while (x < R) {
    const w = (190 + rand() * 330) * k;
    let y = -R - rand() * 300 * k;
    while (y < R) {
      // mostly bars, now and then a small square
      const h = (rand() < 0.35 ? 150 + rand() * 90 : 190 + rand() * 260) * k;
      out.push({ x, y, w, h });
      y += h;
    }
    x += w;
  }
  return out;
}

export async function drawZzz(c, W = 1920, H = 1080) {
  const k = W / 1920; // everything is sized for 1920 wide
  const wordFam = await family(c.wordFont, '"Arial Black", Impact, sans-serif');
  const smallFam = await family(c.smallFont, '"Arial Black", Impact, sans-serif');
  const cv = document.createElement('canvas');
  cv.width = W; cv.height = H;
  const g = cv.getContext('2d');
  g.fillStyle = c.backdrop; g.fillRect(0, 0, W, H);

  const R = Math.hypot(W, H) / 2 + 80 * k;
  g.save();
  g.translate(W / 2, H / 2);
  g.rotate((c.rotation * Math.PI) / 180);
  g.translate(c.offX * k, c.offY * k);

  // the area the tiles cover (everything, when tiles are off)
  const area = new Path2D();
  const gap = c.gap * k;
  if (c.tiles) for (const t of layout(c, R * 1.4, k)) rrect(area, t.x + gap / 2, t.y + gap / 2, t.w - gap, t.h - gap, c.radius * k);
  else area.rect(-R * 1.4, -R * 1.4, R * 2.8, R * 2.8);
  if (c.tiles) { g.fillStyle = c.tileColor; g.fill(area); }

  const pats = stripePatterns(g, c, k);
  const stripes = (path) => { g.save(); g.clip(path); for (const p of pats) { g.fillStyle = p; g.fillRect(-R * 1.5, -R * 1.5, R * 3, R * 3); } g.restore(); };
  if (c.stripeOn === 'tiles' && c.tiles) stripes(area);

  // the big words, stacked, each pushed a little sideways; cut off by the tile edges
  const lines = (c.words || []).slice(0, 3).map((s) => String(s).toUpperCase()).filter((s) => s.trim());
  const ws = c.wordSize * k;
  if (lines.length) {
    const rand = rng(c.seed * 31 + 5);
    g.save();
    g.clip(area);
    g.font = `900 ${ws}px ${wordFam}`;
    g.letterSpacing = `${c.tracking * k}px`;
    g.textBaseline = 'alphabetic';
    const lh = ws * 1.02, top = -((lines.length - 1) * lh) / 2;
    lines.forEach((s, i) => {
      const x = -g.measureText(s.toUpperCase()).width / 2 + (rand() - 0.5) * 300 * k + 160 * k, y = top + i * lh + ws * 0.35;
      g.fillStyle = c.wordColor;
      g.fillText(s, x, y);
      lines[i] = { s, x, y };
    });
    if (c.stripeOn === 'letters') {
      // fill the letters with the stripes: draw them as a mask on a scratch layer, then lay it on
      const sc = document.createElement('canvas'); sc.width = W; sc.height = H;
      const sg = sc.getContext('2d');
      sg.setTransform(g.getTransform());
      sg.font = g.font; sg.letterSpacing = g.letterSpacing; sg.fillStyle = '#000';
      for (const l of lines) sg.fillText(l.s, l.x, l.y);
      sg.globalCompositeOperation = 'source-in';
      for (const p of pats) { sg.fillStyle = p; sg.fillRect(-R * 1.5, -R * 1.5, R * 3, R * 3); }
      g.save(); g.setTransform(1, 0, 0, 1, 0, 0); g.drawImage(sc, 0, 0); g.restore();
    }
    g.restore();
  }

  // small lines of text: a column low on the left of the words and a second to its right
  const small = (c.small || []).map((s) => String(s).toUpperCase()).filter((s) => s.trim());
  if (small.length && c.smallOpacity > 0) {
    const ss = c.smallSize * k;
    g.save();
    g.clip(area);
    g.font = `800 ${ss}px ${smallFam}`;
    g.letterSpacing = `${ss * 0.12}px`;
    g.fillStyle = `rgba(150,150,152,${c.smallOpacity})`;
    const rand = rng(c.seed * 17 + 3);
    const first = lines[0] && lines[0].x != null ? lines[0] : null;
    const bx = first ? first.x + 20 * k : (-80 + rand() * 160) * k;
    const by = first ? first.y - ws * 0.95 - ss * 3 : (-R * 0.3 - rand() * 80) * k;
    small.forEach((s, i) => g.fillText(s, bx + (i % 2) * 40 * k, by + i * ss * 1.45));
    g.restore();
  }

  if (c.stripeOn === 'all') stripes(area);
  g.restore();

  // darker towards the edges, more to the right and below than to the left
  if (c.vignette > 0) {
    const gr = g.createRadialGradient(W * 0.3, H * 0.35, H * 0.2, W * 0.4, H * 0.5, Math.hypot(W, H) * 0.58);
    gr.addColorStop(0, rgba(c.backdrop, 0));
    gr.addColorStop(1, rgba(c.backdrop, Math.min(1, c.vignette)));
    g.fillStyle = gr; g.fillRect(0, 0, W, H);
  }
  return cv;
}
