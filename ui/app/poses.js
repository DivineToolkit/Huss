// Poses: the animation list as tiles (search, filters, Best ranking, small renders of each key pose), picking an
// animation, and the pose sliders (app.js buildPoseTiles, generatePoseThumbs, rankPoses, selectAnimation, pushAdjust).
import { ctx, $, nextFrame, prettyName, putPixels } from './core.js';
import * as ui from './ui.js';
import { searchBox } from './widgets.js';
import { icon } from './icons.js';

const S = ctx.state;
const POSE_W = 176, POSE_H = 208;
// Huss 2.0 keeps idle animations only (the engine drops the rest). The list always shows all of them (the user
// asked for no filter); the star marks the best ones.

let grid, search, head, empty, partHead;

/** Builds the Pose list pane (left). */
export function buildPoseList(host) {
  search = ui.el('input', { id: 'pose-search', type: 'text', placeholder: 'Search poses', spellcheck: 'false' });
  search.addEventListener('input', () => filterPoseTiles());
  search.addEventListener('keydown', (e) => { if (e.key === 'Escape') { search.value = ''; filterPoseTiles(); search.blur(); } e.stopPropagation(); });
  const find = ui.el('div', { class: 'find' }, [searchBox(search)]);
  host.append(find);
  head = ui.el('div', { class: 'count' }, [ui.el('b'), ui.el('span')]);
  host.append(head);
  grid = ui.el('div', { id: 'pose-grid', class: 'tiles' });
  partHead = ui.el('div', { class: 'tiles-sub', hidden: true }, [
    ui.el('b', { text: 'Partial animations' }),
    ui.el('span', { text: 'Layers such as aiming and shooting that move only part of the body, so on their own they look broken.' }),
  ]);
  empty = ui.el('div', { class: 'note', text: 'Open a skin to see its poses.' });
  host.append(grid, empty);
  ui.onRefresh(updateHead);
}

function updateHead() {
  if (!head) return;
  const kind = S.mode === 'video' ? 'animations' : 'poses';
  head.firstChild.textContent = kind[0].toUpperCase() + kind.slice(1);
  // the count; while searching it says how many match
  const shown = S.poseShown ?? S.clips.length;
  head.lastChild.textContent = !S.clips.length ? '' : shown < S.clips.length ? `${shown} of ${S.clips.length}` : String(S.clips.length);
  search.placeholder = 'Search ' + kind;
  if (!S.loaded) empty.textContent = `Open a skin to see its ${kind}.`;
}

/** New clips on the model: one tile each. */
export function buildPoseTiles() {
  grid.replaceChildren();
  S.clips.forEach((a, i) => {
    const canvas = ui.el('canvas', { width: POSE_W, height: POSE_H });
    a.index = i;
    a.ctx = canvas.getContext('2d');
    // the star and the length sit on the picture's bottom corners, so the whole name has the row (two lines at most)
    a.star = ui.el('span', { class: 'star', title: 'One of the best', hidden: true }, [icon('star', 12)]);
    a.len = ui.el('small', { class: 'dur', text: a.duration.toFixed(1) + ' s' });
    a.tile = ui.el('button', { class: 'tile', type: 'button', title: prettyName(a.name) + '\n' + a.name, onclick: () => selectAnimation(i) }, [
      ui.el('span', { class: 'img' }, [canvas, a.star, a.len]),
      ui.el('span', { class: 'n' }, [ui.el('span', { text: prettyName(a.name) })]),
    ]);
    grid.append(a.tile);
  });
  filterPoseTiles();
}

export function filterPoseTiles() {
  if (!grid) return;
  const q = search.value.trim().toLowerCase();
  let shown = 0;
  for (const a of S.clips) {
    const ok = (!q || a.name.toLowerCase().includes(q.replace(/\s+/g, '_')) || prettyName(a.name).toLowerCase().includes(q));
    a.tile.hidden = !ok;
    a.shown = ok;
    if (ok) shown++;
  }
  // the full poses first, then the partial ones under their own heading (only while any of them shows)
  const order = [...S.clips.filter((a) => !a.partial), ...S.clips.filter((a) => a.partial)];
  const firstPartial = order.findIndex((a) => a.partial);
  partHead.hidden = firstPartial < 0 || !order.some((a) => a.partial && a.shown);
  const want = order.map((a) => a.tile);
  if (firstPartial >= 0) want.splice(firstPartial, 0, partHead);
  want.forEach((n, i) => { if (grid.children[i] !== n) grid.insertBefore(n, grid.children[i] || null); });
  S.poseShown = shown;
  updateHead();
  empty.hidden = shown > 0;
  empty.textContent = S.clips.length ? `No ${S.mode === 'video' ? 'animation' : 'pose'} matches this search.` : 'This model has no animations, so it stays in its rest pose.';
}
ctx.filterPoseTiles = filterPoseTiles;

/** Shows animation `index` (-1 = rest pose) at `time` (default: its best frame, else the middle). */
export function selectAnimation(index, time = null) {
  if (!S.loaded) return;
  S.playing = false;
  const a = S.clips[index];
  if (!a) { S.clipIndex = -1; S.time = 0; ctx.engine.setClip(-1, 0); }
  else {
    S.clipIndex = index;
    S.time = Math.min(Math.max(time ?? a.best ?? a.duration / 2, 0), a.duration);
    ctx.engine.setClip(index, S.time);
  }
  for (const c of S.clips) c.tile?.classList.toggle('on', c.index === S.clipIndex);
  ctx.syncTimeline(true);
  ctx.emit('pose');
  ctx.touchPreviews?.();
}
ctx.selectAnimation = selectAnimation;

/** Marks the poses that strain the skin least; they become the "Best" set. */
export function rankPoses() {
  const ranks = ctx.engine.rankPoses();
  S.clips.forEach((a, i) => { const r = ranks[i]; a.rank = r?.rank; a.top = !!r?.top; if (a.star) a.star.hidden = !a.top; });
  S.posesRanked = ranks.some(Boolean);
  filterPoseTiles();
  ui.refreshAll();
}

/** Fills the tiles one by one with a small render of each animation's key pose (best frame), each fitted to
 *  its tile around what is drawn: whole, centred, the same margin on every pose.
 *  The engine frames a tile on the pose's joints. A tile the character runs off (a pose whose joints fold up
 *  small, so the view zooms into the mesh) is drawn again from a wide view and fitted around what is actually
 *  drawn, so it sits whole and centred. Poses that both run off their tile and strain far more than the rest
 *  are aim and shoot layers that only move part of the body (Deadlock has many): they go to the end of the list
 *  under their own heading. */
export async function generatePoseThumbs() {
  const token = ++S.thumbToken;
  let slice = performance.now();
  for (const a of S.clips) { a.cut = false; a.partial = false; }
  for (const a of S.clips) {
    while (S.exporting) await nextFrame();
    if (token !== S.thumbToken) return;
    // twice the tile's size: the engine leaves room around the pose, the fit below crops that back off
    const pic = await Promise.resolve().then(() => ctx.engine.renderPoseThumb(a.index, POSE_W * 2, POSE_H * 2, 3)).catch((e) => { console.warn(e); return null; });
    if (token !== S.thumbToken) return;
    if (pic) {
      a.best = pic.time; a.strain = pic.strain;
      a.cut = isCut(pic);
      const big = a.cut ? await renderWide(a) : null;
      if (token !== S.thumbToken) return;
      fitInto(a.ctx, big || pic);
    }
    a.tile.classList.add('drawn');
    if (performance.now() - slice > 14) { await nextFrame(); slice = performance.now(); }
  }
  markPartial();
  rankPoses();
  ctx.syncTimeline();
  ctx.touchPreviews?.();
}

/** Partial animations: their tile ran off and they strain well over twice as much as the typical pose. */
function markPartial() {
  const strains = S.clips.map((a) => a.strain).filter((x) => Number.isFinite(x)).sort((x, y) => x - y);
  if (strains.length < 4) return;
  const mid = strains[Math.floor(strains.length / 2)];
  for (const a of S.clips) a.partial = !!a.cut && a.strain > mid * 2.5;
  // nothing to set apart when (nearly) every pose looks this way: then they are simply this model's poses
  if (S.clips.filter((a) => !a.partial).length < 3) for (const a of S.clips) a.partial = false;
}

/** The box around the drawn pixels of a render (alpha over a small threshold). */
function alphaBox(pic) {
  const { pixels: d, width, height } = pic;
  let x0 = width, y0 = height, x1 = -1, y1 = -1;
  for (let y = 0; y < height; y++) {
    const row = y * width * 4;
    for (let x = 0; x < width; x++) {
      if (d[row + x * 4 + 3] > 24) { if (x < x0) x0 = x; if (x > x1) x1 = x; if (y < y0) y0 = y; if (y > y1) y1 = y; }
    }
  }
  return x1 < 0 ? null : { x: x0, y: y0, w: x1 - x0 + 1, h: y1 - y0 + 1 };
}

/** A tile the character runs off: drawn pixels touch three or more of its edges, or fill nearly all of it. */
function isCut(pic) {
  const b = alphaBox(pic);
  if (!b) return false;
  const edges = (b.x <= 1) + (b.y <= 1) + (b.x + b.w >= pic.width - 1) + (b.y + b.h >= pic.height - 1);
  return edges >= 3 || (b.w * b.h) / (pic.width * pic.height) > 0.85;
}

const WIDE = 512;
/** Clip `a` at its best frame in the filmstrip's wide view (2.8 body heights tall); the pose on screen comes back. */
async function renderWide(a) {
  const keep = [S.clipIndex, S.time];
  let p = null;
  try {
    ctx.engine.setClip(a.index, a.best ?? a.duration / 2);
    p = ctx.engine.renderStripFrame(a.best ?? a.duration / 2, WIDE, WIDE, 3);
  } catch (e) { console.warn(e); }
  finally { try { ctx.engine.setClip(keep[0], keep[1]); } catch { /* the model went away */ } }
  return p ? await Promise.resolve(p).catch(() => null) : null;
}

/** Draws the drawn part of `pic` into the tile: whole, centred, with the same margin on every pose. */
let fitSrc = null;
function fitInto(g, pic) {
  const box = alphaBox(pic);
  const W = g.canvas.width, H = g.canvas.height;
  g.clearRect(0, 0, W, H);
  if (!box) return;
  if (!fitSrc || fitSrc.width !== pic.width || fitSrc.height !== pic.height) fitSrc = ui.el('canvas', { width: pic.width, height: pic.height });
  putPixels(fitSrc.getContext('2d'), pic);
  const pad = 0.08; // of the tile, on every side
  const k = Math.min((W * (1 - pad * 2)) / box.w, (H * (1 - pad * 2)) / box.h);
  const dw = box.w * k, dh = box.h * k;
  g.imageSmoothingQuality = 'high';
  g.drawImage(fitSrc, box.x, box.y, box.w, box.h, (W - dw) / 2, (H - dh) / 2, dw, dh);
}
ctx.generatePoseThumbs = generatePoseThumbs;
S.thumbToken = 0;

/* ------------------------------------------------------------ the pose sliders */

/** Push the panel's pose sliders (degrees) onto the character. */
export function pushAdjust() {
  if (!S.loaded) return;
  ctx.engine.setAdjust(S.adjust);
  ctx.emit('pose');
  ctx.recordHistory();
  ctx.generateStripSoon();
  ctx.touchPreviews?.();
}
ctx.pushAdjust = pushAdjust;

/** Back to the plain library pose: clears the sliders and every hand-edited joint. */
export function resetCustomPose() {
  for (const k of Object.keys(S.adjust)) S.adjust[k] = 0;
  if (S.loaded) { ctx.engine.clearTweak(-1); if (S.selectedBone >= 0) ctx.engine.beginTweak(S.selectedBone); }
  ui.refreshAll();
  pushAdjust();
}

export function lookAtCamera() {
  const aim = S.loaded ? ctx.engine.faceCamera() : null;
  if (!aim) { ctx.toast('This model has no head joint to turn.'); return; }
  S.adjust.headTurn = aim.headTurn;
  S.adjust.headUp = aim.headUp;
  ui.refreshAll();
  pushAdjust();
}
