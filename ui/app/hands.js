// Hand presets, built as joint tweaks on top of the animation (engine.tweaks() / setTweaks()).
//
//   ctx.hands.presets          [{ id, label }]  relaxed, open, fist, grip, point, peace
//   ctx.hands.available()      true when the open model has finger joints
//   ctx.hands.apply(id, side)  side 'left' | 'right' | 'both' (default 'both'); one undo step
//   ctx.hands.clear(side)      puts the fingers back to what the animation does
//   ctx.hands.current()        { left: id|null, right: id|null }
//   ctx.hands.tweaksFor(id, side)  the finger tweaks alone, as { bone: [x,y,z,w] } (does not touch the engine)
//
// How it works with any rig (League "L_Index2", Deadlock "finger_index_1_L", other games "Bip001 L Finger11"): the fingers are found
// by name and by their parent links, each finger's bend axis is worked out from the pose's geometry (so left and right
// bend the right way whatever the bone axes are), and every joint is turned from where the animation has it to the
// preset's angle. The turns are normal joint tweaks: they show in the joint editor, undo, and are saved with the skin.
import { ctx } from './core.js';
import * as ui from './ui.js';

const S = ctx.state;

/** Bend per joint in radians, base to tip, for thumb / index / middle / ring / pinky. */
const SPREAD = { index: 0, middle: 1, ring: 2, pinky: 3 };
const T = (f, t) => ({ thumb: t, index: f[0], middle: f[1], ring: f[2], pinky: f[3] });
const FIST = [1.4, 1.75, 1.1];
const OUT = [0.02, 0.02, 0.0];
export const PRESETS = [
  { id: 'relaxed', label: 'Relaxed', bend: T([[0.2, 0.35, 0.2], [0.25, 0.4, 0.25], [0.3, 0.45, 0.3], [0.35, 0.5, 0.3]], [0.15, 0.15, 0.1]) },
  { id: 'open', label: 'Open', bend: T([OUT, OUT, OUT, OUT], [0, 0, 0]) },
  { id: 'fist', label: 'Fist', bend: T([FIST, FIST, FIST, FIST], [0.5, 0.9, 0.7]) },
  { id: 'grip', label: 'Grip', bend: T([[0.8, 0.9, 0.6], [0.85, 0.95, 0.6], [0.9, 1.0, 0.65], [0.95, 1.05, 0.65]], [0.4, 0.5, 0.4]) },
  { id: 'point', label: 'Point', bend: T([OUT, FIST, FIST, FIST], [0.45, 0.75, 0.55]) },
  { id: 'peace', label: 'Peace', bend: T([OUT, OUT, FIST, FIST], [0.5, 0.9, 0.7]) },
];

/* ------------------------------------------------------------ finding the fingers */

const NAMES = [['thumb', /thumb|finger0\d?\b/], ['index', /index|pointer|finger1\d?\b/], ['middle', /middle|mid\b|finger2\d?\b/], ['ring', /ring|finger3\d?\b/], ['pinky', /pink|little|finger4\d?\b/]];
const lower = (n) => String(n).toLowerCase().replace(/[^a-z0-9]+/g, ' ').trim() + ' ';
function fingerOf(name) {
  const n = lower(name);
  if (/\bfinger(\d)\d?\b/.test(n)) { const d = +/\bfinger(\d)\d?\b/.exec(n)[1]; return ['thumb', 'index', 'middle', 'ring', 'pinky'][d] || null; }
  for (const [f, re] of NAMES) if (re.test(n)) return f;
  return null;
}
function sideOf(name) {
  const n = lower(name);
  if (/(^| )(l|left)( |\d)/.test(n) || / (l|left) $/.test(n) || /^l /.test(n)) return 'left';
  if (/(^| )(r|right)( |\d)/.test(n) || / (r|right) $/.test(n) || /^r /.test(n)) return 'right';
  return null;
}

/** { left: { hand, fingers: { thumb: [bone, ...], index: [...] } }, right: ... } from the bone list (null for a side with no fingers). */
export function findHands(bones) {
  const isFinger = bones.map((b) => !!fingerOf(b.n) && !/\b(hand|wrist|arm|forearm)\b/.test(lower(b.n)) && !/\b(helper|twist|roll|ik|weapon\w*|prop|kf|killy|meta|end|attach\w*|target)\b/.test(lower(b.n)));
  const out = { left: null, right: null };
  bones.forEach((b, i) => {
    if (!isFinger[i]) return;
    const f = fingerOf(b.n), p = b.p;
    if (p >= 0 && isFinger[p] && fingerOf(bones[p].n) === f) return; // not the base of its finger
    const side = sideOf(b.n);
    if (!side || p < 0) return;
    let hand = p; // a metacarpal joint between the finger and the hand belongs to the hand
    while (hand >= 0 && /\bmeta\w*\b/.test(lower(bones[hand].n)) && bones[hand].p >= 0) hand = bones[hand].p;
    const chain = [i];
    for (;;) {
      const next = bones.findIndex((c, j) => c.p === chain[chain.length - 1] && isFinger[j] && fingerOf(c.n) === f);
      if (next < 0 || chain.length >= 3) break;
      chain.push(next);
    }
    const h = (out[side] ||= { hand, fingers: {} });
    if (h.hand === hand && !h.fingers[f]) h.fingers[f] = chain;
  });
  for (const s of ['left', 'right']) if (out[s] && Object.keys(out[s].fingers).length < 4) out[s] = null;
  return out;
}

/* ------------------------------------------------------------ geometry (small vector helpers) */

const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const add = (a, b) => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const mul = (a, k) => [a[0] * k, a[1] * k, a[2] * k];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const len = (a) => Math.hypot(a[0], a[1], a[2]);
const norm = (a) => { const l = len(a) || 1; return [a[0] / l, a[1] / l, a[2] / l]; };
/** v rotated by the inverse of quaternion q ([x,y,z,w]). */
function unrotate(q, v) {
  const [x, y, z, w] = [-q[0], -q[1], -q[2], q[3]];
  const t = mul(cross([x, y, z], v), 2);
  return add(add(v, mul(t, w)), cross([x, y, z], t));
}
const axisAngle = (a, ang) => { const s = Math.sin(ang / 2); return [a[0] * s, a[1] * s, a[2] * s, Math.cos(ang / 2)]; };
const qmul = (a, b) => [
  a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
  a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
  a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
  a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
];

/** The bend of every joint of one hand, from the pose in `bones`: [{ bone, axis (bone-local), now (current bend, rad), finger, k }]. */
function measureHand(bones, h) {
  const pos = (i) => bones[i].pos;
  const base = (f) => h.fingers[f]?.[0];
  const flats = ['index', 'middle', 'ring', 'pinky'].filter((f) => base(f) != null);
  // the way along the hand and across it, and the palm's normal (the sign is settled below)
  const along = norm(flats.map((f) => sub(pos(base(f)), pos(h.hand))).reduce(add, [0, 0, 0]));
  const across = norm(sub(pos(base(flats[flats.length - 1])), pos(base(flats[0]))));
  const n = norm(cross(along, across));
  // segment directions per finger: bone k -> bone k+1 (the last one keeps the one before it)
  const dirs = {};
  for (const f of Object.keys(h.fingers)) {
    const c = h.fingers[f], d = [];
    for (let k = 0; k < c.length; k++) d.push(k + 1 < c.length ? norm(sub(pos(c[k + 1]), pos(c[k]))) : d[k - 1] || along);
    dirs[f] = d;
  }
  // which side is the palm: the way the fingers rest-curl, else the side that faces the body / the ground
  let curl = 0;
  for (const f of flats) { const d = dirs[f]; for (let k = 1; k < d.length; k++) curl += dot(sub(d[k], d[k - 1]), n); }
  let sign;
  if (Math.abs(curl) > 0.02) sign = curl > 0 ? 1 : -1;
  else {
    const centre = pos(h.hand)[0] > 0 ? [-1, 0, 0] : [1, 0, 0]; // the character is about the origin's vertical axis
    sign = dot(n, norm(add(centre, [0, -1, 0]))) >= 0 ? 1 : -1;
  }
  const palm = mul(n, sign);
  const out = [];
  for (const f of Object.keys(h.fingers)) {
    const c = h.fingers[f], d = dirs[f];
    // the thumb closes toward the little finger as well as toward the palm
    const P = f === 'thumb' ? norm(add(mul(palm, 0.6), mul(norm(sub(pos(base('pinky') ?? base(flats[flats.length - 1])), pos(base('thumb')))), 0.4))) : palm;
    for (let k = 0; k < c.length; k++) {
      const prev = k === 0 ? along : d[k - 1];
      // the bend axis: d x P bends d toward P; project P off d first so the two are square
      const Pk = norm(sub(P, mul(d[k], dot(P, d[k]))));
      const ax = norm(cross(d[k], Pk));
      // signed angle from the previous segment to this one about ax
      const pp = norm(sub(prev, mul(ax, dot(prev, ax))));
      const dd = norm(sub(d[k], mul(ax, dot(d[k], ax))));
      const now = Math.atan2(dot(cross(pp, dd), ax), dot(pp, dd));
      out.push({ bone: c[k], axis: unrotate(bones[c[k]].q, ax), now, finger: f, k });
    }
  }
  return out;
}

/* ------------------------------------------------------------ applying */

const sidesOf = (side) => (side === 'left' ? ['left'] : side === 'right' ? ['right'] : ['left', 'right']);
const listBones = () => JSON.parse(ctx.engine.boneList());

/** The finger tweaks of a preset for the sides asked, plus which tweak keys belong to those fingers. */
function build(id, side) {
  const preset = PRESETS.find((p) => p.id === id);
  const found = findHands(listBones());
  const keys = [];
  for (const s of sidesOf(side)) if (found[s]) for (const c of Object.values(found[s].fingers)) keys.push(...c.map(String));
  return { preset, found, keys };
}

function tweaksFor(id, side = 'both') {
  const e = ctx.engine;
  const { preset, found, keys } = build(id, side);
  if (!preset) return {};
  // measure with the fingers' own tweaks off, so "where the animation has them" is what is measured
  const all = JSON.parse(e.tweaks());
  const kept = Object.fromEntries(Object.entries(all).filter(([k]) => !keys.includes(k)));
  if (keys.some((k) => k in all)) e.setTweaks(JSON.stringify(kept));
  const bones = listBones();
  const out = {};
  for (const s of sidesOf(side)) {
    if (!found[s]) continue;
    for (const j of measureHand(bones, found[s])) {
      const want = preset.bend[j.finger]?.[j.k] ?? 0;
      const turn = want - j.now;
      if (Math.abs(turn) > 1e-4) out[j.bone] = axisAngle(norm(j.axis), turn);
    }
  }
  if (keys.some((k) => k in all)) e.setTweaks(JSON.stringify(all)); // put them back; apply() sets the new ones
  return out;
}

function afterChange() {
  ctx.engine.invalidate();
  ctx.emit('pose');
  ctx.recordHistory?.();
  ctx.generateStripSoon?.();
  ctx.touchPreviews?.();
  ctx.overlayDirty = true;
  ui.refreshAll();
}

function apply(id, side = 'both') {
  const e = ctx.engine;
  if (!e || !S.loaded || !available()) return false;
  const { keys } = build(id, side);
  const turns = tweaksFor(id, side);
  const all = JSON.parse(e.tweaks());
  for (const k of keys) delete all[k];
  for (const [b, q] of Object.entries(turns)) all[b] = q;
  e.setTweaks(JSON.stringify(all));
  for (const s of sidesOf(side)) S.look.hands[s] = id;
  afterChange();
  return true;
}

function clear(side = 'both') {
  const e = ctx.engine;
  if (!e || !S.loaded) return false;
  const { keys } = build('open', side);
  const all = JSON.parse(e.tweaks());
  for (const k of keys) delete all[k];
  e.setTweaks(JSON.stringify(all));
  for (const s of sidesOf(side)) S.look.hands[s] = null;
  afterChange();
  return true;
}

let known = { for: null, ok: false };
function available() {
  const key = S.loaded ? S.modelId + '|' + S.root : null;
  if (known.for !== key) known = { for: key, ok: !!key && (() => { const f = findHands(listBones()); return !!(f.left || f.right); })() };
  return known.ok;
}

ctx.hands = {
  presets: PRESETS.map(({ id, label }) => ({ id, label })),
  available, apply, clear, tweaksFor,
  current: () => ({ ...S.look.hands }),
};
