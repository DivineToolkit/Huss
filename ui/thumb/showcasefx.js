// The Showcase look, drawn the way Photoshop draws the PSD it was made from (the user's own design): a warm
// gradient background, the second shot behind a dark fade, the close-up in front, a light overlay added on top,
// then the title and the line under it with their layer styles. Pure drawing, no app state: showcase.js keeps
// the settings and the editing, test pages can call it with any pictures.
//
//   drawShowcase(g, D, { close, small, light }) -> { title, sub, close, small } (what each layer covers)
//   processLight(img) -> canvas    a picture made into the light layer (greyed and darkened as in the PSD)
//   builtinLight() -> canvas       the light layer when no picture is set: soft streaks and sparkles
//
// Every number below comes from the PSD's layer data (1920 x 1080). Photoshop's gradients with Smoothness 100%
// ease between their stops as half linear, half smoothstep; the layer-style sizes become Gaussian blurs of
// 0.43 x size (outer glows), 0.49 x size (inner glow) and 0.38 x size (inner shadow); glows with Range 50 % reach
// full strength at half coverage; Linear Dodge effects add their colour times their strength. Those were measured
// against Photoshop's own render of the PSD (the perceptual fade's opacity too: eased, to the power 1.725).

export const W = 1920, H = 1080;

/* ---------- the PSD's numbers ---------- */
const rgb = (r, g, b) => [r / 255, g / 255, b / 255];
export const PSD = {
  // "BG": a gradient overlay, angle 90, reversed, scale 150 %, offset -61.35 % (dark at the bottom)
  bg: { top: rgb(202.00000315904617, 165.9299674630165, 108.52529257535934), bottom: rgb(1.003875732421875, 1.003875732421875, 1.003875732421875), center: H / 2 - 0.6135108092538522 * H, length: H * 1.5 },
  // "Gradient Fill 1": black, opaque at the bottom to clear, angle 90, scale 51.53 %, offset 24.57 %, perceptual
  fade: { center: H / 2 + 0.24568506066426966 * H, length: H * 0.515269696270978, power: 1.725 },
  // the two smart objects: centre, scale and turn (both are only scaled and turned). Photoshop drew the turned
  // one half a pixel further down and right than its corners say (measured against its render)
  small: { x: 1304.104 + 0.5, y: 540.0 + 0.5, scale: 0.6075389948963126, angle: 5.6114 },
  close: { x: 458.349, y: 666.229, scale: 0.844338998258208, angle: -0.688 },
  // "LIGHT": the picture in Linear Dodge, greyed (Hue/Saturation: saturation -100) then Levels gamma 0.48
  light: { gamma: 0.48 },
  // "Apollo": 85 pt x 3.6264, its baseline's left end at (1052.80, 875.69); "as asta": 85 pt x 1.2261 at (1411.65, 969.06)
  title: { size: 85 * 3.6263823224526974, x: 1052.797915218031, y: 875.6933958376402, advance: 744.091 },
  sub: { size: 85 * 1.2261208315086822, x: 1411.650714802594, y: 969.0613467315667, advance: 393.326, color: '#e9eeff' },
  // the title's layer style
  titleFx: {
    gradient: { top: '#e6b567', bottom: '#f3f9ff', offset: 0.19085624678739794, scale: 0.29 }, // gradient overlay, angle -90, aligned to the words
    drop: { opacity: 0.56, distance: 6 },                                     // drop shadow, black, angle 90, size 0
    outer: { color: rgb(172.00000494718552, 85.10116830468178, 14.840466566383839), opacity: 0.53, size: 120 }, // outer glow, softer
    inner: { color: rgb(229.99649047851562, 181.00112915039062, 103.0023193359375), opacity: 0.35, size: 7 }, // inner glow, Linear Dodge, edge
    shadow: { opacity: 0.4, distance: 5, angle: 45, size: 13 },              // inner shadow, white, Linear Dodge, global light 45
  },
  // the TEXT group's own style, on both lines together
  groupFx: {
    shadow: { color: rgb(229.99649047851562, 181.00112915039062, 103.0023193359375), opacity: 0.28, distance: 2 }, // inner shadow, Linear Dodge, angle 90, size 0
    outer: { color: rgb(229.99649047851562, 181.00112915039062, 103.0023193359375), opacity: 0.09, size: 250 },     // outer glow, softer
  },
};
// measured against Photoshop's render (see the header)
const GLOW_Q = 0.428, GLOW_K = 2, IGLOW_Q = 0.487, IGLOW_K = 2.14, ISHADOW_Q = 0.384;

/** Photoshop's Smoothness 100 % between two stops. */
export const ease = (t) => 0.5 * t + 1.5 * t * t - t * t * t;
const clamp01 = (v) => (v < 0 ? 0 : v > 1 ? 1 : v);
const hex = (h) => { const n = parseInt(String(h).replace('#', ''), 16) || 0; return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255]; };
const css = (c, a = 1) => `rgba(${Math.round(c[0] * 255)},${Math.round(c[1] * 255)},${Math.round(c[2] * 255)},${a})`;
const mk = (w = W, h = H) => { const c = document.createElement('canvas'); c.width = w; c.height = h; return c; };

/* ---------- the background, the fade ---------- */
function drawBackground(g, top) {
  const { bottom, center, length } = PSD.bg;
  const t0 = hex(top);
  // loc 0 (dark) at center + length / 2, loc 1 at center - length / 2; eased: sampled into a fine gradient
  const gr = g.createLinearGradient(0, center + length / 2, 0, center - length / 2);
  for (let i = 0; i <= 64; i++) {
    const t = i / 64, s = ease(t);
    gr.addColorStop(t, css([bottom[0] + (t0[0] - bottom[0]) * s, bottom[1] + (t0[1] - bottom[1]) * s, bottom[2] + (t0[2] - bottom[2]) * s]));
  }
  g.fillStyle = gr;
  g.fillRect(0, 0, W, H);
}
function drawFade(g) {
  const { center, length, power } = PSD.fade;
  const gr = g.createLinearGradient(0, center - length / 2, 0, center + length / 2);
  for (let i = 0; i <= 64; i++) { const u = i / 64; gr.addColorStop(u, `rgba(0,0,0,${Math.pow(ease(u), power)})`); }
  g.fillStyle = gr;
  g.fillRect(0, 0, W, H);
}

/* ---------- the shots ---------- */
/** Where a shot's picture goes: centre (x, y), width as drawn (w), turned by angle degrees. */
export function shotMatrix(img, s) {
  const k = s.w / img.width, a = (s.angle || 0) * Math.PI / 180, c = Math.cos(a) * k, si = Math.sin(a) * k;
  // the picture's middle at (x, y)
  const hw = img.width / 2, hh = img.height / 2;
  return [c, si, -si, c, s.x - (c * hw - si * hh), s.y - (si * hw + c * hh)];
}
function drawShot(g, img, s) {
  g.save();
  g.imageSmoothingEnabled = true; g.imageSmoothingQuality = 'high';
  g.setTransform(...shotMatrix(img, s));
  g.drawImage(img, 0, 0);
  g.restore();
}

/* ---------- the light ---------- */
/** A picture made into the light layer: cover-fit to 1920 x 1080, greyed (lightness), Levels gamma 0.48. */
export function processLight(img) {
  const c = mk(), g = c.getContext('2d', { willReadFrequently: true });
  const iw = img.width || img.naturalWidth, ih = img.height || img.naturalHeight;
  const k = Math.max(W / iw, H / ih);
  g.imageSmoothingQuality = 'high';
  g.fillStyle = '#000'; g.fillRect(0, 0, W, H);
  g.drawImage(img, (W - iw * k) / 2, (H - ih * k) / 2, iw * k, ih * k);
  const d = g.getImageData(0, 0, W, H), p = d.data, e = 1 / PSD.light.gamma;
  const lut = new Uint8ClampedArray(511);
  for (let i = 0; i < 511; i++) lut[i] = Math.round(Math.pow(i / 510, e) * 255);
  for (let i = 0; i < p.length; i += 4) {
    const r = p[i], gg = p[i + 1], b = p[i + 2];
    const v = lut[Math.max(r, gg, b) + Math.min(r, gg, b)];
    p[i] = p[i + 1] = p[i + 2] = v; p[i + 3] = 255;
  }
  g.putImageData(d, 0, 0);
  return c;
}
let builtin = null;
/** The light layer without a picture: soft streaks running down to the right, and a few sparkles. Same seed every time. */
export function builtinLight() {
  if (builtin) return builtin;
  const c = mk(), g = c.getContext('2d');
  g.fillStyle = '#000'; g.fillRect(0, 0, W, H);
  let seed = 7;
  const rnd = () => ((seed = (seed * 16807) % 2147483647) - 1) / 2147483646;
  const wisp = (x, y, len, thick, angle, v, blur) => {
    g.save();
    g.filter = `blur(${blur}px)`;
    g.translate(x, y); g.rotate(angle * Math.PI / 180); g.scale(1, thick / len);
    const gr = g.createRadialGradient(0, 0, 0, 0, 0, len);
    gr.addColorStop(0, `rgba(255,255,255,${v})`); gr.addColorStop(0.55, `rgba(255,255,255,${v * 0.35})`); gr.addColorStop(1, 'rgba(255,255,255,0)');
    g.fillStyle = gr; g.fillRect(-len, -len, 2 * len, 2 * len);
    g.restore();
  };
  // the main band from the upper left across the middle, and fainter ones around it
  wisp(620, 400, 560, 95, 24, 0.085, 24);
  wisp(1080, 560, 420, 120, 20, 0.07, 30);
  wisp(820, 120, 520, 55, 22, 0.06, 18);
  wisp(1300, 210, 360, 40, 18, 0.05, 14);
  wisp(1760, 520, 300, 34, 30, 0.06, 12);
  wisp(1750, 930, 200, 60, 55, 0.05, 18);
  wisp(380, 990, 420, 40, 28, 0.04, 16);
  wisp(1450, 780, 380, 70, 26, 0.035, 26);
  for (let i = 0; i < 10; i++) wisp(rnd() * W, rnd() * H, 260 + rnd() * 320, 18 + rnd() * 40, 16 + rnd() * 16, 0.02 + rnd() * 0.025, 10 + rnd() * 10);
  // sparkles: a bright core in a small halo
  for (let i = 0; i < 16; i++) {
    const x = rnd() * W, y = rnd() * H, r = 2 + rnd() * 4, v = 0.12 + rnd() * 0.16;
    const gr = g.createRadialGradient(x, y, 0, x, y, r * 2.2);
    gr.addColorStop(0, `rgba(255,255,255,${v})`); gr.addColorStop(0.4, `rgba(255,255,255,${v * 0.6})`); gr.addColorStop(1, 'rgba(255,255,255,0)');
    g.fillStyle = gr; g.fillRect(x - r * 3, y - r * 3, r * 6, r * 6);
  }
  builtin = c;
  return c;
}

/* ---------- the words and their layer styles ---------- */
// one-channel float pictures over a rectangle of the canvas (x0, y0, w, h)
function plane(r) { return { ...r, a: new Float32Array(r.w * r.h) }; }
function alphaOf(cv, r) {
  const d = cv.getContext('2d', { willReadFrequently: true }).getImageData(r.x, r.y, r.w, r.h).data, p = plane(r);
  for (let i = 0; i < p.a.length; i++) p.a[i] = d[i * 4 + 3] / 255;
  return p;
}
/** Gaussian blur (sigma in pixels), zero outside. Big ones are done at a quarter or half size. */
function gauss(src, w, h, sigma) {
  if (sigma <= 0.05) return Float32Array.from(src);
  const f = sigma > 48 ? 8 : sigma > 24 ? 4 : sigma > 12 ? 2 : 1;
  if (f > 1) {
    const sw = Math.ceil(w / f), shh = Math.ceil(h / f), small = new Float32Array(sw * shh);
    for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) small[((y / f) | 0) * sw + ((x / f) | 0)] += src[y * w + x];
    const n = f * f;
    for (let i = 0; i < small.length; i++) small[i] /= n;
    const b = gauss(small, sw, shh, Math.sqrt(Math.max(0.01, sigma * sigma / (f * f) - (1 - 1 / (f * f)) / 12)));
    const out = new Float32Array(w * h);
    for (let y = 0; y < h; y++) {
      const fy = Math.min(shh - 1, Math.max(0, (y + 0.5) / f - 0.5)), y0 = Math.floor(fy), y1 = Math.min(shh - 1, y0 + 1), ty = fy - y0;
      for (let x = 0; x < w; x++) {
        const fx = Math.min(sw - 1, Math.max(0, (x + 0.5) / f - 0.5)), x0 = Math.floor(fx), x1 = Math.min(sw - 1, x0 + 1), tx = fx - x0;
        const a = b[y0 * sw + x0] + (b[y0 * sw + x1] - b[y0 * sw + x0]) * tx, c = b[y1 * sw + x0] + (b[y1 * sw + x1] - b[y1 * sw + x0]) * tx;
        out[y * w + x] = a + (c - a) * ty;
      }
    }
    return out;
  }
  const rad = Math.ceil(sigma * 3), k = new Float32Array(2 * rad + 1);
  let sum = 0;
  for (let i = -rad; i <= rad; i++) { k[i + rad] = Math.exp(-(i * i) / (2 * sigma * sigma)); sum += k[i + rad]; }
  for (let i = 0; i < k.length; i++) k[i] /= sum;
  const tmp = new Float32Array(w * h), out = new Float32Array(w * h);
  for (let y = 0; y < h; y++) {
    const row = y * w;
    for (let x = 0; x < w; x++) {
      let s = 0;
      const lo = Math.max(-rad, -x), hi = Math.min(rad, w - 1 - x);
      for (let i = lo; i <= hi; i++) s += src[row + x + i] * k[i + rad];
      tmp[row + x] = s;
    }
  }
  for (let y = 0; y < h; y++) {
    const lo = Math.max(-rad, -y), hi = Math.min(rad, h - 1 - y);
    for (let x = 0; x < w; x++) {
      let s = 0;
      for (let i = lo; i <= hi; i++) s += tmp[(y + i) * w + x] * k[i + rad];
      out[y * w + x] = s;
    }
  }
  return out;
}
/** The plane moved by (dx, dy), sampled between pixels; zero where it comes from outside. */
function shifted(src, w, h, dx, dy) {
  const out = new Float32Array(w * h), ix = Math.floor(dx), iy = Math.floor(dy), fx = dx - ix, fy = dy - iy;
  if (!fx && !fy) {
    // whole pixels: rows copied over
    for (let y = Math.max(0, iy); y < Math.min(h, h + iy); y++) {
      const x0 = Math.max(0, ix), x1 = Math.min(w, w + ix);
      if (x1 > x0) out.set(src.subarray((y - iy) * w + x0 - ix, (y - iy) * w + x1 - ix), y * w + x0);
    }
    return out;
  }
  const w00 = (1 - fx) * (1 - fy), w10 = fx * (1 - fy), w01 = (1 - fx) * fy, w11 = fx * fy;
  for (let y = 0; y < h; y++) {
    const sy = y - iy;
    for (let x = 0; x < w; x++) {
      const sx = x - ix;
      let v = 0;
      if (sy >= 0 && sy < h) { const r = sy * w; if (sx >= 0 && sx < w) v += src[r + sx] * w00; if (sx - 1 >= 0 && sx - 1 < w) v += src[r + sx - 1] * w10; }
      if (sy - 1 >= 0 && sy - 1 < h) { const r = (sy - 1) * w; if (sx >= 0 && sx < w) v += src[r + sx] * w01; if (sx - 1 >= 0 && sx - 1 < w) v += src[r + sx - 1] * w11; }
      out[y * w + x] = v;
    }
  }
  return out;
}
function bboxOf(p) {
  let x0 = p.w, y0 = p.h, x1 = -1, y1 = -1;
  for (let y = 0; y < p.h; y++) for (let x = 0; x < p.w; x++) if (p.a[y * p.w + x] > 0) { if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y; }
  return x1 < 0 ? null : { x: p.x + x0, y: p.y + y0, w: x1 - x0 + 1, h: y1 - y0 + 1 };
}

let textCache = { key: '', canvas: null, boxes: null };
/**
 * Both lines with their styles, as one picture (the TEXT group with its outer glow). T: { title, sub } with
 * { show, text, x, y, size, font, align } for each (x, y: the baseline's anchor), the title also { top, bottom, glow }.
 */
export function drawWords(g, T) {
  const key = JSON.stringify(T);
  if (textCache.key !== key) textCache = { key, ...renderWords(T) };
  if (textCache.canvas) g.drawImage(textCache.canvas, textCache.at.x, textCache.at.y);
  return textCache.boxes;
}
function renderWords(T) {
  const lines = [T.sub, T.title].filter((l) => l && l.show && l.text && l.text.trim());
  const boxes = { title: null, sub: null };
  if (!lines.length) return { canvas: null, boxes, at: { x: 0, y: 0 } };
  // each line's coverage on a full-size canvas
  const cover = (l) => {
    const c = mk(), k = c.getContext('2d', { willReadFrequently: true });
    k.font = `${l.size}px ${l.font}`; k.textAlign = l.align || 'left'; k.textBaseline = 'alphabetic'; k.fillStyle = '#fff';
    k.fillText(l.text, l.x, l.y);
    return c;
  };
  const full = { x: 0, y: 0, w: W, h: H };
  const tA = T.title?.show && T.title.text?.trim() ? alphaOf(cover(T.title), full) : null;
  const sA = T.sub?.show && T.sub.text?.trim() ? alphaOf(cover(T.sub), full) : null;
  const tb = tA && bboxOf(tA), sb = sA && bboxOf(sA);
  boxes.title = tb; boxes.sub = sb;
  const any = [tb, sb].filter(Boolean);
  if (!any.length) return { canvas: null, boxes, at: { x: 0, y: 0 } };
  // the area the styles reach: the group's glow (3 sigma of 0.41 x 250) around both lines
  const glow = PSD.groupFx.outer.size * GLOW_Q * 3 + 8;
  const ux0 = Math.min(...any.map((b) => b.x)), uy0 = Math.min(...any.map((b) => b.y));
  const ux1 = Math.max(...any.map((b) => b.x + b.w)), uy1 = Math.max(...any.map((b) => b.y + b.h));
  const R = { x: Math.max(0, Math.floor(ux0 - glow)), y: Math.max(0, Math.floor(uy0 - glow)) };
  R.w = Math.min(W, Math.ceil(ux1 + glow)) - R.x; R.h = Math.min(H, Math.ceil(uy1 + glow)) - R.y;
  const n = R.w * R.h, idx = (x, y) => (y - R.y) * R.w + (x - R.x);
  const cut = (p) => { const o = new Float32Array(n); if (p) for (let y = 0; y < R.h; y++) o.set(p.a.subarray((R.y + y) * W + R.x, (R.y + y) * W + R.x + R.w), y * R.w); return o; };
  const aT = cut(tA), aS = cut(sA);
  const fx = PSD.titleFx, gfx = PSD.groupFx;
  // the group, premultiplied: the subtitle, then the title's drop shadow, outer glow and the title itself
  const gr = new Float32Array(n), gg = new Float32Array(n), gb = new Float32Array(n), ga = new Float32Array(n);
  const over = (i, r, g2, b, a) => { const k = 1 - a; gr[i] = r * a + gr[i] * k; gg[i] = g2 * a + gg[i] * k; gb[i] = b * a + gb[i] * k; ga[i] = a + ga[i] * k; };
  if (sA) {
    const c = hex(T.sub.color || PSD.sub.color);
    for (let i = 0; i < n; i++) if (aS[i] > 0) over(i, c[0], c[1], c[2], aS[i]);
  }
  if (tA) {
    const glowK = T.title.glow ?? 1;
    const drop = shifted(aT, R.w, R.h, 0, fx.drop.distance), dop = fx.drop.opacity;
    for (let i = 0; i < n; i++) { const a = dop * drop[i]; if (a > 0) { const k = 1 - a; gr[i] *= k; gg[i] *= k; gb[i] *= k; ga[i] = a + ga[i] * k; } }
    const og = gauss(aT, R.w, R.h, fx.outer.size * GLOW_Q), oc = fx.outer.color, oop = fx.outer.opacity * glowK;
    for (let i = 0; i < n; i++) {
      const v = og[i] * GLOW_K, a = Math.min(1, oop * (v > 1 ? 1 : v));
      if (a > 0) { const k = 1 - a; gr[i] = oc[0] * a + gr[i] * k; gg[i] = oc[1] * a + gg[i] * k; gb[i] = oc[2] * a + gb[i] * k; ga[i] = a + ga[i] * k; }
    }
    // the words' colour: the gradient overlay over the words' own box, then the inner glow and inner shadow
    const top = hex(T.title.top || fx.gradient.top), bot = hex(T.title.bottom || fx.gradient.bottom);
    const cy = tb.y + tb.h / 2 + fx.gradient.offset * tb.h, L = fx.gradient.scale * tb.h;
    // the inner effects only reach a few pixels in: worked out over the title's box and a margin
    const m = Math.ceil(3 * Math.max(fx.inner.size * IGLOW_Q, fx.shadow.size * ISHADOW_Q) + fx.shadow.distance + 2);
    const tx0 = Math.max(R.x, tb.x - m), ty0 = Math.max(R.y, tb.y - m), tw = Math.min(R.x + R.w, tb.x + tb.w + m) - tx0, th = Math.min(R.y + R.h, tb.y + tb.h + m) - ty0;
    const sub = new Float32Array(tw * th);
    for (let y = 0; y < th; y++) sub.set(aT.subarray(idx(tx0, ty0 + y), idx(tx0, ty0 + y) + tw), y * tw);
    const inv = new Float32Array(tw * th);
    for (let i = 0; i < inv.length; i++) inv[i] = 1 - sub[i];
    const ig = gauss(inv, tw, th, fx.inner.size * IGLOW_Q);
    const sd = fx.shadow.distance, sa = fx.shadow.angle * Math.PI / 180;
    const moved = shifted(sub, tw, th, -Math.cos(sa) * sd, Math.sin(sa) * sd);
    for (let i = 0; i < moved.length; i++) moved[i] = 1 - moved[i];
    const is = gauss(moved, tw, th, fx.shadow.size * ISHADOW_Q);
    const icol = fx.inner.color;
    for (let y = tb.y; y < tb.y + tb.h; y++) {
      const t = clamp01((y + 0.5 - (cy - L / 2)) / L), s = ease(t);
      const c0 = top[0] + (bot[0] - top[0]) * s, c1 = top[1] + (bot[1] - top[1]) * s, c2 = top[2] + (bot[2] - top[2]) * s;
      for (let x = tb.x; x < tb.x + tb.w; x++) {
        const i = idx(x, y), a = aT[i];
        if (a <= 0) continue;
        const j = (y - ty0) * tw + (x - tx0);
        let r = c0, g2 = c1, b = c2;
        const k1 = fx.inner.opacity * clamp01(ig[j] * IGLOW_K);
        // Linear Dodge: Photoshop adds the colour times the effect's strength
        r = Math.min(1, r + icol[0] * k1); g2 = Math.min(1, g2 + icol[1] * k1); b = Math.min(1, b + icol[2] * k1);
        const k2 = fx.shadow.opacity * is[j];
        r = Math.min(1, r + k2); g2 = Math.min(1, g2 + k2); b = Math.min(1, b + k2);
        over(i, r, g2, b, a);
      }
    }
  }
  // the group's own style: an inner shadow (Linear Dodge, 2 px down) and a wide soft glow under it all
  const gm = shifted(ga, R.w, R.h, 0, gfx.shadow.distance), sc = gfx.shadow.color;
  const gog = gauss(ga, R.w, R.h, gfx.outer.size * GLOW_Q), occ = gfx.outer.color, glowK = T.title?.glow ?? 1;
  const out = new ImageData(R.w, R.h), o = out.data;
  for (let i = 0; i < n; i++) {
    const a = ga[i];
    let r = 0, g2 = 0, b = 0;
    if (a > 1e-6) {
      r = gr[i] / a; g2 = gg[i] / a; b = gb[i] / a;
      const k = gfx.shadow.opacity * (1 - gm[i]);
      r = Math.min(1, r + sc[0] * k); g2 = Math.min(1, g2 + sc[1] * k); b = Math.min(1, b + sc[2] * k);
    }
    const ga2 = Math.min(1, gfx.outer.opacity * glowK * clamp01(gog[i] * GLOW_K)) * (1 - a);
    const A = a + ga2;
    if (A <= 0) continue;
    o[i * 4] = Math.round(((r * a + occ[0] * ga2) / A) * 255);
    o[i * 4 + 1] = Math.round(((g2 * a + occ[1] * ga2) / A) * 255);
    o[i * 4 + 2] = Math.round(((b * a + occ[2] * ga2) / A) * 255);
    o[i * 4 + 3] = Math.round(A * 255);
  }
  const canvas = mk(R.w, R.h);
  canvas.getContext('2d').putImageData(out, 0, 0);
  return { canvas, boxes, at: { x: R.x, y: R.y } };
}

/* ---------- the whole picture ---------- */
/**
 * D: { bg: { top }, light: { show, strength }, shots: { close, small } ({ show, x, y, w, angle }), words: { title, sub } (see drawWords) }
 * A: { close, small, light } pictures (light already made with processLight; none: the built-in one).
 */
export function drawShowcase(g, D, A = {}) {
  g.save();
  g.globalCompositeOperation = 'source-over'; g.globalAlpha = 1; g.filter = 'none';
  drawBackground(g, D.bg?.top || '#caa66d');
  if (D.shots.small.show && A.small) drawShot(g, A.small, D.shots.small);
  drawFade(g);
  if (D.shots.close.show && A.close) drawShot(g, A.close, D.shots.close);
  if (D.light?.show !== false) {
    g.globalCompositeOperation = 'lighter';
    g.globalAlpha = Math.max(0, Math.min(1, D.light?.strength ?? 1));
    g.drawImage(A.light || builtinLight(), 0, 0, W, H);
    // stronger than 100 %: the rest added again
    const more = (D.light?.strength ?? 1) - 1;
    if (more > 0) { g.globalAlpha = Math.min(1, more); g.drawImage(A.light || builtinLight(), 0, 0, W, H); }
    g.globalCompositeOperation = 'source-over'; g.globalAlpha = 1;
  }
  const boxes = drawWords(g, D.words);
  g.restore();
  return boxes;
}
