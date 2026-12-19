// Picture export (app.js renderPng / writePng / doExport): the finished render at the export size, transparent,
// optionally trimmed, saved through the backend (save_png asks where; write_png writes into the folder picked
// with pick_export_folder). Name: <model label>_<animation>_<WxH>.png, cleaned to [a-z0-9-].
import { ctx, $, nextFrame } from './core.js';
import { settings } from './settings.js';

const S = ctx.state;
const clean = (t) => String(t || '').split('/').pop().replace(/[^a-z0-9]+/gi, '-').replace(/^-|-$/g, '').toLowerCase();

/** An export is running (or done): the state everything checks, and the export buttons. */
function exporting(on) { S.exporting = on; ctx.emit('exporting', on); }

/** Renders the current shot: `{ png, name, width, height }`. */
export async function renderPng(onProgress) {
  const [w, h] = ctx.exportSize();
  S.playing = false;
  ctx.syncTimeline();
  const pic = await ctx.engine.renderStill(w, h, settings.export.samples, onProgress, !!settings.export.trim);
  const png = ctx.Engine.encodePng(pic.pixels, pic.width, pic.height);
  const anim = S.clipIndex >= 0 ? S.clips[S.clipIndex].name : '';
  const name = [clean(S.modelLabel) || 'skin', clean(anim) || 'pose', `${pic.width}x${pic.height}`].join('_') + '.png';
  return { png, name, width: pic.width, height: pic.height };
}
ctx.renderPng = renderPng;

const raw = (cmd, bytes, headers) => ctx.invoke(cmd, bytes, { headers: Object.fromEntries(Object.entries(headers).map(([k, v]) => [k, encodeURIComponent(v)])) });

export async function exportPicture() {
  if (!S.loaded || S.exporting) return;
  if (S.mode === 'video') { ctx.video?.exportVideo?.(); return; }
  if (S.mode === 'thumbnail') { ctx.thumb?.exportPng?.(); return; }
  exporting(true);
  ctx.busy('Rendering 0%');
  try {
    const res = await renderPng((p) => ctx.busy(`Rendering ${Math.round(p * 100)}%`));
    ctx.busy('Saving');
    const saved = await raw('save_png', res.png, { 'x-name': res.name });
    if (saved) { S.lastExport = saved; ctx.toast('Saved ' + saved.split(/[\\/]/).pop(), '', { label: 'Show in folder', run: () => ctx.invoke('show_file', { path: saved }) }); }
  } catch (err) {
    console.error(err);
    ctx.toast('Export failed: ' + (err.message || err), 'error');
  } finally {
    exporting(false);
    ctx.busy(null);
    ctx.touchPreviews?.();
  }
}
ctx.exportPicture = exportPicture;

/** Every pose shown in the list (search and filter apply), each at its best frame, into one folder. */
export async function exportBatch() {
  if (!S.loaded || S.exporting) return;
  const list = S.clips.filter((c) => c.shown !== false);
  if (!list.length) { ctx.toast('No pose is shown in the list. Clear the search first.'); return; }
  const dir = await ctx.invoke('pick_export_folder').catch((e) => { ctx.toast(String(e), 'error'); return null; });
  if (!dir) return;
  const keep = { index: S.clipIndex, time: S.time };
  exporting(true);
  let done = 0;
  const written = [];
  try {
    for (const c of list) {
      S.clipIndex = c.index;
      S.time = c.best ?? c.duration / 2;
      ctx.engine.setClip(c.index, S.time);
      await nextFrame();
      const res = await renderPng((p) => ctx.busy(`Pose ${done + 1} of ${list.length} · ${Math.round(p * 100)}%`));
      written.push(await raw('write_png', res.png, { 'x-dir': dir, 'x-name': res.name }));
      done++;
    }
    ctx.toast(`Saved ${done} picture${done === 1 ? '' : 's'}`, '', { label: 'Show in folder', run: () => ctx.invoke('show_file', { path: written[0] }) });
  } catch (err) {
    console.error(err);
    ctx.toast(`Export stopped after ${done} picture${done === 1 ? '' : 's'}: ${err.message || err}`, 'error');
  } finally {
    exporting(false);
    ctx.busy(null);
    ctx.selectAnimation(keep.index, keep.time);
  }
  return written;
}
ctx.exportBatch = exportBatch;
