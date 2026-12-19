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

let grid, search, head, empty;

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
    a.star = ui.el('span', { class: 'star', title: 'One of the best', hidden: true }, [icon('star', 12)]);
    a.len = ui.el('small', { text: a.duration.toFixed(1) + ' s' });
    a.tile = ui.el('button', { class: 'tile', type: 'button', title: prettyName(a.name) + '\n' + a.name, onclick: () => selectAnimation(i) }, [
      ui.el('span', { class: 'img' }, [canvas]),
      ui.el('span', { class: 'n' }, [a.star, ui.el('span', { text: prettyName(a.name) }), a.len]),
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
  S.clips.forEach((a, i) => { if (grid.children[i] !== a.tile) grid.insertBefore(a.tile, grid.children[i] || null); });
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

/** Fills the tiles one by one with a small render of each animation's key pose (best frame). */
export async function generatePoseThumbs() {
  const token = ++S.thumbToken;
  let slice = performance.now();
  for (const a of S.clips) {
    while (S.exporting) await nextFrame();
    if (token !== S.thumbToken) return;
    const pic = await Promise.resolve().then(() => ctx.engine.renderPoseThumb(a.index, POSE_W, POSE_H, 4)).catch((e) => { console.warn(e); return null; });
    if (token !== S.thumbToken) return;
    if (pic) { a.best = pic.time; a.strain = pic.strain; putPixels(a.ctx, pic); }
    if (performance.now() - slice > 14) { await nextFrame(); slice = performance.now(); }
  }
  rankPoses();
  ctx.syncTimeline();
  ctx.touchPreviews?.();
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
