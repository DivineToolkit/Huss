// The Picture backdrop: what the character stands in front of in the preview (and the live frame).
//
//   ctx.backdrop.list()       [{ id, label, kind, swatch? }]  kinds: 'colour' | 'scene'
//   ctx.backdrop.get()        the current id
//   ctx.backdrop.set(id)      'dark' | 'grey' | 'light' | 'gradient' | 'checker', or 'scene:<scene id>' (a map or studio)
//   ctx.backdrop.sceneList()  the map / studio scenes this game can show: [{ id, label }]  (League maps, Deadlock maps and studios)
//
// Colour backdrops are the engine's own (settings.view.backdrop); scenes borrow the Video map picker's loader (scene.js),
// so a scene stays set when you switch to Video. Exports stay transparent unless the export dialog asks for the backdrop.
import { ctx } from './core.js';
import { settings } from './settings.js';
import * as ui from './ui.js';

const S = ctx.state;
const COLOURS = [
  { id: 'dark', label: 'Dark', swatch: '#0c0c10' },
  { id: 'gradient', label: 'Grey gradient', swatch: 'linear-gradient(#5a5a63, #101012)' },
  { id: 'grey', label: 'Grey', swatch: '#3b3b42' },
  { id: 'light', label: 'Light', swatch: '#e8e8ee' },
  { id: 'checker', label: 'Transparent', swatch: '#232326' },
];
let current = 'dark';

async function showScene(id) {
  const sc = await ctx.ensureScene?.();
  if (!sc) { ctx.toast('The scenes could not be loaded.', 'error'); return false; }
  const scene = sc.SCENES.find((x) => x.id === id);
  if (!scene) return false;
  sc.applyScene(scene);
  await sc.borrow(true);
  return true;
}

export async function setBackdrop(id) {
  if (!S.loaded) return false;
  if (id.startsWith('scene:')) {
    if (!(await showScene(id.slice(6)))) return false;
    current = id;
    settings.view.backdrop = 'dark';
  } else {
    if (!COLOURS.some((c) => c.id === id)) return false;
    if (current.startsWith('scene:')) await ctx.scene?.borrow(false);
    current = id;
    settings.view.backdrop = id;
  }
  ctx.changed();
  ctx.engine.invalidate();
  ctx.emit('backdrop', current);
  return true;
}

/** The scenes of this game (League: its maps by name; Deadlock: its maps and studios). */
function sceneList() {
  const sc = ctx.scene;
  const game = S.game === 'deadlock' ? 'deadlock' : 'league';
  return (sc?.SCENES || []).filter((x) => (x.game || 'league') === game).map((x) => ({ id: 'scene:' + x.id, label: x.name, map: x.map }));
}

ctx.backdrop = { list: () => COLOURS.map((c) => ({ ...c, kind: 'colour' })), get: () => current, set: setBackdrop, sceneList, ensureScenes: () => ctx.ensureScene?.().then(sceneList) };

// a saved colour backdrop comes back with the skin's settings; the scene one is not saved (it loads a whole map)
ctx.on('model', () => { current = settings.view?.backdrop || 'dark'; });
// Video and Thumbnail mode have their own backgrounds: the colour waits for Picture
ui.onRefresh(() => { if (settings.view && !COLOURS.some((c) => c.id === settings.view.backdrop)) settings.view.backdrop = 'dark'; });
// coming back to Picture: the scene that was picked is shown again (Video and the thumbnail editor take the map for themselves)
ctx.on('mode', (m) => { if (m === 'picture' && current.startsWith('scene:')) ctx.scene?.borrow(true); });
