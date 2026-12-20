// The app's mount point for the thumbnail editor (ui/app/panels.js loads this in Thumbnail mode):
//   openThumbnailEditor(host, ctx, { left, right, bar }) -> { leave(), exportPng(), saveToFootages(), undo(dir), redo(), canUndo(dir), rerender(), editor }
// host: where the 3D view was; left / right: the app's Layers panes. ctx: ui/app/core.js.
// Two styles, picked at the top of the Layers pane: Template (editor.js, the PSD template drawn in Rust, usable on
// its own, see test.html) and Showcase (showcase.js, drawn here, for any game).
import { openThumbnailEditor as open } from './editor.js';
import { openShowcase } from './showcase.js';
import { skinTitle } from '../app/core.js';
import * as ui from '../app/ui.js';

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

  let style = 'template';
  try { style = (await ctx.invoke('settings_get', { key: 'thumb.style' })) || 'template'; } catch { /* default */ }
  if (ctx.showcasePending) style = 'showcase';

  // the style switch, under the Layers title
  const pick = ui.el('div', { class: 'thumb-style seg full' });
  const refresh = new Set();
  const head = panes.left?.querySelector(':scope > h2');
  if (head) head.after(pick); else panes.left?.prepend(pick);

  let cur = null, closed = false;
  async function start(which) {
    cur?.close();
    style = which;
    ui.collect(refresh, () => ui.seg(pick, [{ value: 'template', label: 'Template' }, { value: 'showcase', label: 'Showcase' }], { get: () => style, set: (v) => { if (v !== style) { ctx.invoke('settings_set', { key: 'thumb.style', value: v }).catch(() => {}); start(v); } } }));
    refresh.forEach((f) => f());
    if (which === 'showcase') cur = await openShowcase(host, ctx, panes, { champion, skin });
    else {
      const ed = await open(host, {
        engine: ctx.engine, invoke: ctx.invoke, game: S.game, root: S.root || '', champion, skin,
        championKey: ae?.champId || undefined, accent: ae?.accent || null, samples,
        toast: (text, kind, action) => ctx.toast(text, kind, action),
        pickMap: ctx.scene ? (w, h) => import('../app/mapbg.js').then((m) => m.pickMapBackground(ctx, w, h)) : null, panes, onHistory: () => ctx.syncUndo?.(),
      });
      cur = Object.assign(ed, { savePngAs: ed.exportPng });
    }
    if (closed) cur.close();
    ctx.syncUndo?.();
    return cur;
  }
  await start(style);

  return {
    get editor() { return cur; },
    get ready() { return cur?.ready; },
    leave: () => { closed = true; cur?.close(); pick.remove(); refresh.clear(); },
    // the app's Export button / Ctrl E: into the skin's Footages folder (a save dialog without the template), as 1.2.7
    exportPng: () => cur?.saveToFootages(),
    saveToFootages: () => cur?.saveToFootages(),
    savePngAs: () => cur?.exportPng(),
    undo: (dir = -1) => cur?.undo(dir),
    redo: () => cur?.redo(),
    canUndo: (dir = -1) => cur?.canUndo(dir),
    rerender: () => cur?.rerender(),
  };
}
