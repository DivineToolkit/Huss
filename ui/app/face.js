// Face expressions on top of the playing animation (engine blend shapes). ZZZ models carry 42 `Fac_*` shapes; other
// games' models have none, and then the list is empty.
//
//   ctx.face.available()          true when the open model has blend shapes
//   ctx.face.list()               [{ id, label }] the presets this model can show ('animation' first)
//   ctx.face.set(id)              'animation' (the clip's own face) | 'neutral' | 'smile' | ... one undo step
//   ctx.face.current()            the active id or null
//   ctx.face.shapes()             every blend shape name of the model
//   ctx.face.setWeights(map)      raw { shape: weight } (replaces the clip on those shapes; keeps the preset id null)
//   ctx.face.weights()            the overrides now in force
import { ctx } from './core.js';
import * as ui from './ui.js';

const S = ctx.state;

/** weights per ZZZ face shape (0..1). Every other face shape is set to 0 so the preset reads the same on any clip. */
export const EXPRESSIONS = [
  { id: 'neutral', label: 'Neutral', w: {} },
  { id: 'smile', label: 'Smile', w: { Fac_Mth_Up: 1, Fac_Mth_Laugh: 0.12, Fac_Eye_LowEyeUP: 0.3, Fac_Ebr_Relax: 0.4 } },
  { id: 'happy', label: 'Happy', w: { Fac_Mth_Up: 0.9, Fac_Mth_Laugh: 0.35, Fac_Eye_LowEyeUP: 0.55, Fac_Ebr_Up: 0.25 } },
  { id: 'beaming', label: 'Beaming', w: { Fac_Mth_Laugh2: 1, Fac_Mth_Up: 0.6, Fac_Eye_LowEyeUP: 0.9, Fac_Eye_HalfClose: 0.35, Fac_Ebr_Up: 0.45 } },
  { id: 'angry', label: 'Angry', w: { Fac_Ebr_Angry: 1, Fac_Eye_Angry: 1, Fac_Mth_Down: 0.6 } },
  { id: 'sad', label: 'Sad', w: { Fac_Ebr_Sad: 1, Fac_Eye_Sad: 1, Fac_Mth_Down: 0.7 } },
  { id: 'surprised', label: 'Surprised', w: { Fac_Ebr_Up: 1, Fac_Eye_Open_L: 1, Fac_Eye_R_Open: 1, Fac_Mth_Oo: 0.75, Fac_Mth_Aa1: 0.35 } },
  { id: 'serious', label: 'Serious', w: { Fac_Ebr_Down: 0.8, Fac_Eye_Solemn: 1, Fac_Mth_Down: 0.25 } },
  { id: 'closed', label: 'Eyes closed', w: { Fac_Eye_Close: 1, Fac_Ebr_Relax: 0.5 } },
  { id: 'wink', label: 'Wink', w: { Fac_Eye_L_Wink: 1, Fac_Mth_Up: 0.6, Fac_Ebr_Relax: 0.3 } },
];

let names = { for: null, list: [] };
/** The model's blend shape names (read once per model). */
const shapes = () => {
  const key = S.loaded ? S.modelId + '|' + S.root : null;
  if (names.for !== key) names = { for: key, list: key ? ctx.engine.morphNames() : [] };
  return names.list;
};

function weightsFor(ex) {
  const w = {};
  for (const n of shapes()) w[n] = 0;
  for (const [n, k] of Object.entries(ex.w)) if (n in w) w[n] = k;
  return w;
}

/** Presets whose shapes the model has (a model with other shape names shows only what it can). */
function list() {
  if (!shapes().length) return [];
  const have = new Set(shapes());
  const ok = EXPRESSIONS.filter((x) => x.id === 'neutral' || Object.keys(x.w).every((n) => have.has(n)));
  return [{ id: 'animation', label: 'Animation' }, ...ok.map(({ id, label }) => ({ id, label }))];
}

function set(id) {
  const e = ctx.engine;
  if (!e || !S.loaded || !shapes().length) return false;
  if (id === 'animation' || id == null) { e.clearMorphs(); S.look.expression = null; }
  else {
    const ex = EXPRESSIONS.find((x) => x.id === id);
    if (!ex) return false;
    e.setMorphs(JSON.stringify(weightsFor(ex)));
    S.look.expression = id;
  }
  afterChange();
  return true;
}

function setWeights(map) {
  const e = ctx.engine;
  if (!e || !S.loaded) return false;
  e.setMorphs(JSON.stringify(map || {}));
  S.look.expression = null;
  afterChange();
  return true;
}

function afterChange() {
  e_invalidate();
  ctx.emit('pose');
  ctx.recordHistory?.();
  ctx.generateStripSoon?.();
  ctx.touchPreviews?.();
  ui.refreshAll();
}
const e_invalidate = () => ctx.engine?.invalidate();

ctx.face = {
  available: () => shapes().length > 0,
  list, set, setWeights,
  current: () => S.look.expression,
  shapes: () => shapes().slice(),
  weights: () => JSON.parse(ctx.engine?.morphs?.() || '{}'),
  presets: EXPRESSIONS,
};
