// Layers: the model's parts, grouped by what they are (Head, Hair, Face, Torso, Arms, Legs, Weapon, Other).
// Each group has a collapsible header with its own eye and a count; each part has an eye, "Show only this" (click again
// to bring the others back) and, when its row is opened, how it is drawn (Solid / Cut-out / Blend).
// Rows are built when a group is first opened, so a model with many parts stays quick; every change repaints
// the existing rows instead of rebuilding them.
import { ctx } from './core.js';
import * as ui from './ui.js';
import { icon } from './icons.js';

const S = ctx.state;

export const GROUPS = ['Head', 'Hair', 'Face', 'Torso', 'Arms', 'Legs', 'Weapon', 'Other'];
// first match wins, so the specific names (weapon, hair, face) are tried before the broad ones (body, top)
const RULES = [
  ['Weapon', /weapon|sword|blade|gun|rifle|pistol|bow\b|axe|spear|staff|wand|shield|katana|dagger|knife|cannon|hammer|scythe|lance|whip|tool|epee|grimoire|tome|book|orb\b|lantern/],
  ['Face', /face|visage|yeux|oeil|eye|brow|lash|mouth|teeth|tooth|tongue|\blips?\b|lipstick|cheek|pupil|iris|nose|blush|fang/],
  ['Hair', /hair|cheveux|ponytail|pony|bangs?|fringe|braid|twin|bun\b|wig|sidelock|ahoge/],
  ['Head', /head|hat|helmet|cap\b|crown|horn|\bears?\b|earring|mask|hood|ribbon|bow(?!l)|glasses|goggle|halo|headband|headphone|tiara|antler|veil|neck|collar|scarf/],
  ['Arms', /\barms?\b|forearm|upperarm|hand|glove|sleeve|shoulder|wrist|finger|bracer|gauntlet|elbow|cuff|pauldron/],
  ['Legs', /leg|foot|feet|boot|shoe|sock|stocking|skirt|thigh|knee|pant|short|tights|sandal|calf|heel|trouser|greave|kilt|hip|lower/],
  ['Torso', /body|corps|torso|chest|top|coat|jacket|vest|shirt|dress|cloth|belt|waist|back|bra\b|cape|cloak|tie\b|upper|armou?r|suit|skin|outfit|uniform|robe|bust|breast|tail|wing|bag|pack|strap|jewel|accessor|tassel/],
];
export function groupOf(name) {
  const n = String(name || '').toLowerCase().replace(/[_\-.]+/g, ' ');
  for (const [g, re] of RULES) if (re.test(n)) return g;
  return 'Other';
}

const open = new Set();      // group names the user opened (kept between models)
const openRows = new Set();  // part indexes whose "drawn as" row is open (cleared per model)
let iso = null;              // { i, prev: [visible...] } while one part is isolated

const MODES = [['opaque', 'Solid'], ['cutout', 'Cut-out'], ['blend', 'Blend']];
const modeLabel = (m) => (MODES.find((x) => x[0] === m) || MODES[0])[1];

function setShown(list, shown) {
  for (const i of list) { S.parts[i].visible = shown; ctx.engine.setPartShown(i, shown); }
}
function changed() { sync(); ctx.emit('pose'); ctx.touchPreviews?.(); }

let api = null; // the repaint of whatever is on screen

/** Shows every part again. */
export function showAll() {
  if (!S.parts.length) return;
  setShown(S.parts.map((_, i) => i), true);
  iso = null;
  changed();
}
/** Show only part i; again on the same part brings the earlier choice back. */
export function isolate(i) {
  if (iso && iso.i === i) {
    S.parts.forEach((p, k) => { p.visible = !!iso.prev[k]; ctx.engine.setPartShown(k, p.visible); });
    iso = null;
  } else {
    if (!iso) iso = { i, prev: S.parts.map((p) => p.visible) };
    iso.i = i;
    S.parts.forEach((p, k) => { p.visible = k === i; ctx.engine.setPartShown(k, p.visible); });
  }
  changed();
}
/** Hide or show one part (the right-click menu uses it). */
export function showPart(i, shown) {
  if (!S.parts[i]) return;
  iso = null;
  setShown([i], shown);
  changed();
}
export const hiddenCount = () => S.parts.filter((p) => !p.visible).length;

function sync() { api?.(); }

export function buildLayers(wrap) {
  wrap.replaceChildren();
  api = null;
  iso = null;
  openRows.clear();
  if (!S.parts.length) return;

  const byGroup = new Map(GROUPS.map((g) => [g, []]));
  S.parts.forEach((p, i) => byGroup.get(groupOf(p.name)).push(i));

  /* heading: Layers, how many are hidden, Show all */
  const head = ui.el('h4', { class: 'lay-title' });
  const badge = ui.el('span', { class: 'lay-badge', hidden: true });
  const showBtn = ui.el('button', { type: 'button', class: 'lay-all', text: 'Show all', title: 'Shows every part again', onclick: showAll });
  head.append(ui.el('span', { text: 'Layers' }), ui.el('span', { class: 'lay-tools' }, [badge, showBtn]));
  wrap.append(head);

  const repaints = [];
  const eyeBtn = (title, onclick) => ui.el('button', { type: 'button', class: 'lay-btn lay-eye', title, 'aria-label': title, onclick: (e) => { e.stopPropagation(); onclick(); } });
  const setEye = (b, state) => { // state: 'on' | 'off' | 'mixed'
    const want = state === 'off' ? 'eye-off' : 'eye';
    if (b.dataset.i !== want) { b.dataset.i = want; b.replaceChildren(icon(want, 16)); }
    b.classList.toggle('mixed', state === 'mixed');
    b.classList.toggle('off', state === 'off');
  };

  for (const g of GROUPS) {
    const idx = byGroup.get(g);
    if (!idx.length) continue;
    const box = ui.el('div', { class: 'lay-group' });
    const chev = ui.el('span', { class: 'lay-chev' }, [icon('chevron-right', 16)]);
    const eye = eyeBtn(`Show or hide the ${g.toLowerCase()}`, () => {
      const any = idx.some((i) => S.parts[i].visible);
      iso = null;
      setShown(idx, !any);
      changed();
    });
    const header = ui.el('div', { class: 'ctl box lay-head', role: 'button', tabindex: '0', 'aria-expanded': 'false', title: `${g}: ${idx.length} ${idx.length === 1 ? 'part' : 'parts'}` },
      [chev, ui.el('span', { class: 'lbl', text: g }), ui.el('small', { class: 'lay-count', text: String(idx.length) }), eye]);
    const rows = ui.el('div', { class: 'lay-rows', hidden: true });
    box.append(header, rows);
    wrap.append(box);

    let built = false;
    const rowPaints = [];
    const build = () => {
      built = true;
      for (const i of idx) {
        const p = S.parts[i];
        const reye = eyeBtn('Show or hide this part', () => { iso = null; setShown([i], !p.visible); changed(); });
        const now = ctx.engine.partAlpha?.(i);
        if (now && p.cutoff == null) p.cutoff = now.cutoff;
        const mode = ui.el('small', { class: 'lay-mode' });
        const iBtn = ui.el('button', { type: 'button', class: 'lay-btn lay-iso', title: 'Show only this part (click again to bring the rest back)', 'aria-label': 'Show only ' + p.name, onclick: (e) => { e.stopPropagation(); isolate(i); } }, [icon('isolate', 16)]);
        const name = ui.el('span', { class: 'lbl', title: p.name }, [p.name, p.effect ? ui.el('small', { text: 'Effect' }) : null]);
        const row = ui.el('div', { class: 'ctl box lay-row', 'data-part': String(i), role: 'button', tabindex: '0', 'aria-expanded': 'false', title: 'Click for how it is drawn' }, [reye, name, mode, iBtn]);
        const segs = MODES.map(([v, t]) => ui.el('button', { type: 'button', 'data-v': v, text: t, onclick: () => {
          p.alpha = v;
          ctx.engine.setPartAlpha(i, v, v === 'cutout' ? p.cutoff ?? undefined : undefined);
          ctx.engine.invalidate(); ctx.touchPreviews?.(); sync();
        } }));
        const sub = ui.el('div', { class: 'ctl box lay-sub', hidden: true }, [ui.el('span', { class: 'lbl', text: 'Drawn as' }), ui.el('div', { class: 'lay-seg' }, segs)]);
        const toggleRow = () => { const o = sub.hidden; sub.hidden = !o; row.setAttribute('aria-expanded', String(o)); row.classList.toggle('open', o); o ? openRows.add(i) : openRows.delete(i); };
        row.addEventListener('click', toggleRow);
        row.addEventListener('keydown', (e) => { if ((e.key === 'Enter' || e.key === ' ') && e.target === row) { e.preventDefault(); toggleRow(); } });
        rows.append(row, sub);
        rowPaints.push(() => {
          const cur = p.alpha || ctx.engine.partAlpha?.(i)?.mode || 'opaque';
          setEye(reye, p.visible ? 'on' : 'off');
          row.classList.toggle('off', !p.visible);
          iBtn.classList.toggle('on', !!iso && iso.i === i);
          mode.textContent = cur === 'opaque' ? '' : modeLabel(cur);
          segs.forEach((b) => b.classList.toggle('on', b.dataset.v === cur));
        });
        rowPaints.at(-1)();
      }
    };
    const toggleGroup = () => {
      const o = rows.hidden;
      if (o && !built) build();
      rows.hidden = !o;
      header.setAttribute('aria-expanded', String(o));
      box.classList.toggle('open', o);
      o ? open.add(g) : open.delete(g);
    };
    header.addEventListener('click', toggleGroup);
    header.addEventListener('keydown', (e) => { if ((e.key === 'Enter' || e.key === ' ') && e.target === header) { e.preventDefault(); toggleGroup(); } });
    if (open.has(g)) toggleGroup();
    repaints.push(() => {
      const n = idx.filter((i) => S.parts[i].visible).length;
      setEye(eye, n === 0 ? 'off' : n < idx.length ? 'mixed' : 'on');
      header.classList.toggle('off', n === 0);
      if (built) for (const f of rowPaints) f();
    });
    repaints.at(-1)();
  }

  api = () => {
    for (const f of repaints) f();
    const h = hiddenCount();
    badge.hidden = showBtn.hidden = h === 0;
    badge.textContent = h + ' hidden';
  };
  api();
}
ctx.layers = { showAll, isolate, groupOf, hiddenCount };
