// 1.2.7 settings.js on the Tauri settings store: defaults and preset tables come from the engine (huss-core
// tables.json, verbatim), the rules (merge, looks, presets, per-skin copies) are the same as 1.2.7's.
//
// Stored keys (settings_store.rs): `settings.v3` (everything), `skin.<fnv1a36(root)>` (that skin's look, light,
// finish, camera, dof, model and video minus the shared file options), `lastFolder`, `recent`, `theme`.

export let TABLES = null; // { defaults, looks, lighting, highlights, effects, angles }
export let DEFAULTS = null;
export const settings = {};

export function clone(v) { return JSON.parse(JSON.stringify(v)); }

/** Recursively copy known keys from src into dst (dst keeps its shape and types). */
export function merge(dst, src) {
  if (!src || typeof src !== 'object') return dst;
  for (const k of Object.keys(dst)) {
    if (!(k in src)) continue;
    if (dst[k] && typeof dst[k] === 'object') merge(dst[k], src[k]);
    else if (typeof src[k] === typeof dst[k]) dst[k] = src[k];
  }
  return dst;
}

const LOOK_GROUPS = ['light', 'highlights', 'grade', 'fx'];
/** A look replaces lighting, highlights, colour and finish; pose, camera and export stay. */
export function applyLook(s, name) {
  for (const g of LOOK_GROUPS) { merge(s[g], clone(DEFAULTS[g])); merge(s[g], TABLES.looks[name]?.[g]); }
}
export function isLook(s, name) {
  return LOOK_GROUPS.every((g) => {
    const want = { ...DEFAULTS[g], ...(TABLES.looks[name]?.[g] || {}) };
    return Object.keys(want).every((k) => s[g][k] === want[k]);
  });
}
/** Presets of a single group only touch the keys they name. */
export function applyPreset(group, preset) { Object.assign(group, clone(preset)); }
export function isPreset(group, preset) { return Object.keys(preset).every((k) => group[k] === preset[k]); }

/** A Video scene that copies a game's look (Deadlock's Storage street) sets the colour only while Video mode is up
 *  (scene.js): `scene` is its colour, `before` the user's own, which is what gets saved. */
export const sceneGrade = { before: null, scene: null };
// Huss 2.0.0 and 2.0.1 saved the scene's colour as the user's own, so Picture mode came up brighter next time
const OLD_SCENE_GRADE = { tone: 'deadlock', exposure: 0.25, contrast: 1, saturation: 1, temperature: 0, tint: 0, split: 0 };
function undoOldSceneGrade(g) {
  if (g && Object.entries(OLD_SCENE_GRADE).every(([k, x]) => g[k] === x)) merge(g, clone(DEFAULTS.grade));
}

let invoke = null;
export async function initSettings(tables, inv) {
  TABLES = tables;
  DEFAULTS = tables.defaults;
  invoke = inv;
  Object.assign(settings, clone(DEFAULTS));
  try { merge(settings, await invoke('settings_get', { key: 'settings.v3' })); } catch (e) { console.warn('settings', e); }
  undoOldSceneGrade(settings.grade);
  return settings;
}

export async function getKey(key) { try { return await invoke('settings_get', { key }); } catch { return null; } }
export function setKey(key, value) { return invoke('settings_set', { key, value }).catch((e) => console.warn('settings_set', key, e)); }

/* per skin (settings.js useSkinSettings / skinPart) */
const SKIN_GROUPS = ['light', 'highlights', 'toon', 'grade', 'fx', 'camera', 'dof', 'model'];
const SHARED_VIDEO = ['size', 'fps', 'quality', 'format', 'mapDetail', 'gameDir'];
/** app/persist.js plugs in here: save() gives the pose block stored with the skin, `saved` is what the last opened skin had. */
export const poseHook = { save: null, saved: null, keep: null, hold: false };
function skinPart(s) {
  const part = { saved: Date.now() };
  // while a model loads there is no pose to save: what the skin had stays
  const pose = poseHook.save?.() || poseHook.keep;
  if (pose) part.pose = poseHook.keep = pose;
  if (viewsHook.list.length) part.views = viewsHook.list;
  for (const g of SKIN_GROUPS) part[g] = s[g];
  part.video = Object.fromEntries(Object.entries(s.video).filter(([k]) => !SHARED_VIDEO.includes(k)));
  return part;
}
/** Saved camera views of the open skin (app/view.js): kept in the skin's own store as `views`. */
export const viewsHook = { list: [] };
let skinKey = '', saveTimer = 0, pending = null;
function writeNow() {
  clearTimeout(saveTimer);
  if (!pending) return;
  const { s, key } = pending;
  pending = null;
  setKey('settings.v3', s);
  if (key) setKey(key, skinPart(s));
}
/** Saves 400 ms after the last change (the skin it belongs to is fixed now). */
export function saveSettings(s = settings) {
  const c = clone(s);
  if (sceneGrade.before) c.grade = clone(sceneGrade.before);
  pending = { s: c, key: skinKey };
  clearTimeout(saveTimer);
  saveTimer = setTimeout(writeNow, 400);
}
export function flushSettings() { writeNow(); return invoke?.('settings_flush').catch(() => {}); }
/** A skin was opened: the pending save goes to the last one, then this one's settings come back (true when it had any). */
export async function useSkinSettings(s, root) {
  writeNow();
  poseHook.saved = poseHook.keep = null;
  viewsHook.list = [];
  skinKey = root ? await invoke('settings_skin_key', { root }).catch(() => '') : '';
  if (!skinKey) return false;
  const saved = await getKey(skinKey);
  poseHook.saved = poseHook.keep = saved?.pose || null; // old saves have none: the skin opens on its usual first pose
  if (!saved) return false;
  if (Array.isArray(saved.views)) viewsHook.list = saved.views;
  for (const g of SKIN_GROUPS) if (saved[g]) merge(s[g], saved[g]);
  undoOldSceneGrade(s.grade);
  // a scene's colour is up: this skin's own colour waits behind it
  if (sceneGrade.before && saved.grade) { sceneGrade.before = clone(s.grade); Object.assign(s.grade, sceneGrade.scene); }
  if (saved.video) {
    const v = { ...saved.video };
    for (const k of SHARED_VIDEO) delete v[k];
    merge(s.video, v);
    for (const k of ['introPlace', 'outroPlace']) if (k in v) s.video[k] = v[k] ? clone(v[k]) : null;
  }
  return true;
}
window.addEventListener('pagehide', () => { flushSettings(); });
