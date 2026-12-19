// The app's mount point for the thumbnail editor (ui/app/panels.js loads this in Thumbnail mode):
//   openThumbnailEditor(host, ctx, { left, right }) -> { leave(), exportPng(), saveToFootages(), undo(dir), redo(), canUndo(dir), rerender(), editor }
// host: where the 3D view was; left / right: the app's Layers panes. ctx: ui/app/core.js.
// The editor itself is editor.js (usable on its own, see test.html).
import { openThumbnailEditor as open } from './editor.js';
import { skinTitle } from '../app/core.js';

export async function openThumbnailEditor(host, ctx, panes = {}) {
  const S = ctx.state;
  // what Send to After Effects was given for this skin (its names and accent), as 1.2.7's restore() used
  let ae = null;
  try { ae = S.root ? await ctx.invoke('settings_get', { key: 'ae.' + S.root }) : null; } catch { /* none */ }
  const champion = ae?.hero || ae?.champion || String(S.modelLabel || '').split(/[\s(]/)[0] || '';
  // the skin's own words: its title without the champion's name ("Gojo Ezreal" -> "Gojo")
  const own = new Set(champion.toLowerCase().split(/\s+/));
  const skin = ae?.skin || skinTitle(S.root).split(' ').filter((w) => !own.has(w.toLowerCase())).join(' ') || skinTitle(S.root);
  let samples;
  try { samples = Number(ctx.settings?.export?.samples) || undefined; } catch { samples = undefined; }
  const ed = await open(host, {
    engine: ctx.engine, invoke: ctx.invoke, game: S.game, root: S.root || '', champion, skin,
    championKey: ae?.champId || undefined, accent: ae?.accent || null, samples,
    toast: (text, kind, action) => ctx.toast(text, kind, action),
    renderMapScene: ctx.renderMapScene, panes, onHistory: () => ctx.syncUndo?.(),
  });
  return {
    editor: ed,
    ready: ed.ready,
    leave: () => ed.close(),
    // the app's Export button / Ctrl E: into the skin's Footages folder (a save dialog without the template), as 1.2.7
    exportPng: () => ed.saveToFootages(),
    saveToFootages: () => ed.saveToFootages(),
    savePngAs: () => ed.exportPng(),
    undo: (dir = -1) => ed.undo(dir),
    redo: () => ed.redo(),
    canUndo: (dir = -1) => ed.canUndo(dir),
    rerender: () => ed.rerender(),
  };
}
